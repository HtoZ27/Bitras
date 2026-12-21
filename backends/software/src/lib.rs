use std::collections::VecDeque;
use std::sync::{Arc, Mutex};

use rustc_hash::FxHashMap;

use cosmic_text::{Buffer, FontSystem, Metrics, SwashCache};
use tiny_skia as sk;

use bitras_core::command::RenderCommand;
use bitras_core::geometry::{Path2D, PathCommand};
use bitras_core::image_store;
use bitras_core::scene::ClipRule;
use bitras_core::svg::{SvgDocument, SvgElement, SvgTransform};

/// Re-exported from core (G12): the timing summary is backend-agnostic and the
/// iced compositor reads it through a `Box<dyn BackendSurface>`.
pub use bitras_core::backend::FrameTiming;

pub mod blur;
mod caches;
mod clip;
mod convert;
pub mod execute;
pub mod gradient;
mod layers;
mod noise;
mod paths;
mod png;
pub mod shape_cache;
mod svg;

pub use convert::shared_font_system;
use convert::{sk_blend_mode, sk_stroke};
use noise::turb_value;
#[cfg(test)]
use png::png_header_dims;
pub use png::{decode_png, MAX_IMAGE_PIXELS, MAX_PNG_BYTES};
use png::{
    GlyphEntry, RawGlyph, GLYPH_ENTRY_OVERHEAD, MAX_GLYPH_CACHE_BYTES, MAX_IMAGE_PIXMAPS,
    MAX_IMAGE_PIXMAP_BYTES, MAX_LAYER_POOL, MAX_MASK_TILE_BYTES, MAX_SHADOW_CACHE_BYTES,
    MAX_SURFACE_POOL_BYTES, MAX_SURFACE_POOL_ENTRIES, MAX_TEMPLATE_PATHS,
};
pub mod text;

/// Isolated-layer stack entry (F-032/F-054):
/// (surface below, opacity, blend, blur, offset, morphology).
type LayerEntry = (
    sk::Pixmap,
    f32,
    bitras_core::scene::BlendMode,
    f32,
    [f32; 2],
    Option<bitras_core::scene::Morphology>,
    Option<bitras_core::scene::Convolve>,
    Option<bitras_core::scene::Turbulence>,
    Option<bitras_core::scene::Displacement>,
    Option<bitras_core::scene::Lighting>,
    bitras_core::scene::MaskStyle,
    // F-238: (origin below the layer, this layer's origin, whether a
    // translate was pushed onto the transform stack for it).
    (i32, i32),
    (i32, i32),
    bool,
);

/// Mask-tile cache key: (w, h, radii-bits, color-u32, stroke-width-bits).
pub(crate) type MaskTileKey = (u32, u32, [u32; 4], u32, u32);
/// Cached tile pixmap plus its maximal alpha>0 row runs
/// `(y, x_start, x_end)` for span-only blits.
/// Cached premultiplied tile plus precomputed blit spans (F-248).
///
/// Spans are `(row, x0, x1)` half-open column ranges within the tile.
/// `opaque` spans are runs of alpha == 255 (memcpy), `partial` spans
/// are runs of 0 < alpha < 255 (per-pixel source-over). Both are
/// disjoint, so blitting needs no alpha scan in the hot loop.
pub(crate) struct MaskTile {
    pub pixmap: sk::Pixmap,
    pub opaque: Vec<(u32, u32, u32)>,
    pub partial: Vec<(u32, u32, u32)>,
}

/// Structural key for [`SoftwareBackend::backdrop_cache`] (L3).
#[derive(PartialEq, Eq)]
struct BackdropBlurKey {
    hash: u64,
    region: Vec<u8>,
    tw: i32,
    th: i32,
    radius_bits: u32,
}

pub struct SoftwareBackend {
    pixmap: sk::Pixmap,
    swash: SwashCache,
    /// L2 glyph cache: position-tinted full-RGBA bitmap copies, keyed by
    /// (font, glyph, size, x, y, color). Survives across frames (G9) so a
    /// stable OSK layout re-blits from cache instead of re-tinting each
    /// frame. Bounded by [`MAX_GLYPH_CACHE_BYTES`] with LRU eviction (F-145) correctness is safe because a
    /// dropped entry re-derives from L1/Swash on next use.
    glyph_cache: FxHashMap<u64, Arc<GlyphEntry>>,
    /// Accounted bytes in `glyph_cache` (data + fixed overhead) for the
    /// G9 budget. Exposed through `FrameTiming::glyph_cache_bytes`.
    glyph_cache_bytes: u64,
    /// LRU order for `glyph_cache` (F-145): last-used sequence per key.
    glyph_cache_last_used: FxHashMap<u64, u64>,
    glyph_cache_seq: u64,
    /// L2b shadow cache (G36): pre-blurred Gaussian shadow pixmaps reused
    /// across frames. A shadow is a pure function of (w, h, blur_radius,
    /// color), so a stable OSK shadow is computed once and re-composited.
    /// Bounded by [`MAX_SHADOW_CACHE_BYTES`] with LRU eviction (F-145).
    shadow_cache: FxHashMap<u64, sk::Pixmap>,
    /// Accounted bytes in `shadow_cache` for the G36 budget.
    shadow_cache_bytes: u64,
    /// LRU order for `shadow_cache` (F-145).
    shadow_cache_last_used: FxHashMap<u64, u64>,
    shadow_cache_seq: u64,
    /// Backdrop blur cache (F-080, audit #58): blurred backdrop
    /// regions keyed structurally (region bytes + dims + radius --
    /// L3: a hash alone could collide two different contents).
    /// A static backdrop behind glass/panels blurs once; changed
    /// content misses. Bounded to 8 entries, oversized regions
    /// (>16MiB) are not cached.
    backdrop_cache: Vec<(BackdropBlurKey, Vec<u8>)>,
    /// Backdrop cache hits (F-080; observability + tests).
    backdrop_cache_hits: u64,
    /// Physical-glass backdrop + frost-pyramid cache, keyed by a hash
    /// of the full premultiplied pixmap (dims + bytes). Building the
    /// 7-level pyramid dominates physical-glass cost, so a static
    /// backdrop pays it once per distinct frame content. Bounded to
    /// 4 entries (LRU, hit refreshes to the back), cleared on resize.
    phys_backdrop_cache: Vec<(
        u64,
        std::sync::Arc<(
            bitras_core::physical_glass::Backdrop,
            bitras_core::physical_glass::FrostPyramid,
        )>,
    )>,
    phys_backdrop_hits: u64,
    /// F-095 (#53, software scope): rasterized SVG document cache
    /// keyed by (document Arc identity, integral rect bits).
    /// Entries retain the Arc so pointer keys stay unique.
    /// Bounded to 8; B-014 evicts the oldest raster on overflow (and
    /// refreshes a hit to the back) instead of clearing the whole cache.
    svg_raster_cache: Vec<(
        std::sync::Arc<bitras_core::svg::SvgDocument>,
        [u32; 4],
        sk::Pixmap,
    )>,
    /// F-124: named-surface pool (slot -> pixmap), lazily sized.
    /// Bounded by [`MAX_SURFACE_POOL_ENTRIES`] /
    /// [`MAX_SURFACE_POOL_BYTES`]; eviction only costs a re-allocation.
    surface_pool: std::collections::HashMap<u16, sk::Pixmap>,
    /// F-124: saved targets below the active surface. `None` records a
    /// PushSurface whose allocation failed so its matching PopSurface is
    /// consumed without popping an outer surface (same failure contract
    /// as layers and masks).
    surface_stack: Vec<Option<(u16, sk::Pixmap)>>,
    /// SVG raster cache hits (F-095; observability + tests).
    svg_raster_hits: u64,
    /// L1 shape cache: position-independent glyph shapes that survive across frames.
    ///
    /// RAM gate record (R1, 2026-09-06): hard budget [`shape_cache::MAX_SHAPE_CACHE_BYTES`]
    /// (4 MiB) with Clock second-chance eviction. Accounted bytes = `data.len()` +
    /// 64 B/entry estimated overhead; steady-state keyboard load is tens of KB
    /// (R2 baseline: 67 entries). `shape_cache_bytes` in FrameTiming exposes
    /// the count for monitoring; eviction only costs a future re-raster.
    shape_cache: shape_cache::ShapeCache,
    scratch_pixmap: Option<sk::Pixmap>,
    /// F-112: true on band backends spawned by `execute` banding
    /// (prevents recursive banding).
    banding_active: bool,
    /// F-238 (eval D-31/D-29): device-space origin of the current
    /// surface -- nonzero on band backends and sized layer surfaces.
    /// Device-space draw paths (rect fills, clips, gradients, path
    /// fills/strokes) shift geometry by -origin; text/images ride
    /// the active transform stack instead.
    origin: (i32, i32),
    /// F-198: experimental parallel banding is opt-in. It replays the
    /// stream per band, so it is off unless
    /// `BITRAS_BANDING=1` or [`SoftwareBackend::set_banding`] asks for it.
    banding: bool,
    /// P1b (multithreading repair plan): persistent band backends
    /// reused across frames so their caches stay warm. Index i
    /// serves band i; idle members only (taken out for a banded
    /// frame, returned after the blit).
    band_pool: Vec<SoftwareBackend>,
    /// Hybrid-blit state (F-243): true while the pixmap is still
    /// the freshly cleared surface (construction, `begin_frame`,
    /// `resize`) and no `execute` has drawn into it yet. Banded
    /// execution may memcpy its rows only then; afterwards the
    /// accumulation-preserving `draw_pixmap` blit is used, so
    /// `execute` without a preceding `begin_frame` keeps serial
    /// accumulation semantics.
    frame_cleared: bool,
    frame_timing: FrameTiming,
    swash_calls: usize,
    cache_hits: u64,
    cache_misses: u64,
    l1_hits: u64,
    l1_misses: u64,
    buffer: Buffer,
    /// Shaped-text layouts reused across frames (shared `LayoutCache`;
    /// see textlayout). cosmic-text shaping is a fixed ~1.5 ms/frame
    /// for a keyboard's worth of labels; the layout is a pure function
    /// of (text, font, size, align, wrap width) and the font
    /// generation, so a static UI reshapes once. Position/color are
    /// applied after lookup and stay per-frame.
    layout_cache: bitras_textlayout::LayoutCache,
    // Accumulator fields for frame timing
    rect_ns: u64,
    border_ns: u64,
    text_shape_ns: u64,
    swash_ns: u64,
    blit_ns: u64,
    glyph_count: usize,
    unique_cache_keys: usize,
    clip_commands: usize,
    dropped_images: u64,
    glyph_misses: u64,
    /// Perf-plan counters (F-145), reset per frame.
    shape_calls: u64,
    blit_calls: u64,
    cache_evictions: u64,
    /// F-196: detailed per-command timings are opt-in. The counters below
    /// stay live, but `Instant::now()` is only read when profiling is on
    /// (`BITRAS_PROFILE=1` or [`SoftwareBackend::set_profiling`]). A clock
    /// read per draw is a permanent tax on the hot path otherwise.
    profile: bool,
    /// F-196: recycled full-surface layer pixmaps. Pushing a layer used to
    /// allocate (and PopLayer free) a screen-sized pixmap every frame; the
    /// pool keeps at most [`MAX_LAYER_POOL`] and clears them on reuse.
    layer_pool: Vec<sk::Pixmap>,
    /// F-197: decoded image pixmaps reused across frames, keyed by the
    /// immutable image-store id. `image_pixmap_order` is the LRU order.
    image_pixmaps: FxHashMap<u64, sk::Pixmap>,
    image_pixmap_order: VecDeque<u64>,
    image_pixmap_bytes: u64,
    /// Image-store counter snapshots for per-frame deltas (F-149).
    prev_registrations: u64,
    prev_store_evictions: u64,
    /// D5: active geometry stack for text/image/SVG transforms. The batcher
    /// emits `PushTransform`/`PopTransform` around those commands only;
    /// rects and paths are already baked into screen space.
    transform_stack: Vec<[f32; 16]>,
    /// Current clip mask for path-based clipping.
    clip_mask: Option<sk::Mask>,
    /// Region of `clip_mask` that may be non-zero. tiny-skia requires masks to
    /// match the pixmap size, so a full-surface buffer is unavoidable -- but
    /// clearing and intersecting it over the whole window made every clip
    /// O(window area). Only this rectangle is ever touched.
    clip_dirty: Option<sk::IntRect>,
    /// Recycled full-surface mask, already cleared over its dirty region. A
    /// keyboard-sized window allocates one 8 MiB buffer at 4K and reuses it
    /// for every clip instead of allocating/zeroing one per `SetClipPath`.
    clip_buffer: Option<sk::Mask>,
    /// Scratch mask for nested clips. It is filled at the path's original
    /// coordinates (tiny-skia requires surface-sized masks, and translating
    /// the path changes fixed-point AA coverage), then only the intersection
    /// rectangle is multiplied into the active mask.
    clip_scratch: Option<sk::Mask>,
    /// D-31: recycled coverage mask for the analytical gradient sampler
    /// (Decal/varying-alpha/projective gradients). It used to allocate and
    /// zero a surface-sized `Mask` per draw; the mask remembers the rect its
    /// previous path touched so reuse only clears that rect.
    gradient_scratch: Option<(sk::Mask, sk::IntRect)>,
    /// F-028 partial damage: template mask repainted over after every
    /// `ResetClipPath` (which otherwise clears the whole clip stack), so
    /// rasterization stays confined to the damage rects for the frame.
    damage_mask: Option<sk::Mask>,
    /// Dirty region of `damage_mask` (union bbox of the damage rects).
    damage_dirty: Option<sk::IntRect>,
    /// Device-space damage rects of the current damage frame (for
    /// command culling and tile/text fast paths inside damage).
    damage_rects: Vec<bitras_core::geometry::Rect>,
    /// True while the active clip mask is exactly the damage template
    /// (no user clip/layer/mask state has touched it since).
    clip_pure_damage: bool,
    /// F-032 isolated-layer stack: pixmaps swapped out by PushLayer with
    /// their composite opacity. Balanced streams empty it every frame.
    layer_stack: Vec<LayerEntry>,
    /// Failed layer/mask surface allocations whose Pop must be
    /// skipped instead of eating an outer entry (F-150 audit).
    layer_push_failures: usize,
    mask_push_failures: usize,
    /// F-034 mask surfaces: pixmaps swapped out by PushMask, and the
    /// finished mask waiting for its PopLayer composite.
    mask_stack: Vec<(sk::Pixmap, bool)>,
    pending_mask: Option<(sk::Pixmap, bool)>,
    /// Template rounded-rect paths at origin (0,0,w,h), rendered per key via
    /// `Transform::from_translate`. A path is a pure function of (w,h,radii),
    /// so one template serves every key with equal geometry -- the OSK scene's
    /// 55 identical keys replace ~110 `build_rounded_rect_path` calls/frame
    /// with a single build + screen-space translate.
    ///
    /// RAM gate (P1, 2026-09-06): bounded by [`MAX_TEMPLATE_PATHS`] (128) --
    /// worst case ~128 x ~300 B ~ 40 KB, typical 1-4 entries. Far below 1 MiB.
    /// Overflow evicts the oldest template one at a time (B-014).
    template_paths: FxHashMap<(u32, u32, [u32; 4]), sk::Path>,
    /// B-014: insertion order for incremental eviction of `template_paths`
    /// (no wholesale flush at the 128-entry cap).
    template_path_order: VecDeque<(u32, u32, [u32; 4])>,
    /// Premultiplied-RGBA tiles of a rounded-rect fill or stroke rasterized
    /// once at origin, blitted per target position (P1.5 Mask-Tile reuse).
    ///
    /// The OSK scene draws 55 keys with identical (w,h,radii), so the
    /// expensive tiny-skia scan conversion runs once per geometry instead of
    /// 110x/frame; subsequent draws are cheap memcpy-heavy sprite blits
    /// ([`SoftwareBackend`]'s manual `source_over` loop in gradient.rs -- not
    /// `draw_pixmap`, whose bilinear HQ `Pattern` pipeline would be slower
    /// than re-scan-converting). Blitting a cached premultiplied tile is
    /// pixel-identical to re-running `fill_path`/`stroke_path` with a
    /// translate transform over any backdrop *provided* the position is
    /// integral and no clip mask is active -- otherwise we fall back to the
    /// plain path path (still correct).
    ///
    /// Key: (w,h,radii-bits,color-u32,stroke-width-bits); stroke width 0 and a
    /// solid color means a fill tile. The color is part of the key because the
    /// tile holds tiny-skia's exact premultiplied output -- byte-exact reuse
    /// when the same solid color + geometry recurs (the OSK case). Gradients
    /// are position-dependent and never use tiles.
    ///
    /// RAM gate (P1.5): bounded by [`MAX_MASK_TILE_BYTES`], tile = 4 B/px.
    /// OSK steady state is 2 tiles (fill+border) ~ 24 KB. B-014: overflow
    /// evicts the coldest tile one at a time instead of clearing the map.
    mask_tiles: FxHashMap<MaskTileKey, MaskTile>,
    /// B-014: recency order for `mask_tiles`; byte-budget overflow evicts
    /// the coldest tile one at a time instead of flushing the whole cache.
    mask_tile_order: VecDeque<MaskTileKey>,
    /// Accumulated bytes in [`SoftwareBackend::mask_tiles`] (RAM budget).
    mask_tile_bytes: usize,
}

impl SoftwareBackend {
    /// Create a new backend with the given surface dimensions.
    /// Returns `None` if `width` or `height` is zero.
    pub fn new(width: u32, height: u32) -> Option<Self> {
        let pixmap = sk::Pixmap::new(width, height)?;

        let swash = SwashCache::new();
        let mut shared = shared_font_system()
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let buffer = Buffer::new(&mut shared, Metrics::new(14.0, 18.0));
        drop(shared);

        Some(Self {
            pixmap,
            swash,
            glyph_cache: FxHashMap::default(),
            glyph_cache_bytes: 0,
            glyph_cache_last_used: FxHashMap::default(),
            glyph_cache_seq: 0,
            shadow_cache: FxHashMap::default(),
            shadow_cache_bytes: 0,
            shadow_cache_last_used: FxHashMap::default(),
            shadow_cache_seq: 0,
            backdrop_cache: Vec::new(),
            svg_raster_cache: Vec::new(),
            surface_pool: std::collections::HashMap::new(),
            surface_stack: Vec::new(),
            svg_raster_hits: 0,
            backdrop_cache_hits: 0,
            phys_backdrop_cache: Vec::new(),
            phys_backdrop_hits: 0,
            shape_cache: shape_cache::ShapeCache::default(),
            scratch_pixmap: None,
            banding_active: false,
            origin: (0, 0),
            banding: std::env::var_os("BITRAS_BANDING").is_some_and(|v| v != "0"),
            band_pool: Vec::new(),
            frame_cleared: true,
            frame_timing: FrameTiming::default(),
            swash_calls: 0,
            cache_hits: 0,
            cache_misses: 0,
            l1_hits: 0,
            l1_misses: 0,
            buffer,
            layout_cache: bitras_textlayout::LayoutCache::new(),
            rect_ns: 0,
            border_ns: 0,
            text_shape_ns: 0,
            swash_ns: 0,
            blit_ns: 0,
            glyph_count: 0,
            unique_cache_keys: 0,
            clip_commands: 0,
            dropped_images: 0,
            glyph_misses: 0,
            shape_calls: 0,
            blit_calls: 0,
            cache_evictions: 0,
            profile: std::env::var_os("BITRAS_PROFILE").is_some_and(|v| v != "0"),
            layer_pool: Vec::new(),
            image_pixmaps: FxHashMap::default(),
            image_pixmap_order: VecDeque::new(),
            image_pixmap_bytes: 0,
            prev_registrations: 0,
            prev_store_evictions: 0,
            transform_stack: Vec::new(),
            clip_mask: None,
            clip_dirty: None,
            clip_buffer: None,
            clip_scratch: None,
            gradient_scratch: None,
            damage_mask: None,
            damage_dirty: None,
            damage_rects: Vec::new(),
            clip_pure_damage: false,
            layer_stack: Vec::new(),
            layer_push_failures: 0,
            mask_push_failures: 0,
            mask_stack: Vec::new(),
            pending_mask: None,
            template_paths: FxHashMap::default(),
            template_path_order: VecDeque::new(),
            mask_tiles: FxHashMap::default(),
            mask_tile_order: VecDeque::new(),
            mask_tile_bytes: 0,
        })
    }

    /// F-196: opt into per-command timings. `FrameTiming` microsecond fields
    /// stay zero while off; counters (glyphs, cache hits, ...) are always
    /// collected. `BITRAS_PROFILE=1` enables it at construction.
    pub fn set_profiling(&mut self, enabled: bool) {
        self.profile = enabled;
    }

    /// Whether detailed timings are being collected (F-196).
    pub fn profiling(&self) -> bool {
        self.profile
    }

    /// Enable or disable experimental parallel banding (F-198). Off by
    /// default: each band replays the full command stream on its own cold
    /// backend, so the default path stays single-threaded. `BITRAS_BANDING=1`
    /// enables it at construction.
    pub fn set_banding(&mut self, enabled: bool) {
        self.banding = enabled;
    }

    /// Whether experimental parallel banding is enabled (F-198).
    pub fn banding(&self) -> bool {
        self.banding
    }

    /// Read a timestamp only when profiling is enabled.
    pub(crate) fn profile_now(&self) -> Option<std::time::Instant> {
        self.profile.then(std::time::Instant::now)
    }

    /// Convert an optional timestamp into nanoseconds (zero when off).
    /// Internal accumulators are ns so sub-microsecond glyph blits are
    /// not truncated to 0 (F-247 diagnostics); the public FrameTiming
    /// stays microseconds via ns_to_us.
    pub(crate) fn profile_ns(t: Option<std::time::Instant>) -> u64 {
        t.map_or(0, |t| t.elapsed().as_nanos() as u64)
    }

    /// Nanoseconds -> microseconds for the public FrameTiming, rounding
    /// any non-zero measurement up to at least 1us so enabled profiling
    /// never reports 0 for work that happened (fixes
    /// test_profiling_is_opt_in under target-cpu=native).
    pub(crate) fn ns_to_us(ns: u64) -> u64 {
        if ns == 0 {
            0
        } else {
            ns.div_ceil(1000)
        }
    }

    /// F-238: shift a device-space rect into origin-local coords
    /// (identity when no origin is active).
    pub(crate) fn origin_shift(
        &self,
        rect: bitras_core::geometry::Rect,
    ) -> bitras_core::geometry::Rect {
        if self.origin == (0, 0) {
            rect
        } else {
            bitras_core::geometry::Rect::new(
                rect.x - self.origin.0 as f32,
                rect.y - self.origin.1 as f32,
                rect.width,
                rect.height,
            )
        }
    }

    /// Active D5 transform as a tiny-skia affine. Projective rows
    /// are dropped here (F-226, eval D-12): tiny-skia transforms are
    /// affine-only, so the software backend approximates perspective
    /// warps with their affine part (GPU backends warp fully).
    pub(crate) fn active_transform(&self) -> Option<sk::Transform> {
        let m = self.transform_stack.last()?;
        Some(sk::Transform::from_row(
            m[0], m[1], m[4], m[5], m[12], m[13],
        ))
    }

    /// Push a matrix, composing with the parent so nested pushes behave like
    /// a transform stack. Column-major 4x4 multiply (`parent * child`).
    pub(crate) fn push_transform(&mut self, matrix: [f32; 16]) {
        let composed = match self.transform_stack.last() {
            None => matrix,
            Some(a) => {
                let mut out = [0.0f32; 16];
                for col in 0..4 {
                    for row in 0..4 {
                        let mut sum = 0.0;
                        for k in 0..4 {
                            sum += a[k * 4 + row] * matrix[col * 4 + k];
                        }
                        out[col * 4 + row] = sum;
                    }
                }
                out
            }
        };
        self.transform_stack.push(composed);
    }

    /// Load a font (TTF/OTF bytes) into the shared process-wide font system
    /// (the box). Late fonts after construction are inserted live under the
    /// box lock; the generation is bumped only when a face was actually added.
    pub fn load_font_data(&mut self, data: &[u8]) {
        let _ = bitras_fonts::load_font_data(data.to_vec());
    }

    /// Borrow the internal pixmap.
    pub fn pixmap(&self) -> &sk::Pixmap {
        &self.pixmap
    }

    /// Get raw RGBA8 pixel data and dimensions.
    /// Returns `(width, height, pixels)`.
    pub fn pixels(&self) -> (u32, u32, &[u8]) {
        (
            self.pixmap.width(),
            self.pixmap.height(),
            self.pixmap.data(),
        )
    }

    /// Replace the current framebuffer bytes with `data` (premultiplied
    /// RGBA8 at the current surface size). Returns `false` without
    /// touching the pixmap when the length does not match exactly.
    /// Used by hybrid backends to seed the software fallback with an
    /// already-rasterized prefix of a frame.
    pub fn replace_framebuffer_rgba8(&mut self, data: &[u8]) -> bool {
        if data.len() != self.pixmap.data().len() {
            return false;
        }
        self.pixmap.data_mut().copy_from_slice(data);
        true
    }

    /// Consume the backend and return the internal pixmap.
    pub fn into_pixmap(self) -> sk::Pixmap {
        self.pixmap
    }

    /// Take the per-frame timing breakdown, resetting accumulators.
    pub fn take_frame_timing(&mut self) -> FrameTiming {
        std::mem::take(&mut self.frame_timing)
    }
}

#[cfg(test)]
mod tests;
