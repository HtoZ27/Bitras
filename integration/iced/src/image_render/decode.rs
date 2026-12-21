//! APNG/PNG/JPEG/GIF decoders (split from
//! `image_render.rs`, WP-19 pure move).

use super::*;

/// Decode every APNG frame composited onto the canvas (F-088),
/// honoring blend/dispose ops. `None` for still PNGs (caller
/// falls back to the single-frame path). Capped at 64 frames.
pub(super) fn decode_apng_frames(data: &[u8]) -> DecodedImage {
    decode_apng_frames_with_budget(data, MAX_ANIMATED_BYTES)
}

/// Budgeted APNG decode (B-004), mirroring the GIF ceiling.
pub(super) fn decode_apng_frames_with_budget(data: &[u8], budget: usize) -> DecodedImage {
    use png::{BlendOp, DisposeOp};

    let mut decoder = png::Decoder::new(std::io::Cursor::new(data));
    decoder.set_transformations(png::Transformations::EXPAND | png::Transformations::STRIP_16);
    let mut reader = decoder.read_info().ok()?;
    reader.info().animation_control?;
    let (w, h) = {
        let info = reader.info();
        (info.width, info.height)
    };
    let count = checked_dims(w, h)?;
    let frame_bytes = count.checked_mul(4)?;
    // A canvas/frame that by itself exceeds the whole animation budget
    // can never yield a stored frame; reject before allocating the
    // canvas or decoder scratch buffers.
    if frame_bytes > budget {
        warn_animation_budget(budget);
        return None;
    }
    let mut canvas = vec![0u8; frame_bytes];
    let mut frames: Vec<DecodedFrame> = Vec::new();
    let mut prev_dispose = DisposeOp::None;
    let mut prev_rect = (0u32, 0u32, 0u32, 0u32);
    let mut prev_snapshot: Option<Vec<u8>> = None;
    // png-crate APNG iteration: the first frame's control was already
    // read by `read_info` (calling `next_frame_info` first would skip
    // it); later frames advance via `next_frame_info`. When `read_info`
    // yields no frame control, the IDAT default image sits outside the
    // animation: consume it once and then advance to the first fcTL via
    // `next_frame_info` (the state flag prevents re-consuming it).
    let mut first_ctl = reader.info().frame_control;
    let mut default_image_pending = first_ctl.is_none();
    loop {
        // Enforce the byte budget before building a snapshot or decoding
        // the next subframe, so rejected frames never allocate a copy.
        if !animation_frame_fits(frame_bytes, frames.len(), budget) {
            warn_animation_budget(budget);
            break;
        }
        let ctl = if default_image_pending {
            default_image_pending = false;
            let mut scratch = vec![0u8; reader.output_buffer_size()?];
            reader.next_frame(&mut scratch).ok()?;
            match reader.next_frame_info() {
                Ok(c) => *c,
                Err(_) => break,
            }
        } else if let Some(c) = first_ctl.take() {
            c
        } else if frames.is_empty() {
            break;
        } else {
            match reader.next_frame_info() {
                Ok(c) => *c,
                Err(_) => break,
            }
        };
        match prev_dispose {
            DisposeOp::Background => {
                // B0#4: usize index math (u32 sums could wrap).
                let (px0, py0, pw, ph) = prev_rect;
                let (wu, hu) = (w as usize, h as usize);
                for yy in py0 as usize..(py0 as usize + ph as usize).min(hu) {
                    for xx in px0 as usize..(px0 as usize + pw as usize).min(wu) {
                        let o = (yy * wu + xx) * 4;
                        canvas[o..o + 4].copy_from_slice(&[0, 0, 0, 0]);
                    }
                }
            }
            DisposeOp::Previous => {
                if let Some(snap) = prev_snapshot.take() {
                    canvas = snap;
                }
            }
            DisposeOp::None => {}
        }
        let snapshot = if ctl.dispose_op == DisposeOp::Previous {
            Some(canvas.clone())
        } else {
            None
        };
        let mut buf = vec![0u8; reader.output_buffer_size()?];
        let out = reader.next_frame(&mut buf).ok()?;
        let sub = png_output_to_rgba(&buf, &out)?;
        let (sw, sh) = (out.width, out.height);
        // Blend the subframe into the canvas rect (clipped).
        // B0#4: usize offsets/products (hostile fcTL offsets close
        // to u32::MAX wrapped in u32 arithmetic).
        let (wu, hu) = (w as usize, h as usize);
        for yy in 0..sh.min(ctl.height) {
            for xx in 0..sw.min(ctl.width) {
                let dx = ctl.x_offset as usize + xx as usize;
                let dy = ctl.y_offset as usize + yy as usize;
                if dx >= wu || dy >= hu {
                    continue;
                }
                let si = (yy as usize * out.width as usize + xx as usize) * 4;
                let di = (dy * wu + dx) * 4;
                match ctl.blend_op {
                    BlendOp::Source => {
                        canvas[di..di + 4].copy_from_slice(&sub[si..si + 4]);
                    }
                    BlendOp::Over => {
                        let sa = sub[si + 3] as f32 / 255.0;
                        let da = canvas[di + 3] as f32 / 255.0;
                        let oa = sa + da * (1.0 - sa);
                        if oa <= 0.0 {
                            canvas[di..di + 4].copy_from_slice(&[0, 0, 0, 0]);
                        } else {
                            for c in 0..3 {
                                let sc = sub[si + c] as f32 / 255.0;
                                let dc = canvas[di + c] as f32 / 255.0;
                                let oc = (sc * sa + dc * da * (1.0 - sa)) / oa;
                                canvas[di + c] = (oc.clamp(0.0, 1.0) * 255.0).round() as u8;
                            }
                            canvas[di + 3] = (oa.clamp(0.0, 1.0) * 255.0).round() as u8;
                        }
                    }
                }
            }
        }
        let raw_ms = if ctl.delay_den == 0 {
            ctl.delay_num as u32 * 10
        } else {
            (ctl.delay_num as u32 * 1000) / ctl.delay_den as u32
        };
        frames.push(DecodedFrame {
            width: w,
            height: h,
            pixels: premultiply_rgba(&canvas),
            delay_ms: if raw_ms == 0 { 100 } else { raw_ms },
        });
        prev_dispose = ctl.dispose_op;
        prev_rect = (ctl.x_offset, ctl.y_offset, ctl.width, ctl.height);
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

pub(super) fn decode_png(data: &[u8]) -> Option<(u32, u32, Vec<u8>)> {
    let mut decoder = png::Decoder::new(std::io::Cursor::new(data));
    decoder.set_transformations(png::Transformations::EXPAND | png::Transformations::STRIP_16);
    let mut reader = decoder.read_info().ok()?;
    let (width, height) = {
        let info = reader.info();
        (info.width, info.height)
    };
    checked_dims(width, height)?;
    let mut buf = vec![0u8; reader.output_buffer_size()?];
    let out = reader.next_frame(&mut buf).ok()?;
    let (w, h) = (out.width, out.height);
    checked_dims(w, h)?;

    // tiny-skia (the software decoder this replaced) stores premultiplied
    // RGBA; the store documents that contract, so GPU-only builds must match.
    let straight = png_output_to_rgba(&buf, &out)?;
    let (w, h, rgba) = orient_rgba(w, h, premultiply_rgba(&straight), exif_orientation(data));
    Some((w, h, rgba))
}

pub(super) fn decode_jpeg(data: &[u8]) -> Option<(u32, u32, Vec<u8>)> {
    use jpeg_decoder::PixelFormat;

    let mut decoder = jpeg_decoder::Decoder::new(std::io::Cursor::new(data));
    // Parse metadata only first: checked_dims rejects a compressed
    // dimension bomb before decode() allocates pixel/coefficient buffers.
    decoder.read_info().ok()?;
    let info = decoder.info()?;
    let (w, h) = (info.width as u32, info.height as u32);
    let count = checked_dims(w, h)?;
    // Bound jpeg-decoder's internal buffers to the validated dimensions
    // (worst case four components per pixel for CMYK).
    decoder.set_max_decoding_buffer_size(count.checked_mul(4)?);
    let bytes = decoder.decode().ok()?;
    let mut rgba = Vec::with_capacity(count * 4);
    match info.pixel_format {
        PixelFormat::RGB24 => {
            if bytes.len() < count * 3 {
                return None;
            }
            for px in bytes[..count * 3].as_chunks::<3>().0.iter() {
                rgba.extend_from_slice(&[px[0], px[1], px[2], 255]);
            }
        }
        PixelFormat::L8 => {
            if bytes.len() < count {
                return None;
            }
            for &g in &bytes[..count] {
                rgba.extend_from_slice(&[g, g, g, 255]);
            }
        }
        PixelFormat::L16 => {
            if bytes.len() < count * 2 {
                return None;
            }
            for px in bytes[..count * 2].as_chunks::<2>().0.iter() {
                let g = u16::from_be_bytes([px[0], px[1]]) as u8;
                rgba.extend_from_slice(&[g, g, g, 255]);
            }
        }
        PixelFormat::CMYK32 => {
            if bytes.len() < count * 4 {
                return None;
            }
            for px in bytes[..count * 4].as_chunks::<4>().0.iter() {
                let k = 255 - px[3] as u16;
                let c = 255 - px[0] as u16;
                let m = 255 - px[1] as u16;
                let y = 255 - px[2] as u16;
                rgba.extend_from_slice(&[
                    (c * k / 255) as u8,
                    (m * k / 255) as u8,
                    (y * k / 255) as u8,
                    255,
                ]);
            }
        }
    }
    let (w, h, rgba) = orient_rgba(w, h, rgba, exif_orientation(data));
    Some((w, h, rgba))
}

pub(super) fn decode_gif(data: &[u8]) -> Option<(u32, u32, Vec<u8>)> {
    let mut options = gif::DecodeOptions::new();
    options.set_color_output(gif::ColorOutput::RGBA);
    let mut decoder = options.read_info(std::io::Cursor::new(data)).ok()?;
    let (w, h) = (decoder.width() as u32, decoder.height() as u32);
    let count = checked_dims(w, h)?;
    // First frame only (sync/icon path); the async path decodes every
    // frame via decode_gif_frames (F-083). Uncovered canvas stays transparent.
    let frame = decoder.read_next_frame().ok()??;
    let fw = frame.width as usize;
    let fh = frame.height as usize;
    let left = frame.left as usize;
    let top = frame.top as usize;
    if frame.buffer.len() < fw.checked_mul(fh)?.checked_mul(4)? {
        return None;
    }
    let mut canvas = vec![0u8; count * 4];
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
            let src = (y * fw + x) * 4;
            let dst = (dy * w as usize + dx) * 4;
            canvas[dst..dst + 4].copy_from_slice(&frame.buffer[src..src + 4]);
        }
    }
    Some((w, h, premultiply_rgba(&canvas)))
}

pub(super) fn decode_bmp(data: &[u8]) -> Option<(u32, u32, Vec<u8>)> {
    if data.len() < 54 {
        return None;
    }
    let u32_at = |off: usize| -> Option<u32> {
        Some(u32::from_le_bytes(data.get(off..off + 4)?.try_into().ok()?))
    };
    let u16_at = |off: usize| -> Option<u16> {
        Some(u16::from_le_bytes(data.get(off..off + 2)?.try_into().ok()?))
    };
    let pixel_offset = u32_at(10)? as usize;
    let dib_size = u32_at(14)? as usize;
    if dib_size < 40 {
        return None;
    }
    let width = u32_at(18)? as i32;
    let height = u32_at(22)? as i32;
    if width <= 0 || height == 0 {
        return None;
    }
    let w = width as usize;
    let h = height.unsigned_abs() as usize;
    let count = checked_dims(w as u32, h as u32)?;
    let bpp = u16_at(28)?;
    let compression = u32_at(30)?;
    // BI_RGB (0) and BI_BITFIELDS (3, treated as BGRA for 32-bit icons).
    if compression != 0 && !(compression == 3 && bpp == 32) {
        return None;
    }
    if !matches!(bpp, 8 | 24 | 32) {
        return None;
    }
    let stride = (w * bpp as usize).div_ceil(32) * 4;
    let pixel_bytes = stride.checked_mul(h)?;
    if pixel_offset.checked_add(pixel_bytes)? > data.len() {
        return None;
    }
    let colors = if bpp == 8 {
        let used = u32_at(46)? as usize;
        if used == 0 {
            256
        } else {
            used.min(256)
        }
    } else {
        0
    };
    let palette_start = 14 + dib_size;
    if bpp == 8 && palette_start + colors * 4 > data.len() {
        return None;
    }
    let top_down = height < 0;
    let mut rgba = Vec::with_capacity(count * 4);
    let mut any_alpha = false;
    for row in 0..h {
        let src_row = if top_down { row } else { h - 1 - row };
        let row_start = pixel_offset + src_row * stride;
        let row_bytes = &data[row_start..row_start + stride];
        for x in 0..w {
            match bpp {
                8 => {
                    let idx = row_bytes[x] as usize;
                    if idx >= colors {
                        return None;
                    }
                    let p = palette_start + idx * 4;
                    rgba.extend_from_slice(&[data[p + 2], data[p + 1], data[p], 255]);
                }
                24 => {
                    let p = x * 3;
                    rgba.extend_from_slice(&[
                        row_bytes[p + 2],
                        row_bytes[p + 1],
                        row_bytes[p],
                        255,
                    ]);
                }
                _ => {
                    let p = x * 4;
                    let a = row_bytes[p + 3];
                    any_alpha |= a != 0;
                    rgba.extend_from_slice(&[row_bytes[p + 2], row_bytes[p + 1], row_bytes[p], a]);
                }
            }
        }
    }
    // 32-bit BI_RGB frequently writes alpha=0 for opaque icons; treat an
    // all-zero channel as opaque rather than fully transparent.
    if bpp == 32 && !any_alpha {
        for px in rgba.as_chunks_mut::<4>().0.iter_mut() {
            px[3] = 255;
        }
    }
    Some((w as u32, h as u32, premultiply_rgba(&rgba)))
}
