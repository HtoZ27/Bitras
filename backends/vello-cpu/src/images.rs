//! Image source resolution helpers for
//! `VelloCpuBackend` (split from `lib.rs`, WP-19 pure move).

use super::*;

/// Build an `Arc<Pixmap>` from RGBA8 bytes (straight or premultiplied).
pub(super) fn pixmap_from_rgba(
    w: u32,
    h: u32,
    pixels: Vec<u8>,
    premultiplied: bool,
) -> Option<Arc<Pixmap>> {
    if w == 0 || h == 0 || w > MAX_DIM || h > MAX_DIM {
        return None;
    }
    let data = PImageData {
        data: Blob::new(Arc::new(pixels)),
        format: ImageFormat::Rgba8,
        alpha_type: if premultiplied {
            ImageAlphaType::AlphaPremultiplied
        } else {
            ImageAlphaType::Alpha
        },
        width: w,
        height: h,
    };
    match ImageSource::from_peniko_image_data(&data) {
        ImageSource::Pixmap(pm) => Some(pm),
        _ => None,
    }
}

/// F-069/F-278: crop RGBA8 bytes to a UV subrect (mirror semantics
/// match the software backend's `crop_uv_rect`).
pub(super) fn crop_uv_rect(
    pixels: Vec<u8>,
    w: u32,
    h: u32,
    uv: [f32; 4],
) -> Option<(u32, u32, Vec<u8>)> {
    let [u0, v0, u1, v1] = uv;
    if ![u0, v0, u1, v1].iter().all(|v| v.is_finite()) || w == 0 || h == 0 {
        return None;
    }
    if (u0 - 0.0).abs() < 1e-6
        && (v0 - 0.0).abs() < 1e-6
        && (u1 - 1.0).abs() < 1e-6
        && (v1 - 1.0).abs() < 1e-6
    {
        return Some((w, h, pixels));
    }
    let flip_x = u1 < u0;
    let flip_y = v1 < v0;
    let px = |u: f32| -> i64 { (u * w as f32).round() as i64 };
    let py = |v: f32| -> i64 { (v * h as f32).round() as i64 };
    let x0 = px(u0.min(u1)).clamp(0, w as i64) as usize;
    let x1 = px(u0.max(u1)).clamp(0, w as i64) as usize;
    let y0 = py(v0.min(v1)).clamp(0, h as i64) as usize;
    let y1 = py(v0.max(v1)).clamp(0, h as i64) as usize;
    if x1 <= x0 || y1 <= y0 {
        return None;
    }
    let cw = x1 - x0;
    let ch = y1 - y0;
    let mut out = vec![0u8; cw * ch * 4];
    for row in 0..ch {
        let sy = if flip_y { y1 - 1 - row } else { y0 + row };
        let src_row = &pixels[(sy * w as usize + x0) * 4..(sy * w as usize + x1) * 4];
        if flip_x {
            for (i, px4) in src_row.as_chunks::<4>().0.iter().enumerate() {
                let d = (cw - 1 - i) * 4;
                out[(row * cw) * 4 + d..(row * cw) * 4 + d + 4].copy_from_slice(px4);
            }
        } else {
            out[row * cw * 4..(row + 1) * cw * 4].copy_from_slice(src_row);
        }
    }
    Some((cw as u32, ch as u32, out))
}

pub(super) fn uv_is_full(uv: [f32; 4]) -> bool {
    (uv[0] - 0.0).abs() < 1e-6
        && (uv[1] - 0.0).abs() < 1e-6
        && (uv[2] - 1.0).abs() < 1e-6
        && (uv[3] - 1.0).abs() < 1e-6
}

/// Resolve the paint source for a `DrawImage`: returns the pixmap
/// and its (post-crop, post-mip-prefilter) dimensions. `None`
/// means the software backend would drop the draw (store miss or
/// bad crop) -- the caller skips it, keeping the frame native.
pub(super) fn resolve_image_source(
    image_cache: &mut HashMap<u64, Arc<Pixmap>>,
    id: u64,
    uv_rect: [f32; 4],
    filter: ImageFilter,
    rect: Rect,
) -> Option<(Arc<Pixmap>, u32, u32)> {
    let (full_w, full_h) = bitras_core::image_store::get_image_dims(id)?;
    let full_uv = uv_is_full(uv_rect);

    // Full-image pixmap (cached; ids are monotonic + entries immutable).
    let full: Arc<Pixmap> = if let Some(pm) = image_cache.get(&id) {
        pm.clone()
    } else {
        let (img_w, img_h, pixels) = bitras_core::image_store::get_image(id)?;
        let pm = pixmap_from_rgba(img_w, img_h, pixels, false)?;
        if full_uv {
            // Bounded like the software backend's pixmap cache (16
            // entries / 64 MiB); the global image store stays the
            // source of truth, so eviction only costs a re-decode.
            let new_bytes = pixmap_bytes(&pm);
            // #36: never insert an entry that alone exceeds the byte
            // budget (the eviction loop below cannot make room for it);
            // it still renders this frame as a temporary Arc.
            const IMAGE_CACHE_BUDGET: usize = 64 * 1024 * 1024;
            if new_bytes <= IMAGE_CACHE_BUDGET {
                while image_cache.len() >= 16
                    || cache_total_bytes(image_cache).saturating_add(new_bytes) > IMAGE_CACHE_BUDGET
                {
                    let Some(k) = image_cache.keys().next().copied() else {
                        break;
                    };
                    image_cache.remove(&k);
                }
                image_cache.insert(id, pm.clone());
            }
        }
        pm
    };
    debug_assert_eq!(
        (full.width() as u32, full.height() as u32),
        (full_w, full_h)
    );

    // Working source: full or UV-cropped (per-frame derived pixmap).
    let (mut src, mut src_w, mut src_h) = if full_uv {
        (full.clone(), full_w, full_h)
    } else {
        let bytes = full.data_as_u8_slice().to_vec();
        let (cw, ch, cropped) = crop_uv_rect(bytes, full_w, full_h, uv_rect)?;
        (pixmap_from_rgba(cw, ch, cropped, true)?, cw, ch)
    };

    // F-072 mirror: box-prefilter minification for MipMap draws.
    if matches!(filter, ImageFilter::MipMap) {
        // Clamp to the source size so a huge destination rect never
        // allocates an enlarged intermediate pixmap.
        let dw = (rect.width.round() as u32).max(1).min(src_w);
        let dh = (rect.height.round() as u32).max(1).min(src_h);
        if src_w > dw || src_h > dh {
            let small = bitras_core::image_store::downscale_rgba8_box(
                src.data_as_u8_slice(),
                src_w,
                src_h,
                dw,
                dh,
            );
            src = pixmap_from_rgba(dw, dh, small, true)?;
            src_w = dw;
            src_h = dh;
        }
    }
    Some((src, src_w, src_h))
}
