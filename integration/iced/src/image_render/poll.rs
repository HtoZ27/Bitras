//! Background image decode spawning/polling (split from
//! `image_render.rs`, WP-19 pure move).

use super::*;

/// In-flight background decodes by handle id (F-082).
pub(crate) type PendingDecodes = HashMap<image::Id, std::sync::mpsc::Receiver<DecodedImage>>;

/// Spawn a background decode of in-memory image bytes (F-082).
pub(crate) fn spawn_image_decode(
    id: image::Id,
    data: Vec<u8>,
) -> std::sync::mpsc::Receiver<DecodedImage> {
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let decoded = decode_image_frames(&data);
        if decoded.is_none() {
            // B-006: the worker owns the bytes, so it reports the reason
            // even though the renderer only sees `None` on the channel.
            warn_image_failure(id, "bytes", &decode_failure_reason(&data));
        }
        let _ = tx.send(decoded);
    });
    rx
}

/// Spawn a background read+decode of an icon file (F-082).
pub(crate) fn spawn_icon_decode(
    id: image::Id,
    path: std::path::PathBuf,
) -> std::sync::mpsc::Receiver<DecodedImage> {
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let source = path.display().to_string();
        let decoded = match read_icon_file(&path) {
            Some(data) => {
                let decoded = decode_image_frames(&data);
                if decoded.is_none() {
                    warn_image_failure(id, &source, &decode_failure_reason(&data));
                }
                decoded
            }
            None => {
                warn_image_failure(id, &source, ICON_READ_FAILURE);
                None
            }
        };
        let _ = tx.send(decoded);
    });
    rx
}

/// Register every decoded frame in `scope`; on error, roll back the frames
/// already registered so a partial animation cannot leak (B-013).
fn register_decoded_frames(
    scope: &bitras_core::image_store::ImageScope,
    frames: &[DecodedFrame],
) -> Option<(Vec<u64>, Vec<u32>)> {
    let mut frame_ids = Vec::with_capacity(frames.len());
    let mut delays_ms = Vec::with_capacity(frames.len());
    for frame in frames {
        match scope.register(frame.width, frame.height, frame.pixels.clone()) {
            Ok(id) => {
                frame_ids.push(id);
                delays_ms.push(frame.delay_ms);
            }
            Err(err) => {
                for id in frame_ids.drain(..) {
                    bitras_core::image_store::unregister_image(id);
                }
                static WARNED: std::sync::Once = std::sync::Once::new();
                WARNED.call_once(|| {
                    bitras_core::bitras_warn!(
                        "[bitras] animation frame rejected ({err}); animation dropped"
                    )
                });
                return None;
            }
        }
    }
    Some((frame_ids, delays_ms))
}

/// Drain finished background decodes (F-082): register real pixels
/// and swap them into `image_ids`, unregistering placeholders.
/// Failed decodes keep their placeholder (draws nothing, matching
/// the synchronous drop behavior) and stop pending, so they are
/// not retried every frame.
pub(crate) fn poll_pending_image_decodes(
    scope: &bitras_core::image_store::ImageScope,
    pending: &mut PendingDecodes,
    image_ids: &mut HashMap<image::Id, u64>,
    animated: &mut HashMap<image::Id, AnimatedImage>,
) {
    let mut done: Vec<(image::Id, DecodedImage)> = Vec::new();
    for (id, rx) in pending.iter() {
        match rx.try_recv() {
            Ok(v) => done.push((*id, v)),
            Err(std::sync::mpsc::TryRecvError::Empty) => {}
            Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                // The worker reports decode failures itself (B-006); a
                // disconnect means it exited without sending anything.
                warn_image_failure(*id, "async", "decode worker exited without a result");
                done.push((*id, None));
            }
        }
    }
    for (id, result) in done {
        pending.remove(&id);
        match result {
            Some(frames) if !frames.is_empty() => {
                // F-083: register every frame; frame 0 becomes the
                // handle's stable store id, multi-frame results
                // also enter the animation map (clock starts now).
                let Some((frame_ids, delays_ms)) = register_decoded_frames(scope, &frames) else {
                    continue;
                };
                let first = frame_ids[0];
                let old_mapping = image_ids.insert(id, first);
                if let Some(old) = old_mapping {
                    if old != first {
                        bitras_core::image_store::unregister_image(old);
                    }
                }
                // Replacing an animation must release frames the new set
                // does not reuse (B-013 isolation).
                if let Some(old_anim) = animated.remove(&id) {
                    for old_id in old_anim.frame_ids {
                        if old_id != first
                            && Some(old_id) != old_mapping
                            && !frame_ids.contains(&old_id)
                        {
                            bitras_core::image_store::unregister_image(old_id);
                        }
                    }
                }
                if frames.len() > 1 {
                    animated.insert(
                        id,
                        AnimatedImage {
                            frame_ids,
                            delays_ms,
                            started: std::time::Instant::now(),
                        },
                    );
                }
            }
            Some(_) | None => {
                // Failure already reported with its reason by the decode
                // worker (B-006); the placeholder simply stays until the
                // entry is evicted or the handle is redrawn.
            }
        }
    }
}
