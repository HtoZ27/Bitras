//! PNG decoding (split from `lib.rs`, WP-19 pure move).

use super::*;

/// Maximum accepted PNG input size in bytes (32 MiB). Rejects oversized
/// documents before decoding to bound CPU/RAM on untrusted input (A6).
pub const MAX_PNG_BYTES: usize = 32 * 1024 * 1024;

/// Maximum decoded image area in pixels (16 MP). A 4096x4096 PNG would
/// otherwise allocate 64 MiB inside the decoder before the image-store
/// budget (A3) ever sees it.
pub const MAX_IMAGE_PIXELS: u64 = 16_000_000;

/// PNG signature (8 bytes) -- an input must match it to carry a parseable IHDR.
const PNG_SIGNATURE: [u8; 8] = [0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a];

/// (width, height) declared by a well-formed PNG IHDR chunk, else `None`.
///
/// The IHDR is mandatory, fixed-length (13 bytes payload) and immediately
/// follows the 8-byte signature: bytes 16..20 = width (u32 BE), 20..24 =
/// height (u32 BE). A mismatch (not a PNG, or corrupt chunk length) means the
/// decoder is going to reject the payload anyway -- return `None` so the
/// caller falls through to the normal path.
pub(super) fn png_header_dims(data: &[u8]) -> Option<(u64, u64)> {
    if data.len() < 24
        || data[..8] != PNG_SIGNATURE
        || &data[8..12] != b"\0\0\0\x0d"
        || &data[12..16] != b"IHDR"
    {
        return None;
    }
    let u32be = |i: usize| {
        u64::from(u32::from_be_bytes([
            data[i],
            data[i + 1],
            data[i + 2],
            data[i + 3],
        ]))
    };
    Some((u32be(16), u32be(20)))
}

/// Soft cap on cached template-path geometries ([`SoftwareBackend::template_paths`]).
/// Paths are pure functions of (w,h,radii) and OSK geometry is static; on
/// pathological variety we reset the map instead of growing unbounded.
pub(crate) const MAX_TEMPLATE_PATHS: usize = 128;

/// Byte budget for the premultiplied-RGBA mask tiles ([`SoftwareBackend::mask_tiles`]).
/// A tile costs 4 B/px (58x52 key ~ 12 KB); 256 KiB caps hundreds of
/// geometries yet stays far under the 1 MiB RAM gate. Exceeding it evicts the
/// map (matching the existing template-path reset policy).
pub(crate) const MAX_MASK_TILE_BYTES: usize = 256 * 1024;

/// Byte budget for the L2 glyph cache (G9). Steady-state OSK load is a few
/// dozen glyph bitmaps stored as premultiplied RGBA (font_size^2x4 each);
/// 4 MiB covers hundreds of frames of a stable layout. Exceeding the budget
/// clears the cache -- entries are pure functions of their key and re-tint
/// from L1/Swash, so a flush only costs future re-raster (never wrongness).
pub(crate) const MAX_GLYPH_CACHE_BYTES: u64 = 4 * 1024 * 1024;

/// Byte budget for the L2b shadow cache (G36). A single OSK shadow at
/// ~600x400 is ~1 MiB of premultiplied RGBA; 8 MiB holds several shadows
/// plus off-screen resolutions while staying within the RAM gate. Overflow
/// flushes the map -- the shadow re-blurs once on next frame, never wrong.
pub(crate) const MAX_SHADOW_CACHE_BYTES: u64 = 8 * 1024 * 1024;

/// Reused layer surfaces kept after `PopLayer` (F-196). Two covers the
/// common "window content inside a modal" nesting without retaining a third
/// screen-sized buffer per backend.
pub(crate) const MAX_LAYER_POOL: usize = 2;

/// Retained named-surface pixmaps (F-124 pool). Slots are a per-frame
/// namespace, but the pool persists across frames for reuse; bound
/// both the entry count and retained bytes (one 1080p surface is
/// ~8 MiB) so pathological slot churn cannot grow without limit.
pub(crate) const MAX_SURFACE_POOL_ENTRIES: usize = 16;
pub(crate) const MAX_SURFACE_POOL_BYTES: u64 = 64 * 1024 * 1024;

/// F-197: decoded image pixmaps kept for repeated draws. `get_image` clones
/// the whole RGBA buffer on every lookup, so a steady UI paid one copy per
/// image per frame. 16 images / 64 MiB mirrors the glyph-cache policy: an
/// evicted entry is simply re-created from the store on the next draw.
pub(crate) const MAX_IMAGE_PIXMAPS: usize = 16;
pub(crate) const MAX_IMAGE_PIXMAP_BYTES: u64 = 64 * 1024 * 1024;

/// Fixed estimated overhead per L2 entry: HashMap node + struct fields +
/// allocator rounding, mirrored from `shape_cache`.
pub(crate) const GLYPH_ENTRY_OVERHEAD: u64 = 64;

/// Decode a PNG byte slice into RGBA pixels. Returns `(width, height, pixels)`.
/// This is a convenience function for the integration layer; the actual decoding
/// uses tiny-skia internally. Returns `None` for oversized input (see
/// [`MAX_PNG_BYTES`] / [`MAX_IMAGE_PIXELS`]).
pub fn decode_png(data: &[u8]) -> Option<(u32, u32, Vec<u8>)> {
    if data.len() > MAX_PNG_BYTES {
        return None;
    }
    // G6 finding (crash-8a44b9...): a crafted IHDR declaring width*height far
    // beyond MAX_IMAGE_PIXELS made tiny-skia's decoder claim an ~16 GiB buffer
    // BEFORE our post-decode guard could reject it. Validate the header
    // dimensions against MAX_IMAGE_PIXELS pre-decode so the bomb never
    // reaches an allocation of that size.
    if let Some((w, h)) = png_header_dims(data) {
        if w.saturating_mul(h) > MAX_IMAGE_PIXELS {
            return None;
        }
    }
    let pixmap = sk::Pixmap::decode_png(data).ok()?;
    let (w, h) = (pixmap.width() as u64, pixmap.height() as u64);
    if w.saturating_mul(h) > MAX_IMAGE_PIXELS {
        return None;
    }
    Some((pixmap.width(), pixmap.height(), pixmap.data().to_vec()))
}

#[derive(Clone)]
pub(crate) struct GlyphEntry {
    pub(super) x: f32,
    pub(super) y: f32,
    pub(super) w: f32,
    pub(super) h: f32,
    pub(super) data: Vec<u8>,
}

/// Position-independent raw glyph shape from Swash (before tinting/positioning).
/// Stored in L1 cache across frames to avoid redundant Swash queries.
#[derive(Clone)]
pub(crate) struct RawGlyph {
    pub w: u32,
    pub h: u32,
    pub left: i32,
    pub top: i32,
    pub content: cosmic_text::SwashContent,
    pub data: Vec<u8>,
}
