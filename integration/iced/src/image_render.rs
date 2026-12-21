use iced_core::image;

use std::collections::{HashMap, HashSet};
use std::sync::{Mutex, OnceLock};

use bitras_core::geometry::Rect as BitrasRect;
use bitras_core::scene::{Node, NodeKind};

/// D2: image decoding must not depend on the `software` backend feature.
/// A GPU-only build (`--no-default-features --features opengl/vulkan`) has
/// no `bitras-software`, so gating the decoder on it silently dropped every
/// `Handle::Bytes`/`Handle::Path` image. This decoder lives in the iced
/// integration, works with every backend, and normalises to the store's
/// premultiplied-RGBA contract.
///
/// D13/F-231: formats are sniffed from magic bytes and cover PNG, JPEG, GIF
/// (first frame), uncompressed BMP and WebP (B-006: lossy, lossless and
/// alpha; the first frame of an animation). Every path returns premultiplied
/// RGBA.
///
/// B-006: the byte/pixel ceilings are configurable at runtime through
/// `BITRAS_MAX_IMAGE_BYTES` and `BITRAS_MAX_IMAGE_PIXELS` (documented in
/// README; read once on the first decode) so applications with
/// high-resolution photos need no rebuild. The pixel default admits 48 MP
/// photos; the image store's own 256 MiB budget
/// (`bitras_core::image_store::MAX_STORE_BYTES`) still bounds one entry, and
/// a rejected image is reported with its reason instead of silently dropped.
const DEFAULT_MAX_IMAGE_BYTES: usize = 64 * 1024 * 1024;
const DEFAULT_MAX_IMAGE_PIXELS: u64 = 48_000_000;

/// First positive value wins; empty, zero or unparsable overrides fall back
/// to the built-in default.
fn parse_positive_usize(raw: Option<String>) -> Option<usize> {
    raw.and_then(|value| value.trim().parse::<usize>().ok())
        .filter(|value| *value > 0)
}

fn parse_positive_u64(raw: Option<String>) -> Option<u64> {
    raw.and_then(|value| value.trim().parse::<u64>().ok())
        .filter(|value| *value > 0)
}

fn max_image_bytes() -> usize {
    static CAP: OnceLock<usize> = OnceLock::new();
    *CAP.get_or_init(|| {
        parse_positive_usize(std::env::var("BITRAS_MAX_IMAGE_BYTES").ok())
            .unwrap_or(DEFAULT_MAX_IMAGE_BYTES)
    })
}

fn max_image_pixels() -> u64 {
    static CAP: OnceLock<u64> = OnceLock::new();
    *CAP.get_or_init(|| {
        parse_positive_u64(std::env::var("BITRAS_MAX_IMAGE_PIXELS").ok())
            .unwrap_or(DEFAULT_MAX_IMAGE_PIXELS)
    })
}

/// B-004: ceiling on the composited RGBA of one animation. Without it a
/// 4000x4000 64-frame GIF allocates ~4GiB (one full-canvas buffer per
/// frame). 128MiB allows 2 such frames; ordinary OSK animations are far
/// below it.
const MAX_ANIMATED_BYTES: usize = 128 * 1024 * 1024;

/// D7: the image store's contract is premultiplied RGBA, while
/// `Handle::Rgba` carries straight-alpha pixels. Premultiply once at the
/// store boundary so every backend (software tiny-skia, OpenGL,
/// Vulkan/WebGPU) sees one uniform alpha policy.
fn premultiply_rgba(pixels: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(pixels.len());
    for px in pixels.as_chunks::<4>().0.iter() {
        let a = px[3] as u16;
        out.push(((px[0] as u16 * a) / 255) as u8);
        out.push(((px[1] as u16 * a) / 255) as u8);
        out.push(((px[2] as u16 * a) / 255) as u8);
        out.push(px[3]);
    }
    // Defensive: malformed buffers are not expected (iced allocates exactly
    // w*h*4), but never silently drop trailing bytes.
    let tail = pixels.len() % 4;
    if tail != 0 {
        out.extend_from_slice(&pixels[pixels.len() - tail..]);
    }
    out
}

/// B-003: EXIF orientation (1..=8) from a JPEG/PNG container, 1 when
/// absent or unreadable. Orientation is metadata, not pixels, so a broken
/// EXIF block must not fail the image.
fn exif_orientation(data: &[u8]) -> u8 {
    let mut cursor = std::io::Cursor::new(data);
    let Ok(exif) = exif::Reader::new().read_from_container(&mut cursor) else {
        return 1;
    };
    exif.get_field(exif::Tag::Orientation, exif::In::PRIMARY)
        .and_then(|field| field.value.get_uint(0))
        .filter(|value| (1..=8).contains(value))
        .map(|value| value as u8)
        .unwrap_or(1)
}

/// B-003: apply an EXIF orientation to a w*h straight/premultiplied RGBA
/// buffer. This is a pure pixel permutation; dimensions swap for the four
/// transposed orientations (5..=8). Invalid orientation or length is a
/// no-op rather than a panic.
fn orient_rgba(width: u32, height: u32, pixels: Vec<u8>, orientation: u8) -> (u32, u32, Vec<u8>) {
    if !(2..=8).contains(&orientation) {
        return (width, height, pixels);
    }
    let (w, h) = (width as usize, height as usize);
    if pixels.len() != w.saturating_mul(h).saturating_mul(4) {
        return (width, height, pixels);
    }
    let swapped = matches!(orientation, 5..=8);
    let (ow, oh) = if swapped { (h, w) } else { (w, h) };
    let mut out = vec![0u8; pixels.len()];
    for oy in 0..oh {
        for ox in 0..ow {
            let (sx, sy) = match orientation {
                2 => (w - 1 - ox, oy),
                3 => (w - 1 - ox, h - 1 - oy),
                4 => (ox, h - 1 - oy),
                5 => (oy, ox),
                6 => (oy, h - 1 - ox),
                7 => (w - 1 - ox, h - 1 - oy),
                8 => (w - 1 - oy, ox),
                _ => unreachable!(),
            };
            let si = (sy * w + sx) * 4;
            let di = (oy * ow + ox) * 4;
            out[di..di + 4].copy_from_slice(&pixels[si..si + 4]);
        }
    }
    (ow as u32, oh as u32, out)
}

/// B-004: whether one more composited frame fits the total byte budget.
/// `frames + 1` because the caller is about to push the new frame.
fn animation_frame_fits(frame_bytes: usize, frames: usize, budget: usize) -> bool {
    frame_bytes
        .checked_mul(frames.saturating_add(1))
        .is_some_and(|bytes| bytes <= budget)
}

/// B-004: one clear line the first time a decode truncates an animation;
/// per-decode logging would spam every frame the image is redrawn.
fn warn_animation_budget(budget: usize) {
    static WARNED: std::sync::Once = std::sync::Once::new();
    WARNED.call_once(|| {
        bitras_core::bitras_warn!(
            "[bitras] animated image exceeds its {} MiB frame budget; truncating frames",
            budget / (1024 * 1024)
        )
    });
}

/// B-006: pure dimension check (unit-tested against the 48 MP default)
/// used by every decoder; the caller-supplied cap keeps the env-configured
/// ceiling out of the pure path.
fn checked_dims_with(width: u32, height: u32, max_pixels: u64) -> Option<usize> {
    if width == 0 || height == 0 {
        return None;
    }
    let pixels = (width as u64).checked_mul(height as u64)?;
    if pixels > max_pixels || pixels > usize::MAX as u64 / 4 {
        return None;
    }
    Some(pixels as usize)
}

fn checked_dims(width: u32, height: u32) -> Option<usize> {
    checked_dims_with(width, height, max_image_pixels())
}

/// Decode container bytes and register the pixels in the global image
/// store, returning the handle (F-023: backs SVG `<image>` resolution in
/// `svg.rs`; core stays zero-dependency and calls this through
/// `SvgDocument::resolve_images`).
pub(crate) fn decode_and_register(
    scope: &bitras_core::image_store::ImageScope,
    data: &[u8],
) -> Option<bitras_core::resources::handle::ImageHandle> {
    let (w, h, pixels) = match decode_image_detailed(data) {
        Ok(decoded) => decoded,
        Err(reason) => {
            // SVG embedded images resolve once per parsed document, so a
            // single line per document is enough context.
            static WARNED: std::sync::Once = std::sync::Once::new();
            WARNED.call_once(|| {
                bitras_core::bitras_warn!("[bitras] SVG embedded image dropped: {reason}")
            });
            return None;
        }
    };
    let id = scope.register(w, h, pixels).ok()?;
    Some(bitras_core::resources::handle::ImageHandle::new(id))
}

/// F-082 (#54): cap on concurrent background decodes; beyond it,
/// draws decode synchronously (bounded thread growth).
pub(crate) const MAX_PENDING_DECODES: usize = 4;

/// One decoded frame (F-083): full-canvas premultiplied RGBA
/// plus display delay in milliseconds (0 for still images).
pub(crate) struct DecodedFrame {
    pub width: u32,
    pub height: u32,
    pub pixels: Vec<u8>,
    pub delay_ms: u32,
}

/// One background-decode result (F-082/F-083): still images are
/// a 1-frame vec; animated GIFs carry every composited frame.
pub(crate) type DecodedImage = Option<Vec<DecodedFrame>>;

/// Animated image state (F-083): store ids per frame (frame 0 is
/// also the `image_ids` entry), per-frame delays, and the
/// playback start instant (set when the decode lands).
pub(crate) struct AnimatedImage {
    pub frame_ids: Vec<u64>,
    pub delays_ms: Vec<u32>,
    pub started: std::time::Instant,
}

/// Frame index for `elapsed_ms` into a looping delay cycle
/// (F-083; pure, unit-tested). Zero total delay -> last frame.
pub(crate) fn pick_animation_frame(delays_ms: &[u32], elapsed_ms: u64) -> usize {
    if delays_ms.is_empty() {
        return 0;
    }
    let total: u64 = delays_ms.iter().map(|d| *d as u64).sum();
    if total == 0 {
        return delays_ms.len() - 1;
    }
    let mut t = elapsed_ms % total;
    for (i, d) in delays_ms.iter().enumerate() {
        if t < *d as u64 {
            return i;
        }
        t -= *d as u64;
    }
    delays_ms.len() - 1
}
/// Frames-aware decode (F-083): GIFs yield every composited
/// frame with delays; everything else is the single-frame
/// `decode_image` wrapped as one frame.
fn decode_image_frames(data: &[u8]) -> DecodedImage {
    if data.starts_with(b"GIF87a") || data.starts_with(b"GIF89a") {
        return decode_gif_frames(data);
    }
    // F-088: animated PNGs decode every frame; stills fall through.
    if data.starts_with(&[137, 80, 78, 71, 13, 10, 26, 10]) {
        if let Some(frames) = decode_apng_frames(data) {
            return Some(frames);
        }
    }
    decode_image(data).map(|(w, h, pixels)| {
        vec![DecodedFrame {
            width: w,
            height: h,
            pixels,
            delay_ms: 0,
        }]
    })
}

/// Decode every GIF frame composited onto the logical screen
/// (F-083), honoring per-frame disposal (Keep/Background/
/// Previous). Capped at 64 frames; zero delays read as 100 ms.
fn decode_gif_frames(data: &[u8]) -> DecodedImage {
    decode_gif_frames_with_budget(data, MAX_ANIMATED_BYTES)
}

/// Budgeted GIF decode (B-004); the public path uses `MAX_ANIMATED_BYTES`,
/// tests pass a small budget to prove the loop truncates cleanly.
fn decode_gif_frames_with_budget(data: &[u8], budget: usize) -> DecodedImage {
    use gif::DisposalMethod;

    let mut options = gif::DecodeOptions::new();
    options.set_color_output(gif::ColorOutput::RGBA);
    let mut decoder = options.read_info(std::io::Cursor::new(data)).ok()?;
    let (w, h) = (decoder.width() as u32, decoder.height() as u32);
    let count = checked_dims(w, h)?;
    let frame_bytes = count.checked_mul(4)?;
    // A canvas/frame larger than the animation budget can never store a
    // frame; reject before allocating any canvas/snapshot buffer.
    if frame_bytes > budget {
        warn_animation_budget(budget);
        return None;
    }
    let mut canvas = vec![0u8; frame_bytes];
    let mut frames: Vec<DecodedFrame> = Vec::new();
    let mut prev_dispose = DisposalMethod::Keep;
    let mut prev_rect = (0usize, 0usize, 0usize, 0usize);
    let mut prev_snapshot: Option<Vec<u8>> = None;
    while let Some(frame) = decoder.read_next_frame().ok()? {
        // Budget check before snapshot/subframe work so a rejected frame
        // never allocates a full-canvas copy.
        if !animation_frame_fits(frame_bytes, frames.len(), budget) {
            warn_animation_budget(budget);
            break;
        }
        // Apply the previous frame's disposal before drawing this one.
        match prev_dispose {
            DisposalMethod::Background => {
                let (pl, pt, pw, ph) = prev_rect;
                for y in pt..(pt + ph).min(h as usize) {
                    for x in pl..(pl + pw).min(w as usize) {
                        let o = (y * w as usize + x) * 4;
                        canvas[o..o + 4].copy_from_slice(&[0, 0, 0, 0]);
                    }
                }
            }
            DisposalMethod::Previous => {
                if let Some(snap) = prev_snapshot.take() {
                    canvas = snap;
                }
            }
            _ => {}
        }
        let snapshot = if frame.dispose == DisposalMethod::Previous {
            Some(canvas.clone())
        } else {
            None
        };
        let fw = frame.width as usize;
        let fh = frame.height as usize;
        let left = frame.left as usize;
        let top = frame.top as usize;
        if frame.buffer.len() < fw.checked_mul(fh)?.checked_mul(4)? {
            return None;
        }
        for y in 0..fh {
            let dy = top + y;
            if dy >= h as usize {
                break;
            }
            for x in 0..fw {
                let dx = left + x;
                if dx >= w as usize {
                    break;
                }
                let si = (y * fw + x) * 4;
                let di = (dy * w as usize + dx) * 4;
                canvas[di..di + 4].copy_from_slice(&frame.buffer[si..si + 4]);
            }
        }
        let delay_ms = if frame.delay == 0 {
            100
        } else {
            frame.delay as u32 * 10
        };
        frames.push(DecodedFrame {
            width: w,
            height: h,
            pixels: premultiply_rgba(&canvas),
            delay_ms,
        });
        prev_dispose = frame.dispose;
        prev_rect = (left, top, fw, fh);
        prev_snapshot = snapshot;
        if frames.len() >= 64 {
            break;
        }
    }
    if frames.is_empty() {
        None
    } else {
        Some(frames)
    }
}

/// Sniff the container from magic bytes and decode to premultiplied RGBA.
fn decode_image(data: &[u8]) -> Option<(u32, u32, Vec<u8>)> {
    decode_image_detailed(data).ok()
}

/// B-006: like [`decode_image`], but the error carries a human-readable
/// reason (byte cap, pixel cap, unsupported container, corrupt stream) so
/// callers can report why an image was dropped instead of leaving a hole.
fn decode_image_detailed(data: &[u8]) -> Result<(u32, u32, Vec<u8>), String> {
    if data.len() > max_image_bytes() {
        return Err(byte_cap_message(data.len()));
    }
    let decoded = if data.starts_with(b"\x89PNG\r\n\x1a\n") {
        decode_png(data)
    } else if data.starts_with(&[0xFF, 0xD8, 0xFF]) {
        decode_jpeg(data)
    } else if data.starts_with(b"GIF87a") || data.starts_with(b"GIF89a") {
        decode_gif(data)
    } else if data.starts_with(b"BM") {
        decode_bmp(data)
    } else if is_webp(data) {
        decode_webp(data)
    } else if is_tiff(data) || is_qoi(data) || is_ico(data) {
        // F-231 (eval D-32): TIFF/QOI/ICO ride the `image` crate's
        // decoders (no pure-Rust AVIF decoder exists; AVIF stays an
        // explicit unsupported-format failure below).
        decode_via_image_crate(data)
    } else {
        return Err("unsupported image format (PNG, JPEG, GIF, BMP, WebP, TIFF, QOI and ICO are supported; AVIF is not)".into());
    };
    decoded.ok_or_else(|| decode_failure_reason(data))
}

/// RIFF container carrying the `WEBP` fourcc at offset 8.
fn is_webp(data: &[u8]) -> bool {
    data.starts_with(b"RIFF") && data.get(8..12) == Some(b"WEBP")
}

/// TIFF magic: little-endian `II*\0` or big-endian `MM\0*`.
fn is_tiff(data: &[u8]) -> bool {
    data.starts_with(b"II*\0") || data.starts_with(b"MM\0*")
}

/// QOI magic (`qoif`).
fn is_qoi(data: &[u8]) -> bool {
    data.starts_with(b"qoif")
}

/// ICO container magic (reserved `0`, type 1 = icon, count >= 1).
fn is_ico(data: &[u8]) -> bool {
    data.len() >= 6
        && data[0] == 0
        && data[1] == 0
        && data[2] == 1
        && data[3] == 0
        && (data[4] != 0 || data[5] != 0)
}

/// F-231 (eval D-32): TIFF/QOI/ICO via the `image` crate. Dimensions
/// are cap-checked before decoding so allocation stays bounded by
/// the configured pixel ceiling.
fn decode_via_image_crate(data: &[u8]) -> Option<(u32, u32, Vec<u8>)> {
    let dims_reader = ::image::ImageReader::new(std::io::Cursor::new(data))
        .with_guessed_format()
        .ok()?;
    let (w, h) = dims_reader.into_dimensions().ok()?;
    let count = checked_dims(w, h)?;
    let reader = ::image::ImageReader::new(std::io::Cursor::new(data))
        .with_guessed_format()
        .ok()?;
    let img = reader.decode().ok()?;
    let rgba = img.to_rgba8().into_raw();
    if rgba.len() != count.checked_mul(4)? {
        return None;
    }
    Some((w, h, premultiply_rgba(&rgba)))
}

/// B-006: WebP via the pure-Rust `image-webp` decoder -- lossy, lossless and
/// alpha; animations decode their first frame, matching the GIF sync path.
/// The decoder writes RGB when the file has no alpha channel, so expand to
/// RGBA before premultiplying for the store contract.
fn decode_webp(data: &[u8]) -> Option<(u32, u32, Vec<u8>)> {
    let mut decoder = image_webp::WebPDecoder::new(std::io::Cursor::new(data)).ok()?;
    let (w, h) = decoder.dimensions();
    let count = checked_dims(w, h)?;
    let size = count.checked_mul(4)?;
    // Keep the decoder's own buffers within the configured pixel ceiling.
    decoder.set_memory_limit(size);
    let mut buf = vec![0u8; decoder.output_buffer_size()?];
    decoder.read_image(&mut buf).ok()?;
    let rgba = if decoder.has_alpha() {
        buf
    } else {
        let mut rgba = Vec::with_capacity(size);
        for px in buf.as_chunks::<3>().0.iter() {
            rgba.extend_from_slice(&[px[0], px[1], px[2], 255]);
        }
        rgba
    };
    if rgba.len() != size {
        return None;
    }
    Some((w, h, premultiply_rgba(&rgba)))
}

fn byte_cap_message(len: usize) -> String {
    format!(
        "{len} bytes exceeds the {} MiB image byte cap (BITRAS_MAX_IMAGE_BYTES)",
        max_image_bytes() / (1024 * 1024)
    )
}

/// Classify a failed decode without decoding again: a known container whose
/// declared size exceeds the pixel cap is the one rejection the decoders
/// cannot name themselves (they only return `None`).
fn decode_failure_reason(data: &[u8]) -> String {
    if data.len() > max_image_bytes() {
        return byte_cap_message(data.len());
    }
    let format = if data.starts_with(b"\x89PNG\r\n\x1a\n") {
        Some("PNG")
    } else if data.starts_with(&[0xFF, 0xD8, 0xFF]) {
        Some("JPEG")
    } else if data.starts_with(b"GIF87a") || data.starts_with(b"GIF89a") {
        Some("GIF")
    } else if data.starts_with(b"BM") {
        Some("BMP")
    } else if is_webp(data) {
        Some("WebP")
    } else if is_tiff(data) {
        Some("TIFF")
    } else if is_qoi(data) {
        Some("QOI")
    } else if is_ico(data) {
        Some("ICO")
    } else {
        None
    };
    let Some(format) = format else {
        return "unsupported image format (PNG, JPEG, GIF, BMP, WebP, TIFF, QOI and ICO are supported; AVIF is not)".into();
    };
    if let Some((w, h)) = declared_dims(data) {
        if (w as u64).saturating_mul(h as u64) > max_image_pixels() {
            return format!(
                "{w}x{h} exceeds the {}-pixel image cap (BITRAS_MAX_IMAGE_PIXELS)",
                max_image_pixels()
            );
        }
    }
    format!("{format} decode failed (corrupt or truncated)")
}

/// Container-declared dimensions, used only to explain a failure. `None`
/// when the header itself is unreadable.
fn declared_dims(data: &[u8]) -> Option<(u32, u32)> {
    if data.starts_with(b"\x89PNG\r\n\x1a\n") {
        // IHDR: 8-byte signature, 4-byte length, "IHDR", width, height.
        let w = u32::from_be_bytes(data.get(16..20)?.try_into().ok()?);
        let h = u32::from_be_bytes(data.get(20..24)?.try_into().ok()?);
        return Some((w, h));
    }
    if data.starts_with(b"GIF87a") || data.starts_with(b"GIF89a") {
        let w = u16::from_le_bytes(data.get(6..8)?.try_into().ok()?) as u32;
        let h = u16::from_le_bytes(data.get(8..10)?.try_into().ok()?) as u32;
        return Some((w, h));
    }
    if data.starts_with(b"BM") {
        let w = i32::from_le_bytes(data.get(18..22)?.try_into().ok()?);
        let h = i32::from_le_bytes(data.get(22..26)?.try_into().ok()?);
        if w > 0 && h != 0 {
            return Some((w as u32, h.unsigned_abs()));
        }
        return None;
    }
    if data.starts_with(&[0xFF, 0xD8, 0xFF]) {
        let mut decoder = jpeg_decoder::Decoder::new(std::io::Cursor::new(data));
        decoder.read_info().ok()?;
        let info = decoder.info()?;
        return Some((info.width as u32, info.height as u32));
    }
    if is_webp(data) {
        let decoder = image_webp::WebPDecoder::new(std::io::Cursor::new(data)).ok()?;
        return Some(decoder.dimensions());
    }
    if is_qoi(data) {
        // QOI header: magic, width/height as big-endian u32.
        let w = u32::from_be_bytes(data.get(4..8)?.try_into().ok()?);
        let h = u32::from_be_bytes(data.get(8..12)?.try_into().ok()?);
        return Some((w, h));
    }
    if is_ico(data) {
        // First entry: width/height bytes (0 = 256).
        let d = |b: u8| if b == 0 { 256 } else { u32::from(b) };
        return Some((d(*data.get(6)?), d(*data.get(7)?)));
    }
    if is_tiff(data) {
        // Minimal first-IFD walk for tags 256 (width) / 257 (length).
        let le = data[0] == b'I';
        let rd16 = |o: usize| -> Option<u16> {
            let b = data.get(o..o + 2)?.try_into().ok()?;
            Some(if le {
                u16::from_le_bytes(b)
            } else {
                u16::from_be_bytes(b)
            })
        };
        let rd32 = |o: usize| -> Option<u32> {
            let b = data.get(o..o + 4)?.try_into().ok()?;
            Some(if le {
                u32::from_le_bytes(b)
            } else {
                u32::from_be_bytes(b)
            })
        };
        let ifd = rd32(4)? as usize;
        let n = rd16(ifd)? as usize;
        let (mut w, mut h) = (None, None);
        for i in 0..n {
            let e = ifd + 2 + i * 12;
            let tag = rd16(e)?;
            // SHORT (3) value sits in the first two value bytes; LONG (4) full word.
            let val = match rd16(e + 2)? {
                3 => u32::from(rd16(e + 8)?),
                4 => rd32(e + 8)?,
                _ => continue,
            };
            match tag {
                256 => w = Some(val),
                257 => h = Some(val),
                _ => {}
            }
        }
        return Some((w?, h?));
    }
    None
}

/// A dropped image reported to the application.
///
/// The same failure is never reported twice for one [`image::Id`]; call
/// [`take_image_failures`] from the update loop to surface a broken image
/// in the UI instead of only in the log.
#[derive(Debug, Clone)]
pub struct ImageFailure {
    /// The iced handle that failed (compare with `Handle::id()`).
    pub handle: image::Id,
    /// Where the bytes came from: `bytes`, `path`, or an icon source.
    pub source: String,
    /// Why the image was dropped (read/decode/limit failure).
    pub reason: String,
}

impl std::fmt::Display for ImageFailure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "image {:?} ({}) dropped: {}",
            self.handle, self.source, self.reason
        )
    }
}

impl std::error::Error for ImageFailure {}

/// Bounded queue shared by the warning path and the public drain.
static IMAGE_FAILURES: OnceLock<Mutex<Vec<ImageFailure>>> = OnceLock::new();

/// Drain the image failures recorded since the last call.
///
/// The queue is deduplicated per handle and capped at 128 entries, matching
/// the log dedupe; if the application never drains it, the oldest entry is
/// discarded first. Calls are safe from any thread.
mod decode;
mod poll;

pub(crate) use poll::{
    poll_pending_image_decodes, spawn_icon_decode, spawn_image_decode, PendingDecodes,
};

use decode::*;

pub fn take_image_failures() -> Vec<ImageFailure> {
    let failures = IMAGE_FAILURES.get_or_init(|| Mutex::new(Vec::new()));
    match failures.lock() {
        Ok(mut queue) => std::mem::take(&mut *queue),
        Err(poisoned) => std::mem::take(&mut *poisoned.into_inner()),
    }
}

fn record_image_failure(failure: ImageFailure) {
    let failures = IMAGE_FAILURES.get_or_init(|| Mutex::new(Vec::new()));
    let mut queue = match failures.lock() {
        Ok(guard) => guard,
        Err(poisoned) => poisoned.into_inner(),
    };
    if queue.len() >= 128 {
        queue.remove(0);
    }
    queue.push(failure);
}

/// B-006: report a dropped image once per handle (not per frame), with the
/// reason, so a missing image is explained instead of silently absent.
/// Bounded to 128 handles so a UI full of broken icons cannot grow the set
/// or the log without limit. The same first failure is also queued for
/// [`take_image_failures`] so the application can react.
fn warn_image_failure(handle_id: image::Id, source: &str, reason: &str) {
    static WARNED: OnceLock<Mutex<HashSet<image::Id>>> = OnceLock::new();
    let warned = WARNED.get_or_init(|| Mutex::new(HashSet::new()));
    let Ok(mut warned) = warned.lock() else {
        return;
    };
    if warned.len() >= 128 || !warned.insert(handle_id) {
        return;
    }
    drop(warned);
    record_image_failure(ImageFailure {
        handle: handle_id,
        source: source.to_string(),
        reason: reason.to_string(),
    });
    bitras_core::bitras_warn!("[bitras] image {handle_id:?} ({source}) dropped: {reason}");
}

const ICON_READ_FAILURE: &str =
    "icon file unreadable, not a regular file, unsupported extension, or above the byte cap";

fn invalid_image_error(message: String) -> image::Error {
    image::Error::Invalid(std::sync::Arc::new(std::io::Error::new(
        std::io::ErrorKind::InvalidData,
        message,
    ))
        as std::sync::Arc<dyn std::error::Error + Send + Sync>)
}

/// Convert one decoded PNG frame/subframe buffer to straight-alpha
/// RGBA (F-088); callers premultiply for the store contract.
fn png_output_to_rgba(buf: &[u8], out: &png::OutputInfo) -> Option<Vec<u8>> {
    use png::ColorType;

    let count = checked_dims(out.width, out.height)?;
    let mut rgba = Vec::with_capacity(count * 4);
    match out.color_type {
        ColorType::Rgba => {
            if buf.len() < count * 4 {
                return None;
            }
            rgba.extend_from_slice(&buf[..count * 4]);
        }
        ColorType::Rgb => {
            if buf.len() < count * 3 {
                return None;
            }
            for px in buf[..count * 3].as_chunks::<3>().0.iter() {
                rgba.extend_from_slice(&[px[0], px[1], px[2], 255]);
            }
        }
        ColorType::GrayscaleAlpha => {
            if buf.len() < count * 2 {
                return None;
            }
            for px in buf[..count * 2].as_chunks::<2>().0.iter() {
                rgba.extend_from_slice(&[px[0], px[0], px[0], px[1]]);
            }
        }
        ColorType::Grayscale => {
            if buf.len() < count {
                return None;
            }
            for &g in &buf[..count] {
                rgba.extend_from_slice(&[g, g, g, 255]);
            }
        }
        _ => return None,
    }
    Some(rgba)
}

use super::BitrasRenderer;

/// G19: bounded cache of PNG dimensions keyed by image id.
///
/// The first frame decodes the same PNG up to three times (load_image ->
/// measure_image -> draw_image); measuring and layout only ever need (w, h),
/// never the pixel buffer. An image's dimensions are immutable for the life of
/// its handle, so caching them by id can never go stale (unlike pixel data,
/// which the image store owns once drawn). Draw registers the full buffer in
/// the store; this cache only kills the size-only re-decode in load/measure.
pub(super) fn png_dims(id: image::Id) -> Option<(u32, u32)> {
    // F4-consistent poison recovery (like `lock_store`): a poisoned dims
    // cache still serves its entries instead of silently missing.
    png_dims_cache()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .get(&id)
        .copied()
}

pub(super) fn cache_png_dims(id: image::Id, dims: (u32, u32)) {
    let mut c = png_dims_cache().lock().unwrap_or_else(|e| e.into_inner());
    // B-014: evict one entry instead of flushing all 128 dims (a flush would
    // re-decode every live image's header on the next layout pass).
    while c.len() >= 128 {
        let Some(victim) = c.keys().next().copied() else {
            break;
        };
        c.remove(&victim);
    }
    c.insert(id, dims);
}

pub(super) fn png_dims_cache() -> &'static Mutex<HashMap<image::Id, (u32, u32)>> {
    static CACHE: OnceLock<Mutex<HashMap<image::Id, (u32, u32)>>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Validate + read an icon file for `Handle::Path` (file icons). Rules
/// (read-only A5-style): one of the decoded extensions; `..` components
/// rejected; must be a file; size capped. Symlinks are allowed -- icon themes
/// (`/usr/share/icons`) rely on them. B-006: the size cap is the same
/// configurable byte cap used for `Handle::Bytes`, so a photo passed by path
/// is not rejected by a stricter secondary limit.
pub(super) fn read_icon_file(path: &std::path::Path) -> Option<Vec<u8>> {
    use std::path::Component;
    let ext = path.extension().and_then(|e| e.to_str());
    if !matches!(ext, Some("png" | "jpg" | "jpeg" | "gif" | "bmp" | "webp")) {
        return None;
    }
    if path.components().any(|c| matches!(c, Component::ParentDir)) {
        return None;
    }
    let meta = std::fs::metadata(path).ok()?;
    if !meta.is_file() || meta.len() > max_image_bytes() as u64 {
        return None;
    }
    std::fs::read(path).ok()
}

impl image::Renderer for BitrasRenderer {
    type Handle = image::Handle;

    fn load_image(&self, handle: &Self::Handle) -> Result<image::Allocation, image::Error> {
        // Fast path: already drawn images have tracked dimensions in the store.
        if let Some(store_id) = self.image_ids.get(&handle.id()) {
            // D19: a measured/drawn image is a live user of the entry.
            if let Some((w, h)) = bitras_core::image_store::get_image_dims(*store_id) {
                // SAFETY: same argument as the `allocate` below -- the
                // handle owns its pixel data and the store entry is
                // live (dims just read back), so the returned
                // Allocation stays valid for the handle's lifetime.
                return unsafe { Ok(image::allocate(handle, iced_core::Size::new(w, h))) };
            }
        }
        let (w, h) = match handle {
            image::Handle::Rgba { width, height, .. } => (*width, *height),
            image::Handle::Bytes(_, data) => {
                let id = handle.id();
                if let Some((w, h)) = png_dims(id) {
                    (w, h)
                } else {
                    let (w, h, _pixels) = decode_image_detailed(data).map_err(|reason| {
                        warn_image_failure(id, "bytes", &reason);
                        invalid_image_error(format!("failed to decode image: {reason}"))
                    })?;
                    cache_png_dims(id, (w, h));
                    (w, h)
                }
            }
            image::Handle::Path(_, path) => {
                let id = handle.id();
                let source = path.display().to_string();
                let Some(data) = read_icon_file(path) else {
                    warn_image_failure(id, &source, ICON_READ_FAILURE);
                    return Err(invalid_image_error(format!(
                        "icon file unreadable: {ICON_READ_FAILURE}"
                    )));
                };
                let (w, h, _pixels) = decode_image_detailed(&data).map_err(|reason| {
                    warn_image_failure(id, &source, &reason);
                    invalid_image_error(format!("failed to decode icon image: {reason}"))
                })?;
                cache_png_dims(id, (w, h));
                (w, h)
            }
        };
        // NOTE (N1): registration happens ONLY in draw_image, which has &mut
        // self for id tracking. Registering here would leak: load_image only
        // has &self and could never unregister the entry again.
        let size = iced_core::Size::new(w, h);
        // SAFETY: `image::allocate` is unsafe because it requires the caller to
        // guarantee that the image data backing `handle` is valid and accessible
        // for the lifetime of the returned Allocation. We satisfy this because
        // `handle` itself owns (Rgba pixels) or borrows (Bytes) the data, and
        // iced guarantees the handle outlives its allocations; the global
        // image store additionally holds a registered copy once drawn.
        unsafe { Ok(image::allocate(handle, size)) }
    }

    fn measure_image(&self, handle: &Self::Handle) -> Option<iced_core::Size<u32>> {
        // C6: tracked images resolve via the store...
        let id = handle.id();
        if let Some(store_id) = self.image_ids.get(&id) {
            // F-082: while a decode is pending the store entry is a
            // 1x1 placeholder -- its dims must not shadow the real
            // ones (cached by load_image/G19 or decoded below).
            let pending = self.pending_image_decodes.contains_key(&id);
            if pending {
                if let Some((w, h)) = png_dims(id) {
                    return Some(iced_core::Size::new(w, h));
                }
            } else if let Some((w, h)) = bitras_core::image_store::get_image_dims(*store_id) {
                return Some(iced_core::Size::new(w, h));
            }
        }
        // ...untracked ones decode for dimensions WITHOUT registering (N1):
        // measuring must never grow the store.
        match handle {
            image::Handle::Rgba { width, height, .. } => {
                Some(iced_core::Size::new(*width, *height))
            }
            image::Handle::Bytes(_, data) => {
                let id = handle.id();
                match png_dims(id) {
                    Some((w, h)) => Some(iced_core::Size::new(w, h)),
                    None => match decode_image_detailed(data) {
                        Ok((w, h, _)) => {
                            cache_png_dims(id, (w, h));
                            Some(iced_core::Size::new(w, h))
                        }
                        Err(reason) => {
                            warn_image_failure(id, "bytes", &reason);
                            None
                        }
                    },
                }
            }
            image::Handle::Path(_, path) => {
                let source = path.display().to_string();
                let Some(data) = read_icon_file(path) else {
                    warn_image_failure(id, &source, ICON_READ_FAILURE);
                    return None;
                };
                match decode_image_detailed(&data) {
                    Ok((w, h, _)) => {
                        cache_png_dims(id, (w, h));
                        Some(iced_core::Size::new(w, h))
                    }
                    Err(reason) => {
                        warn_image_failure(id, &source, &reason);
                        None
                    }
                }
            }
        }
    }

    fn draw_image(
        &mut self,
        image: image::Image<Self::Handle>,
        bounds: iced_core::Rectangle,
        clip_bounds: iced_core::Rectangle,
    ) {
        // D6: iced's per-draw clip is authoritative (container/scroll
        // viewport); using only the layer clip let images overflow.
        let clip =
            crate::renderer::clip_with_bounds_transformed(self.clip, clip_bounds, self.transform);
        draw_image_node(self, image, bounds, self.transform, clip);
    }
}

/// Shared worker for [`image::Renderer::draw_image`] and the canvas
/// pipeline: registers/decodes the handle (D1/D7/D19/D20) and pushes the
/// `Image` node with the caller-supplied screen-space `clip` and the node
/// `transform` (identity or frame-local, already composed with any outer
/// transformation by the caller).
/// Register the 1x1 transparent placeholder used while a background decode
/// is in flight; inserts it into `image_ids` on success (B-013).
pub(super) fn register_placeholder(
    renderer: &mut BitrasRenderer,
    handle_id: image::Id,
) -> Option<u64> {
    match renderer.image_scope.register(1, 1, vec![0, 0, 0, 0]) {
        Ok(id) => {
            renderer.image_ids.insert(handle_id, id);
            Some(id)
        }
        Err(err) => {
            static WARNED: std::sync::Once = std::sync::Once::new();
            WARNED.call_once(|| {
                bitras_core::bitras_warn!(
                    "[bitras] image placeholder rejected ({err}); image dropped"
                )
            });
            None
        }
    }
}

pub(crate) fn draw_image_node(
    renderer: &mut BitrasRenderer,
    image: image::Image<image::Handle>,
    bounds: iced_core::Rectangle,
    transform: Option<[f32; 16]>,
    clip: Option<BitrasRect>,
) {
    let handle = &image.handle;
    // D1: one handle maps to one stable store id. Re-registering on every
    // draw invalidated IDs that earlier commands in the SAME frame had
    // already recorded, so a repeated handle lost all but its last copy.
    // Reuse the live entry; only decode/register on the first draw or
    // after the bounded store evicted it (A3).
    let handle_id = handle.id();
    // F-082 (#54): harvest finished background decodes first, so
    // a just-completed image swaps in this very frame.
    poll_pending_image_decodes(
        &renderer.image_scope,
        &mut renderer.pending_image_decodes,
        &mut renderer.image_ids,
        &mut renderer.animated_images,
    );
    // D19: this draw is a use; refreshing the LRU clock here keeps a
    // handle that is redrawn every frame ahead of one-shot registrations.
    let cached = renderer
        .image_ids
        .get(&handle_id)
        .copied()
        .filter(|id| bitras_core::image_store::get_image_dims(*id).is_some());
    let id = if let Some(id) = cached {
        id
    } else {
        // Cold-path logs only (B-006): one line per failing handle with the
        // reason, never once per frame (S-G2); `warn_image_failure` dedupes.
        match handle {
            image::Handle::Rgba {
                width,
                height,
                pixels,
                ..
            } => {
                // D7: iced hands over straight-alpha pixels; the store
                // and all backends expect premultiplied RGBA. B-013: a
                // mismatched buffer is logged and dropped, not registered
                // as a silent lookup miss.
                match renderer
                    .image_scope
                    .register(*width, *height, premultiply_rgba(pixels))
                {
                    Ok(id) => {
                        renderer.image_ids.insert(handle_id, id);
                        id
                    }
                    Err(err) => {
                        warn_image_failure(
                            handle_id,
                            "rgba",
                            &format!("invalid RGBA buffer ({err})"),
                        );
                        return;
                    }
                }
            }
            image::Handle::Bytes(_, data) => {
                if renderer.pending_image_decodes.contains_key(&handle_id) {
                    // Decode in flight (placeholder evicted from the
                    // store): re-register a placeholder and reuse it.
                    match renderer
                        .image_ids
                        .get(&handle_id)
                        .copied()
                        // L2: an evicted placeholder id must not be reused.
                        .filter(|pid| bitras_core::image_store::get_image_dims(*pid).is_some())
                    {
                        Some(pid) => pid,
                        None => {
                            let Some(pid) = register_placeholder(renderer, handle_id) else {
                                return;
                            };
                            pid
                        }
                    }
                } else if renderer.pending_image_decodes.len() >= MAX_PENDING_DECODES {
                    // Concurrency cap: decode synchronously.
                    let (w, h, pixels) = match decode_image_detailed(data) {
                        Ok(decoded) => decoded,
                        Err(reason) => {
                            warn_image_failure(handle_id, "bytes", &reason);
                            return;
                        }
                    };
                    let id = match renderer.image_scope.register(w, h, pixels) {
                        Ok(id) => id,
                        Err(err) => {
                            warn_image_failure(
                                handle_id,
                                "bytes",
                                &format!("rejected by the image store ({err})"),
                            );
                            return;
                        }
                    };
                    renderer.image_ids.insert(handle_id, id);
                    id
                } else {
                    // F-082: background decode; 1x1 transparent
                    // placeholder draws until the poll swaps it out.
                    let rx = spawn_image_decode(handle_id, data.to_vec());
                    let Some(placeholder) = register_placeholder(renderer, handle_id) else {
                        return;
                    };
                    renderer.pending_image_decodes.insert(handle_id, rx);
                    placeholder
                }
            }
            image::Handle::Path(_, path) => {
                if renderer.pending_image_decodes.contains_key(&handle_id) {
                    match renderer
                        .image_ids
                        .get(&handle_id)
                        .copied()
                        // L2: an evicted placeholder id must not be reused.
                        .filter(|pid| bitras_core::image_store::get_image_dims(*pid).is_some())
                    {
                        Some(pid) => pid,
                        None => {
                            let Some(pid) = register_placeholder(renderer, handle_id) else {
                                return;
                            };
                            pid
                        }
                    }
                } else if renderer.pending_image_decodes.len() >= MAX_PENDING_DECODES {
                    let source = path.display().to_string();
                    let Some(data) = read_icon_file(path) else {
                        warn_image_failure(handle_id, &source, ICON_READ_FAILURE);
                        return;
                    };
                    let (w, h, pixels) = match decode_image_detailed(&data) {
                        Ok(decoded) => decoded,
                        Err(reason) => {
                            warn_image_failure(handle_id, &source, &reason);
                            return;
                        }
                    };
                    let id = match renderer.image_scope.register(w, h, pixels) {
                        Ok(id) => id,
                        Err(err) => {
                            warn_image_failure(
                                handle_id,
                                &source,
                                &format!("rejected by the image store ({err})"),
                            );
                            return;
                        }
                    };
                    renderer.image_ids.insert(handle_id, id);
                    id
                } else {
                    let rx = spawn_icon_decode(handle_id, path.clone());
                    let Some(placeholder) = register_placeholder(renderer, handle_id) else {
                        return;
                    };
                    renderer.pending_image_decodes.insert(handle_id, rx);
                    placeholder
                }
            }
        }
    };
    // F-083: animated GIFs pick their current frame by elapsed
    // time since the decode landed (looping forever).
    let id = match renderer.animated_images.get(&handle_id) {
        Some(anim) => {
            let elapsed = anim.started.elapsed().as_millis() as u64;
            anim.frame_ids[pick_animation_frame(&anim.delays_ms, elapsed)]
        }
        None => id,
    };
    // D20: this handle is live in the current frame; the GC in
    // `BitrasRenderer::clear` uses this clock to keep it mapped.
    renderer.note_image_use(handle_id);

    renderer.scene.add(Node {
        transform,
        opacity: image.opacity.clamp(0.0, 1.0),
        // D6: iced's per-draw clip is authoritative (container/scroll
        // viewport); using only the layer clip let images overflow.
        clip,
        clip_path: None,
        mask_filter: None,
        kind: NodeKind::Image(bitras_core::scene::ImageNode {
            rect: BitrasRect::new(bounds.x, bounds.y, bounds.width, bounds.height),
            handle: bitras_core::resources::handle::ImageHandle(id),
            // F-008: forward iced's rotation/filter instead of dropping
            // them (tiny-skia reference honors both; Rotation -> radians
            // via From, same conversion as the reference).
            rotation: f32::from(image.rotation),
            filter: match image.filter_method {
                image::FilterMethod::Linear => bitras_core::scene::ImageFilter::Bilinear,
                image::FilterMethod::Nearest => bitras_core::scene::ImageFilter::Nearest,
            },
            // F-012: forward border_radius/snap (wgpu honors both).
            border_radius: [
                image.border_radius.top_left,
                image.border_radius.top_right,
                image.border_radius.bottom_right,
                image.border_radius.bottom_left,
            ],
            // iced 0.15 removed `Image::snap`; images are never snapped to the
            // pixel grid (0.14 default was also `false`).
            snap: false,
            // iced's Image has no repeat/nine-slice surface (F-069).
            repeat: bitras_core::scene::ImageRepeat::ClampToEdge,
            nine_slice: None,
        }),
    });
}

#[cfg(test)]
mod tests;
