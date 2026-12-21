//! Global image store for decoded RGBA pixel data.
//!
//! Images are registered with a unique ID and can be looked up by
//! [`ImageHandle`](crate::resources::handle::ImageHandle) during rendering.
//! This store is backend-agnostic -- any backend can read from it.

use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

/// Raw decoded image data: `(width, height, rgba_pixels)`.
pub type ImageData = (u32, u32, Vec<u8>);

/// Maximum number of entries in the global image store (A3). Registration
/// beyond this evicts the least-recently-used entry, so an image that is
/// displayed every frame is not displaced by a stream of one-shot images.
pub const MAX_STORE_ENTRIES: usize = 256;

/// Maximum total pixel bytes held by the store (~256 MiB). Enforced with the
/// same least-recently-used eviction as [`MAX_STORE_ENTRIES`].
pub const MAX_STORE_BYTES: usize = 256 * 1024 * 1024;

/// Why [`register_image`] / [`ImageScope::register`] refused a buffer.
///
/// B-013: registration used to return an ID even for an invalid buffer; the
/// ID then resolved to a silent lookup miss. A `Result` makes the rejection
/// visible at the call site.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum ImageStoreError {
    /// `width` or `height` is zero; the store never holds empty images.
    EmptyDimensions,
    /// `width * height * 4` does not fit in `usize`.
    PixelCountOverflow,
    /// `pixels.len()` is not exactly `width * height * 4`.
    LengthMismatch { expected: usize, actual: usize },
    /// A single image is larger than the whole store budget.
    ExceedsStoreBudget { bytes: usize, max: usize },
}

impl std::fmt::Display for ImageStoreError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::EmptyDimensions => write!(f, "image dimensions must be non-zero"),
            Self::PixelCountOverflow => write!(f, "image dimensions overflow usize"),
            Self::LengthMismatch { expected, actual } => write!(
                f,
                "image pixel buffer has {actual} bytes, expected {expected} (RGBA8)"
            ),
            Self::ExceedsStoreBudget { bytes, max } => write!(
                f,
                "image needs {bytes} bytes, above the {max} byte store budget"
            ),
        }
    }
}

impl std::error::Error for ImageStoreError {}

/// Process-lifetime image-store counters (F-149 wiring into
/// `FrameTiming::registrations` / `::store_evictions` as
/// per-frame deltas by the backends).
static REGISTRATIONS_TOTAL: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
static STORE_EVICTIONS_TOTAL: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// Monotonic image-ID source. Never reset by [`clear_image_store`], so a stale
/// handle can never resolve to a later image.
static NEXT_IMAGE_ID: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
/// Scope IDs start at 1; 0 is reserved for images registered through the
/// unscoped [`register_image`] API.
static NEXT_SCOPE_ID: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
const GLOBAL_IMAGE_SCOPE: u64 = 0;

pub fn registrations_total() -> u64 {
    REGISTRATIONS_TOTAL.load(std::sync::atomic::Ordering::Relaxed)
}

pub fn store_evictions_total() -> u64 {
    STORE_EVICTIONS_TOTAL.load(std::sync::atomic::Ordering::Relaxed)
}

/// Access-order metadata for the store. Kept out of the public map so the
/// `HashMap<u64, ImageData>` API stays unchanged for every backend.
#[derive(Default)]
struct LruState {
    clock: u64,
    last_used: HashMap<u64, u64>,
    /// B-013: image id -> owning [`ImageScope`] id (0 = global owner).
    /// Kept beside the LRU metadata so the public
    /// `HashMap<u64, ImageData>` stays unchanged for backends.
    owners: HashMap<u64, u64>,
}

fn lru_state() -> &'static Mutex<LruState> {
    static LRU: OnceLock<Mutex<LruState>> = OnceLock::new();
    LRU.get_or_init(|| Mutex::new(LruState::default()))
}

/// Lock the LRU metadata, recovering from poisoning like [`lock_store`].
fn lock_lru() -> std::sync::MutexGuard<'static, LruState> {
    lru_state().lock().unwrap_or_else(|e| e.into_inner())
}

fn mark_used(lru: &mut LruState, id: u64) {
    lru.clock = lru.clock.wrapping_add(1);
    lru.last_used.insert(id, lru.clock);
}

/// Evict from `store` until both limits hold, choosing the live entry with
/// the smallest last-used clock. Entries with no metadata (registered before
/// instrumentation or inserted directly by a test) are treated as oldest.
fn evict_to_limits(
    store: &mut HashMap<u64, ImageData>,
    lru: &mut LruState,
    max_entries: usize,
    max_bytes: usize,
) {
    // F27 (remainder): account reserved capacity, not just len -- a
    // Vec with len inside the budget can still hold far more memory.
    let mut total_bytes = store
        .values()
        .map(|(_, _, pixels)| pixels.capacity())
        .sum::<usize>();
    while store.len() > max_entries || total_bytes > max_bytes {
        let victim = store
            .keys()
            .min_by_key(|id| lru.last_used.get(id).copied().unwrap_or(0))
            .copied();
        let Some(victim) = victim else {
            break;
        };
        if let Some((_, _, pixels)) = store.remove(&victim) {
            total_bytes = total_bytes.saturating_sub(pixels.capacity());
            STORE_EVICTIONS_TOTAL.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        }
        lru.last_used.remove(&victim);
        lru.owners.remove(&victim);
    }
}

/// Access the global image store.
/// F4 audit (2026-09-17, owner): two-window daemon SAFE -- all cross-thread
/// state here is `Mutex`/`AtomicU64`-guarded (`STORE`, `NEXT_ID`); no
/// `Rc`/`RefCell` in production paths; the only `spawn` is a poison-test.
pub fn image_store() -> &'static Mutex<HashMap<u64, ImageData>> {
    static STORE: OnceLock<Mutex<HashMap<u64, ImageData>>> = OnceLock::new();
    STORE.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Lock the global store, recovering from poisoning instead of panicking.
/// A panic while the lock is held (e.g. an allocator failure on a hot path)
/// must degrade gracefully, never brick rendering permanently.
pub fn lock_store() -> std::sync::MutexGuard<'static, HashMap<u64, ImageData>> {
    image_store().lock().unwrap_or_else(|e| e.into_inner())
}

/// Shelf packer for texture atlases (F-086, audit #62): packs
/// rectangles left-to-right into rows, wrapping to a new row when
/// full. Deterministic; `reset()` starts a fresh atlas generation.
#[derive(Debug, Clone, Copy)]
pub struct ShelfPacker {
    width: u32,
    height: u32,
    x: u32,
    y: u32,
    row_h: u32,
}

impl ShelfPacker {
    pub fn new(width: u32, height: u32) -> Self {
        Self {
            width,
            height,
            x: 0,
            y: 0,
            row_h: 0,
        }
    }

    /// Place a `wxh` rect; returns its top-left corner, or `None`
    /// when it (or the remaining rows) no longer fit.
    pub fn pack(&mut self, w: u32, h: u32) -> Option<(u32, u32)> {
        if w == 0 || h == 0 || w > self.width || h > self.height {
            return None;
        }
        let next_x = match self.x.checked_add(w) {
            Some(v) if v <= self.width => v,
            _ => {
                self.x = 0;
                self.y = self.y.checked_add(self.row_h)?;
                self.row_h = 0;
                w
            }
        };
        if self.y.checked_add(h)? > self.height {
            return None;
        }
        let pos = (self.x, self.y);
        self.x = next_x;
        self.row_h = self.row_h.max(h);
        Some(pos)
    }

    /// Start over (new atlas generation).
    pub fn reset(&mut self) {
        self.x = 0;
        self.y = 0;
        self.row_h = 0;
    }
}

/// Number of mip levels for a `wxh` texture (F-072, audit #48):
/// full chain down to 1x1.
pub fn mip_level_count(w: u32, h: u32) -> u32 {
    let mut levels = 1u32;
    let (mut w, mut h) = (w.max(1), h.max(1));
    while w > 1 || h > 1 {
        w = (w / 2).max(1);
        h = (h / 2).max(1);
        levels += 1;
    }
    levels
}

/// Area-weighted box downscale of packed RGBA8 (F-072): each
/// destination pixel averages the source rectangle it covers
/// (fractional edges weighted). Same-size input returns a clone;
/// degenerate input returns an empty vec.
pub fn downscale_rgba8_box(src: &[u8], w: u32, h: u32, nw: u32, nh: u32) -> Vec<u8> {
    if w == 0 || h == 0 || nw == 0 || nh == 0 {
        return Vec::new();
    }
    // Checked arithmetic: the naive product wraps (release) or panics
    // (debug) for extreme dimensions, which could bypass the length
    // guard below on 32-bit targets.
    let Some(needed) = (w as usize)
        .checked_mul(h as usize)
        .and_then(|n| n.checked_mul(4))
    else {
        return Vec::new();
    };
    if src.len() < needed {
        return Vec::new();
    }
    if nw == w && nh == h {
        return src[..needed].to_vec();
    }
    let Some(out_len) = (nw as usize)
        .checked_mul(nh as usize)
        .and_then(|n| n.checked_mul(4))
    else {
        return Vec::new();
    };
    // This is a *downscale* primitive: never allocate more output bytes
    // than the validated input buffer (callers clamp to source dims; this
    // also blocks accidental huge upscale allocations from a bad rect).
    if out_len > src.len() {
        return Vec::new();
    }
    // Keep dimensions as integers: casting u32 dims to f32 loses precision
    // above 2^24 (extra/missing rows and out-of-bounds indices). f64 holds
    // every u32 exactly, and the integer row/column bounds stay within
    // [0, w]/[0, h] so every index is in range.
    let (wf, hf) = (w as f64, h as f64);
    let sx = wf / nw as f64;
    let sy = hf / nh as f64;
    let mut out = vec![0u8; out_len];
    for dy in 0..nh {
        let y0 = dy as f64 * sy;
        let y1 = ((dy as f64 + 1.0) * sy).min(hf);
        let y_lo = (y0.floor() as u64).min(h as u64);
        let y_hi = (y1.ceil() as u64).min(h as u64);
        for dx in 0..nw {
            let x0 = dx as f64 * sx;
            let x1 = ((dx as f64 + 1.0) * sx).min(wf);
            let x_lo = (x0.floor() as u64).min(w as u64);
            let x_hi = (x1.ceil() as u64).min(w as u64);
            let mut acc = [0f64; 4];
            let mut total = 0f64;
            for syi in y_lo..y_hi {
                let wy = ((syi as f64 + 1.0).min(y1) - (syi as f64).max(y0)).max(0.0);
                if wy <= 0.0 {
                    continue;
                }
                for sxi in x_lo..x_hi {
                    let wx = ((sxi as f64 + 1.0).min(x1) - (sxi as f64).max(x0)).max(0.0);
                    let wt = wx * wy;
                    if wt > 0.0 {
                        let idx = (syi as usize * w as usize + sxi as usize) * 4;
                        for c in 0..4 {
                            acc[c] += src[idx + c] as f64 * wt;
                        }
                        total += wt;
                    }
                }
            }
            let oidx = (dy as usize * nw as usize + dx as usize) * 4;
            if total > 0.0 {
                for c in 0..4 {
                    out[oidx + c] = (acc[c] / total).round().clamp(0.0, 255.0) as u8;
                }
            }
        }
    }
    out
}

/// Register decoded RGBA pixels in the global image store.
///
/// IDs are monotonically increasing (atomic counter). They never wrap in practice
/// (u64::MAX is astronomically large). The integration layer is responsible for
/// calling [`unregister_image`] when an image is no longer needed; renderers
/// that own a whole image set should use [`ImageScope`] so teardown is one call.
///
/// Entries beyond [`MAX_STORE_ENTRIES`] / [`MAX_STORE_BYTES`] evict the
/// least-recently-used entry first (see [`get_image`] / [`touch_image`]).
///
/// B-013: an invalid buffer is rejected with [`ImageStoreError`] instead of
/// returning an ID that would silently miss on lookup. `Ok(_)` means the image
/// was validated and inserted (an image larger than the whole store budget is
/// an error, not an entry that evicts everything and vanishes).
///
/// (G30) The returned ID is `#[must_use]`: silently dropping it leaks one
/// store entry until eviction.
#[must_use = "the returned image id must be stored or unregistered; dropping it leaks the entry until eviction"]
pub fn register_image(width: u32, height: u32, pixels: Vec<u8>) -> Result<u64, ImageStoreError> {
    register_image_in(GLOBAL_IMAGE_SCOPE, width, height, pixels)
}

/// Validate RGBA8 dimensions against the buffer before touching the store.
fn validate_image(width: u32, height: u32, pixels: &[u8]) -> Result<(), ImageStoreError> {
    if width == 0 || height == 0 {
        return Err(ImageStoreError::EmptyDimensions);
    }
    let expected = (width as usize)
        .checked_mul(height as usize)
        .and_then(|n| n.checked_mul(4))
        .ok_or(ImageStoreError::PixelCountOverflow)?;
    if pixels.len() != expected {
        return Err(ImageStoreError::LengthMismatch {
            expected,
            actual: pixels.len(),
        });
    }
    if expected > MAX_STORE_BYTES {
        return Err(ImageStoreError::ExceedsStoreBudget {
            bytes: expected,
            max: MAX_STORE_BYTES,
        });
    }
    Ok(())
}

fn register_image_in(
    scope: u64,
    width: u32,
    height: u32,
    mut pixels: Vec<u8>,
) -> Result<u64, ImageStoreError> {
    validate_image(width, height, &pixels)?;
    // The byte budget counts `len()`, so drop any excess reserved capacity
    // before the buffer enters the store.
    if pixels.capacity() > pixels.len() {
        pixels.shrink_to_fit();
    }
    let id = NEXT_IMAGE_ID.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    {
        // Lock order is always store -> LRU (same as get/unregister), so a
        // concurrent lookup that holds the store cannot deadlock against
        // eviction.
        let mut store = lock_store();
        store.insert(id, (width, height, pixels));
        REGISTRATIONS_TOTAL.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let mut lru = lock_lru();
        mark_used(&mut lru, id);
        lru.owners.insert(id, scope);
        evict_to_limits(&mut store, &mut lru, MAX_STORE_ENTRIES, MAX_STORE_BYTES);
    }
    Ok(id)
}

/// B-013: owner of a whole image set (one renderer, window or document).
///
/// Images registered through the scope are removed together when the scope is
/// dropped or [`clear`](Self::clear)ed, instead of waiting for LRU eviction.
/// IDs stay globally unique and lookups remain by `u64`, so backends and scene
/// nodes need no changes; isolation is lifetime/memory ownership, not a second
/// ID space. The process-wide entry/byte budgets still bound the sum across
/// scopes.
#[derive(Debug)]
pub struct ImageScope {
    id: u64,
}

impl ImageScope {
    /// Create an empty scope. Its images live until the scope is cleared or
    /// dropped.
    pub fn new() -> Self {
        Self {
            id: NEXT_SCOPE_ID.fetch_add(1, std::sync::atomic::Ordering::Relaxed),
        }
    }

    /// Register an image owned by this scope; see [`register_image`].
    #[must_use = "the returned image id must be stored or unregistered; dropping it leaks the entry until eviction"]
    pub fn register(
        &self,
        width: u32,
        height: u32,
        pixels: Vec<u8>,
    ) -> Result<u64, ImageStoreError> {
        register_image_in(self.id, width, height, pixels)
    }

    /// Remove every image owned by this scope. Returns how many entries were
    /// removed. Safe to call more than once (drop calls it too).
    pub fn clear(&self) -> usize {
        clear_scope(self.id)
    }

    /// Number of images currently owned by this scope (does not touch the LRU
    /// clock).
    pub fn len(&self) -> usize {
        lock_lru()
            .owners
            .values()
            .filter(|owner| **owner == self.id)
            .count()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

impl Default for ImageScope {
    fn default() -> Self {
        Self::new()
    }
}

impl Drop for ImageScope {
    fn drop(&mut self) {
        self.clear();
    }
}

fn clear_scope(scope_id: u64) -> usize {
    // Lock order matches registration/lookup: store -> LRU.
    let mut store = lock_store();
    let mut lru = lock_lru();
    let ids: Vec<u64> = lru
        .owners
        .iter()
        .filter(|(_, owner)| **owner == scope_id)
        .map(|(id, _)| *id)
        .collect();
    let mut removed = 0;
    for id in ids {
        if store.remove(&id).is_some() {
            removed += 1;
        }
        lru.last_used.remove(&id);
        lru.owners.remove(&id);
    }
    removed
}

/// Remove every registered image and reset LRU/ownership bookkeeping (B-013).
///
/// Use this when a document or application is torn down as a whole; a single
/// renderer/document with an [`ImageScope`] should clear that scope instead.
/// The ID counter is not reset, so stale [`ImageHandle`]s can never alias a
/// newly registered image.
///
/// [`ImageHandle`]: crate::resources::handle::ImageHandle
pub fn clear_image_store() -> usize {
    let mut store = lock_store();
    let removed = store.len();
    store.clear();
    let mut lru = lock_lru();
    lru.last_used.clear();
    lru.owners.clear();
    removed
}

/// Look up an image and mark it as recently used (LRU).
///
/// Prefer this over a raw [`lock_store`] lookup for every draw: without the
/// touch, eviction cannot distinguish an image displayed every frame from an
/// unused one registered long ago.
pub fn get_image(id: u64) -> Option<ImageData> {
    let store = lock_store();
    let data = store.get(&id).cloned();
    if data.is_some() {
        let mut lru = lock_lru();
        mark_used(&mut lru, id);
    }
    data
}

/// Run `f` against an image's pixels without copying its RGBA buffer
/// (R-035). `get_image` clones the whole buffer on every call, which
/// made per-glyph pattern sampling O(image bytes) per glyph; hot
/// readers use this scoped accessor instead. Marks the image used
/// like [`get_image`]. The closure must not call back into the store.
pub fn with_image_data<R>(id: u64, f: impl FnOnce(&ImageData) -> R) -> Option<R> {
    let store = lock_store();
    let data = store.get(&id)?;
    let result = f(data);
    let mut lru = lock_lru();
    mark_used(&mut lru, id);
    Some(result)
}

/// Mark an image as recently used without copying its pixels.
///
/// Do not call while holding [`lock_store`] (lock order is store -> LRU).
pub fn touch_image(id: u64) {
    let store = lock_store();
    if store.contains_key(&id) {
        let mut lru = lock_lru();
        mark_used(&mut lru, id);
    }
}

/// Nearest-texel pattern sample (F-103, audit #5 remainder): map a
/// destination-space point `(x, y)` (pixels, pattern origin at 0)
/// through `tile_scale` (destination units per source pixel) and
/// the repeat mode to a source texel color. `ClampToEdge` clamps to
/// the edge texels (natural-size tiles, edge-stretched outside);
/// `Repeat` wraps; `Mirror` triangle-waves. Returns straight-alpha
/// colors (the store holds premultiplied RGBA, un-premultiplied here)
/// and `None` when the image is missing/empty. Shared by all backends'
/// pattern-text tinting so sampling is identical everywhere.
pub fn sample_pattern_pixels(
    data: &ImageData,
    repeat: crate::scene::ImageRepeat,
    tile_scale: f32,
    x: f32,
    y: f32,
) -> Option<crate::color::Color> {
    let (w, h, pixels) = data;
    // Checked arithmetic: the naive `w * h * 4` wraps (release) or
    // panics (debug) for hostile dimensions, which could bypass the
    // length guard and index out of bounds. Mirrors `validate_image`.
    let needed = (*w as usize)
        .checked_mul(*h as usize)
        .and_then(|n| n.checked_mul(4))?;
    if *w == 0 || *h == 0 || pixels.len() < needed {
        return None;
    }
    let scale = if tile_scale.is_finite() && tile_scale > 0.0 {
        tile_scale
    } else {
        1.0
    };
    let map = |v: f32, dim: u32| -> u32 {
        let t = (v / scale).floor();
        let d = dim as f32;
        let m = match repeat {
            crate::scene::ImageRepeat::ClampToEdge => t.clamp(0.0, d - 1.0),
            crate::scene::ImageRepeat::Repeat => t.rem_euclid(d),
            crate::scene::ImageRepeat::Mirror => {
                // Triangle wave over texel indices: 0,1,...,d-1,d-1,...,1,0,...
                let period = 2.0 * d;
                let r = t.rem_euclid(period);
                if r >= d {
                    period - 1.0 - r
                } else {
                    r
                }
            }
        };
        (m as u32).min(dim - 1)
    };
    let tx = map(x, *w);
    let ty = map(y, *h);
    // Index in `usize`: `ty * w` can exceed `u32::MAX` for large but
    // valid images (e.g. 100000x50000), even though `w * h * 4` fits.
    let i = (ty as usize * *w as usize + tx as usize) * 4;
    let a = pixels[i + 3] as f32 / 255.0;
    if a <= 0.0 {
        return Some(crate::color::Color::rgba(0.0, 0.0, 0.0, 0.0));
    }
    let inv = 1.0 / a;
    Some(crate::color::Color::rgba(
        (pixels[i] as f32 / 255.0 * inv).min(1.0),
        (pixels[i + 1] as f32 / 255.0 * inv).min(1.0),
        (pixels[i + 2] as f32 / 255.0 * inv).min(1.0),
        a,
    ))
}

/// Map a shape-local point to pattern-space coordinates through the
/// inverse of a pattern affine `[a, b, c, d, e, f]` (F-104):
/// local = A*pattern + (e, f), so pattern = A^-^1(local - (e, f)).
/// Identity input (None / singular / non-finite) returns `(x, y)`.
pub fn pattern_point(transform: Option<[f32; 6]>, x: f32, y: f32) -> (f32, f32) {
    let Some([a, b, c, d, e, f]) = transform else {
        return (x, y);
    };
    if ![a, b, c, d, e, f].iter().all(|v| v.is_finite()) {
        return (x, y);
    }
    let det = a * d - b * c;
    if det.abs() <= 1e-12 {
        return (x, y);
    }
    let dx = x - e;
    let dy = y - f;
    ((d * dx - c * dy) / det, (a * dy - b * dx) / det)
}

/// Sample [`sample_pattern_pixels`] by handle (store lookup included).
pub fn sample_pattern(
    id: u64,
    repeat: crate::scene::ImageRepeat,
    tile_scale: f32,
    x: f32,
    y: f32,
) -> Option<crate::color::Color> {
    // R-035: sample through the scoped accessor -- no full RGBA clone
    // per glyph.
    with_image_data(id, |data| {
        sample_pattern_pixels(data, repeat, tile_scale, x, y)
    })
    .flatten()
}

/// Look up image dimensions and mark the image as recently used.
pub fn get_image_dims(id: u64) -> Option<(u32, u32)> {
    let store = lock_store();
    let dims = store.get(&id).map(|(w, h, _)| (*w, *h));
    if dims.is_some() {
        let mut lru = lock_lru();
        mark_used(&mut lru, id);
    }
    dims
}

/// Remove an image from the global store by ID.
pub fn unregister_image(id: u64) {
    let mut store = lock_store();
    store.remove(&id);
    let mut lru = lock_lru();
    lru.last_used.remove(&id);
    lru.owners.remove(&id);
}

#[cfg(test)]
mod tests {
    use super::*;

    // All tests below mutate one global store; running them in parallel lets
    // the 257-entry budget test's eviction invalidate a competing test's
    // registration mid-test. Serializing only these tests (the sole store
    // writers) preserves every assertion intact.
    fn serial_store_lock() -> std::sync::MutexGuard<'static, ()> {
        static LOCK: OnceLock<Mutex<()>> = OnceLock::new();
        LOCK.get_or_init(|| Mutex::new(()))
            .lock()
            .unwrap_or_else(|e| e.into_inner())
    }

    #[test]
    fn test_sample_pattern_pixels_modes() {
        use crate::scene::ImageRepeat;
        // 2x1: [red, blue]
        let data: ImageData = (2, 1, vec![255, 0, 0, 255, 0, 0, 255, 255]);
        let red = crate::color::Color::rgba(1.0, 0.0, 0.0, 1.0);
        let blue = crate::color::Color::rgba(0.0, 0.0, 1.0, 1.0);
        // scale 40: x in [0,40) -> texel 0, [40,80) -> texel 1
        assert_eq!(
            sample_pattern_pixels(&data, ImageRepeat::Repeat, 40.0, 5.0, 0.0),
            Some(red)
        );
        assert_eq!(
            sample_pattern_pixels(&data, ImageRepeat::Repeat, 40.0, 45.0, 0.0),
            Some(blue)
        );
        assert_eq!(
            sample_pattern_pixels(&data, ImageRepeat::Repeat, 40.0, 85.0, 0.0),
            Some(red)
        );
        assert_eq!(
            sample_pattern_pixels(&data, ImageRepeat::Repeat, 40.0, -5.0, 0.0),
            Some(blue)
        );
        // clamp: far right stays on the edge texel
        assert_eq!(
            sample_pattern_pixels(&data, ImageRepeat::ClampToEdge, 40.0, 500.0, 0.0),
            Some(blue)
        );
        assert_eq!(
            sample_pattern_pixels(&data, ImageRepeat::ClampToEdge, 40.0, -5.0, 0.0),
            Some(red)
        );
        // mirror texel sequence: 0,1,1,0 repeating
        assert_eq!(
            sample_pattern_pixels(&data, ImageRepeat::Mirror, 40.0, 85.0, 0.0),
            Some(blue)
        );
        assert_eq!(
            sample_pattern_pixels(&data, ImageRepeat::Mirror, 40.0, 125.0, 0.0),
            Some(red)
        );
        // degenerate scale falls back to 1.0 (texel per pixel)
        assert_eq!(
            sample_pattern_pixels(&data, ImageRepeat::Repeat, 0.0, 0.5, 0.0),
            Some(red)
        );
        // empty image
        let empty: ImageData = (0, 0, Vec::new());
        assert_eq!(
            sample_pattern_pixels(&empty, ImageRepeat::Repeat, 1.0, 0.0, 0.0),
            None
        );
    }

    #[test]
    fn test_sample_pattern_pixels_rejects_overflowing_dims() {
        use crate::scene::ImageRepeat;
        // 65536*16384*4 overflows u32 (debug panic) and wraps to 0 in
        // release, bypassing the length guard. Must return None instead.
        let huge: ImageData = (65536, 16384, Vec::new());
        assert_eq!(
            sample_pattern_pixels(&huge, ImageRepeat::Repeat, 1.0, 0.0, 0.0),
            None
        );
        // `checked_mul` must also reject the u32::MAX square.
        let max: ImageData = (u32::MAX, u32::MAX, Vec::new());
        assert_eq!(
            sample_pattern_pixels(&max, ImageRepeat::Repeat, 1.0, 0.0, 0.0),
            None
        );
    }

    #[test]
    fn test_shelf_packer() {
        let mut p = ShelfPacker::new(10, 10);
        assert_eq!(p.pack(4, 3), Some((0, 0)));
        assert_eq!(p.pack(4, 2), Some((4, 0)));
        assert_eq!(p.pack(4, 5), Some((0, 3)), "wraps to next row");
        assert_eq!(p.pack(11, 1), None, "too wide");
        assert_eq!(p.pack(2, 8), None, "no vertical room left");
        p.reset();
        assert_eq!(p.pack(10, 10), Some((0, 0)));
    }

    #[test]
    fn test_mip_helpers() {
        // F-072: chain length + box downscale of a checkerboard.
        assert_eq!(mip_level_count(1, 1), 1);
        assert_eq!(mip_level_count(4, 4), 3);
        assert_eq!(mip_level_count(5, 3), 3);
        assert_eq!(mip_level_count(16, 2), 5);
        let mut px = Vec::new();
        for y in 0..4 {
            for x in 0..4 {
                let v = if (x + y) % 2 == 0 { 255u8 } else { 0 };
                px.extend_from_slice(&[v, v, v, 255]);
            }
        }
        let small = downscale_rgba8_box(&px, 4, 4, 2, 2);
        assert_eq!(small.len(), 16);
        // Every 2x2 block averages to mid-gray 127/128.
        assert!(small
            .as_chunks::<4>()
            .0
            .iter()
            .all(|p| p[0] == 127 || p[0] == 128));
        assert!(downscale_rgba8_box(&px, 4, 4, 4, 4) == px);
        assert!(downscale_rgba8_box(&px, 4, 4, 0, 2).is_empty());
    }

    #[test]
    fn test_register_and_lookup() {
        let _serial = serial_store_lock();
        let rgba = vec![
            255, 0, 0, 255, 0, 255, 0, 255, 255, 255, 0, 255, 0, 0, 255, 255,
        ];
        let id = register_image(2, 2, rgba.clone()).expect("valid test image");
        let store = lock_store();
        let (w, h, pixels) = store.get(&id).unwrap();
        assert_eq!(*w, 2);
        assert_eq!(*h, 2);
        assert_eq!(*pixels, rgba);
        drop(store);
        unregister_image(id);
        assert!(lock_store().get(&id).is_none());
    }

    #[test]
    fn test_unregister_nonexistent() {
        // Should not panic
        unregister_image(u64::MAX);
    }

    #[test]
    fn test_register_rejects_mismatched_buffer() {
        let _serial = serial_store_lock();
        let before = lock_store().len();
        // S-pixval/B-013: wrong length is a visible error, never an entry.
        let err = register_image(2, 2, vec![0u8; 8]).unwrap_err(); // 2*2*4 == 16
        assert_eq!(
            err,
            ImageStoreError::LengthMismatch {
                expected: 16,
                actual: 8
            }
        );
        // Oversized w/h must not wrap into a passable expected length.
        assert_eq!(
            register_image(u32::MAX, u32::MAX, vec![0u8; 4096]).unwrap_err(),
            ImageStoreError::PixelCountOverflow
        );
        // Empty images are never stored.
        assert_eq!(
            register_image(0, 4, Vec::new()).unwrap_err(),
            ImageStoreError::EmptyDimensions
        );
        // More pixels than the whole budget is rejected instead of evicting
        // every other image and vanishing itself.
        let too_large = MAX_STORE_BYTES / 4 + 1;
        assert_eq!(
            register_image(too_large as u32, 1, vec![0u8; MAX_STORE_BYTES + 4]).unwrap_err(),
            ImageStoreError::ExceedsStoreBudget {
                bytes: MAX_STORE_BYTES + 4,
                max: MAX_STORE_BYTES
            }
        );
        assert_eq!(lock_store().len(), before, "rejections must not insert");
    }

    #[test]
    fn test_image_scope_isolates_and_clears_on_drop() {
        let _serial = serial_store_lock();
        let global = register_image(1, 1, vec![0; 4]).expect("valid test image");
        let scope_a = ImageScope::new();
        let scope_b = ImageScope::new();
        let a = scope_a
            .register(1, 1, vec![0; 4])
            .expect("valid test image");
        let b = scope_b
            .register(1, 1, vec![0; 4])
            .expect("valid test image");
        assert_eq!(scope_a.len(), 1);
        assert_eq!(scope_a.clear(), 1);
        assert!(get_image(a).is_none(), "scope clear removes its image");
        assert!(get_image(b).is_some(), "other scope untouched");
        assert!(get_image(global).is_some(), "global image untouched");
        drop(scope_b);
        assert!(get_image(b).is_none(), "scope drop clears its images");
        assert!(get_image(global).is_some());
        unregister_image(global);
    }

    #[test]
    fn test_register_multiple_images() {
        let _serial = serial_store_lock();
        let id1 = register_image(4, 4, vec![0; 64]).expect("valid test image");
        let id2 = register_image(8, 8, vec![255; 256]).expect("valid test image");
        assert_ne!(id1, id2, "each registration should get a unique ID");
        let store = lock_store();
        let (w1, h1, _) = store.get(&id1).unwrap();
        let (w2, h2, _) = store.get(&id2).unwrap();
        assert_eq!(*w1, 4);
        assert_eq!(*h1, 4);
        assert_eq!(*w2, 8);
        assert_eq!(*h2, 8);
        drop(store);
        unregister_image(id1);
        unregister_image(id2);
    }

    #[test]
    fn test_register_returns_monotonic_ids() {
        let _serial = serial_store_lock();
        let id1 = register_image(1, 1, vec![0; 4]).expect("valid test image");
        let id2 = register_image(1, 1, vec![0; 4]).expect("valid test image");
        assert!(id2 > id1, "IDs should be monotonically increasing");
        unregister_image(id1);
        unregister_image(id2);
    }

    #[test]
    fn test_store_budget_evicts_oldest() {
        let _serial = serial_store_lock();
        // A3: the store shares one global instance across tests in this
        // binary, so assert on OUR ids only (eviction is oldest-first and
        // our 257 ids are the newest only if no interleaving -- the loop is
        // sub-millisecond and sibling tests hold <=2 transient entries).
        let mut ids = Vec::with_capacity(257);
        for _ in 0..257 {
            ids.push(register_image(1, 1, vec![0; 4]).expect("valid test image"));
        }
        let store = lock_store();
        let missing = ids.iter().filter(|id| store.get(id).is_none()).count();
        assert!(missing >= 1, "budget must evict at least the oldest entry");
        assert!(
            store.len() <= MAX_STORE_ENTRIES + 4,
            "store bounded ({} entries)",
            store.len()
        );
        drop(store);
        for id in ids {
            unregister_image(id);
        }
    }

    #[test]
    fn test_lru_eviction_keeps_recently_used_entry() {
        let _serial = serial_store_lock();
        let mut ids = Vec::with_capacity(MAX_STORE_ENTRIES + 1);
        for _ in 0..MAX_STORE_ENTRIES {
            ids.push(register_image(1, 1, vec![0; 4]).expect("valid test image"));
        }
        // Simulate a displayed image: a lookup marks it most recently used
        // even though it has the smallest (oldest) ID.
        assert!(get_image(ids[0]).is_some());
        let new_id = register_image(1, 1, vec![0; 4]).expect("valid test image");
        {
            let store = lock_store();
            assert!(
                store.contains_key(&ids[0]),
                "recently used image must survive eviction"
            );
            assert!(
                !store.contains_key(&ids[1]),
                "least recently used image must be evicted"
            );
            assert!(store.contains_key(&new_id), "new entry must be present");
        }
        for id in ids {
            unregister_image(id);
        }
        unregister_image(new_id);
    }

    #[test]
    fn test_lru_byte_budget_evicts_least_recently_used() {
        let mut store = HashMap::new();
        let mut lru = LruState::default();
        for id in 1..=4u64 {
            store.insert(id, (1, 1, vec![0u8; 100]));
            mark_used(&mut lru, id);
        }
        // 1 and 2 are displayed again; 3 and 4 are now the LRU pair.
        mark_used(&mut lru, 1);
        mark_used(&mut lru, 2);
        evict_to_limits(&mut store, &mut lru, 10, 250);
        assert_eq!(store.len(), 2, "250-byte budget holds two 100-byte entries");
        assert!(store.contains_key(&1), "re-touched entry 1 must survive");
        assert!(store.contains_key(&2), "re-touched entry 2 must survive");
        assert!(
            !store.contains_key(&3),
            "least recently used entry 3 evicted"
        );
        assert!(
            !store.contains_key(&4),
            "next least recently used entry 4 evicted"
        );
    }

    #[test]
    fn test_lock_recovers_from_poison() {
        let _serial = serial_store_lock();
        // Poison the mutex with a RAW lock (lock_store() recovers by design
        // and would never poison), then verify lock_store() still works.
        // NOTE: this permanently poisons the global store for this test
        // process -- all other users go through lock_store(), which recovers.
        let _ = std::thread::spawn(|| {
            let _guard = image_store().lock().unwrap();
            panic!("intentional poison for test");
        })
        .join();
        let id = register_image(1, 1, vec![0; 4]).expect("valid test image");
        assert!(lock_store().get(&id).is_some(), "recovered lock must work");
        unregister_image(id);
    }
}
