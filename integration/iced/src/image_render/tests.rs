/// Minimal valid 2x2 all-red PNG (73 bytes), embedded so tests need
/// no PNG-encoder dependency. Shared by the software and no-software
/// contract test modules.
#[cfg(test)]
const RED_2X2_PNG: &[u8] = &[
    137, 80, 78, 71, 13, 10, 26, 10, 0, 0, 0, 13, 73, 72, 68, 82, 0, 0, 0, 2, 0, 0, 0, 2, 8, 2, 0,
    0, 0, 253, 212, 154, 115, 0, 0, 0, 16, 73, 68, 65, 84, 120, 156, 99, 248, 207, 192, 0, 68, 12,
    16, 10, 0, 31, 238, 3, 253, 139, 95, 20, 212, 0, 0, 0, 0, 73, 69, 78, 68, 174, 66, 96, 130,
];

#[cfg(test)]
#[cfg(feature = "software")]
mod software_tests {
    use super::super::*;
    use super::RED_2X2_PNG;
    use iced_core::image::Renderer as _;

    use bitras_core::backend::RenderBackend;
    use bitras_software::SoftwareBackend;

    /// Serializes the image tests: they share one global image store, so
    /// exact-delta assertions require mutual exclusion (not just cleanup).
    /// Recovered (never unwrapped): a panicking test must not brick its
    /// siblings via poisoning -- same lesson as `lock_store()`.
    static IMAGE_TEST_SERIAL: std::sync::Mutex<()> = std::sync::Mutex::new(());
    fn serial() -> std::sync::MutexGuard<'static, ()> {
        IMAGE_TEST_SERIAL.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// F-008: iced's rotation/filter_method reach the scene ImageNode
    /// instead of being dropped at the integration boundary.
    #[test]
    fn test_draw_image_forwards_rotation_and_filter() {
        let _serial = serial();
        let mut r = BitrasRenderer::new();
        let handle = image::Handle::from_rgba(1, 1, vec![255, 0, 0, 255]);
        let mut img = image::Image::new(handle);
        img.rotation = iced_core::Radians(std::f32::consts::FRAC_PI_2);
        img.filter_method = image::FilterMethod::Nearest;
        let bounds = iced_core::Rectangle {
            x: 0.0,
            y: 0.0,
            width: 8.0,
            height: 8.0,
        };
        r.draw_image(img, bounds, bounds);
        let node = r.scene.nodes.last().expect("image node");
        match &node.kind {
            bitras_core::scene::NodeKind::Image(img) => {
                assert!((img.rotation - std::f32::consts::FRAC_PI_2).abs() < 1e-6);
                assert_eq!(img.filter, bitras_core::scene::ImageFilter::Nearest);
            }
            _ => panic!("expected image node"),
        }
    }

    /// R-003: RGBA image must survive draw_image -> batcher -> backend
    /// with exact pixels.
    #[test]
    fn test_r003_draw_image_rgba_end_to_end() {
        let _serial = serial();
        let mut r = BitrasRenderer::new();
        #[rustfmt::skip]
        let pixels = vec![
            255, 0, 0, 255,    0, 255, 0, 255,
            0, 0, 255, 255,    255, 255, 255, 255,
        ];
        let handle = image::Handle::from_rgba(2, 2, pixels);
        let img = image::Image::new(handle);
        r.draw_image(
            img,
            iced_core::Rectangle {
                x: 0.0,
                y: 0.0,
                width: 2.0,
                height: 2.0,
            },
            iced_core::Rectangle {
                x: 0.0,
                y: 0.0,
                width: 8.0,
                height: 8.0,
            },
        );

        let cmds = bitras_core::render_graph::build(r.scene());
        assert!(
            cmds.iter()
                .any(|c| matches!(c, bitras_core::command::RenderCommand::DrawImage { .. })),
            "expected a DrawImage command"
        );

        let mut backend = SoftwareBackend::new(8, 8).expect("backend");
        backend.begin_frame();
        backend.execute(&cmds);
        let (w, h, px) = backend.pixels();
        assert_eq!((w, h), (8, 8));
        let at = |x: u32, y: u32| -> [u8; 4] {
            let i = ((y * w + x) * 4) as usize;
            [px[i], px[i + 1], px[i + 2], px[i + 3]]
        };
        assert_eq!(at(0, 0), [255, 0, 0, 255]);
        assert_eq!(at(1, 1), [255, 255, 255, 255]);
        assert_eq!(at(7, 7), [0, 0, 0, 0]);
        // Leave no trace in the global store (other tests share it).
        for id in r.image_ids.values() {
            bitras_core::image_store::unregister_image(*id);
        }
        r.image_ids.clear();
    }

    /// The core renderer's `allocate_image` must validate through the same
    /// decode path as `load_image` instead of returning `Unsupported`.
    #[test]
    fn test_allocate_image_reports_decoded_size() {
        use iced_core::renderer::Renderer as _;

        let r = BitrasRenderer::new();
        let handle = image::Handle::from_rgba(2, 3, vec![0u8; 2 * 3 * 4]);
        let (tx, rx) = std::sync::mpsc::channel();
        r.allocate_image(&handle, move |result| {
            let _ = tx.send(result.map(|a| a.size()));
        });
        let size = rx.recv().expect("callback must run").expect("allocation");
        assert_eq!((size.width, size.height), (2, 3));
    }

    #[test]
    fn test_allocate_image_rejects_undecodable_bytes() {
        use iced_core::renderer::Renderer as _;

        let r = BitrasRenderer::new();
        let handle = image::Handle::from_bytes(vec![0, 1, 2, 3]);
        let (tx, rx) = std::sync::mpsc::channel();
        r.allocate_image(&handle, move |result| {
            let _ = tx.send(result.is_err());
        });
        assert!(rx.recv().expect("callback must run"));
    }

    /// Minimal valid 2x2 all-red PNG (73 bytes), embedded so the test needs
    /// no PNG-encoder dependency.
    fn store_len() -> usize {
        bitras_core::image_store::image_store()
            .lock()
            .map(|s| s.len())
            .unwrap_or(usize::MAX)
    }

    /// F-082 (#54): a background decode lands via poll -- placeholder
    /// unregistered, real pixels registered under the same handle.
    #[test]
    fn test_async_decode_poll_registers() {
        let _serial = serial();
        let handle = image::Handle::from_bytes(RED_2X2_PNG.to_vec());
        let hid = handle.id();
        let scope = bitras_core::image_store::ImageScope::new();
        let placeholder = scope.register(1, 1, vec![0, 0, 0, 0]).expect("placeholder");
        let mut pending = std::collections::HashMap::new();
        pending.insert(hid, spawn_image_decode(hid, RED_2X2_PNG.to_vec()));
        let mut ids = std::collections::HashMap::new();
        ids.insert(hid, placeholder);
        let mut animated = std::collections::HashMap::new();

        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        loop {
            poll_pending_image_decodes(&scope, &mut pending, &mut ids, &mut animated);
            if bitras_core::image_store::get_image_dims(ids[&hid]) == Some((2, 2)) {
                break;
            }
            assert!(std::time::Instant::now() < deadline, "decode never landed");
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        assert!(pending.is_empty(), "pending drained");
        assert_ne!(ids[&hid], placeholder);
        assert_eq!(
            bitras_core::image_store::get_image_dims(placeholder),
            None,
            "placeholder unregistered"
        );
        bitras_core::image_store::unregister_image(ids[&hid]);
    }

    /// F-083: looping frame selection over the delay cycle.
    #[test]
    fn test_pick_animation_frame_cycle() {
        let d = [50u32, 50];
        assert_eq!(pick_animation_frame(&d, 0), 0);
        assert_eq!(pick_animation_frame(&d, 49), 0);
        assert_eq!(pick_animation_frame(&d, 50), 1);
        assert_eq!(pick_animation_frame(&d, 99), 1);
        assert_eq!(pick_animation_frame(&d, 100), 0, "loops");
        assert_eq!(pick_animation_frame(&d, 175), 1);
        assert_eq!(pick_animation_frame(&[], 10), 0);
        assert_eq!(pick_animation_frame(&[0, 0], 10), 1, "zero total → last");
    }

    fn two_frame_gif() -> Vec<u8> {
        let mut buf = Vec::new();
        {
            let mut enc =
                gif::Encoder::new(&mut buf, 2, 1, &[0, 0, 0, 255, 0, 0, 0, 0, 255]).unwrap();
            let mut f1 =
                gif::Frame::from_rgba_speed(2, 1, &mut [255, 0, 0, 255, 255, 0, 0, 255], 30);
            f1.delay = 5; // 50 ms
            enc.write_frame(&f1).unwrap();
            let mut f2 =
                gif::Frame::from_rgba_speed(2, 1, &mut [0, 0, 255, 255, 0, 0, 255, 255], 30);
            f2.delay = 5;
            enc.write_frame(&f2).unwrap();
        }
        buf
    }

    /// F-083: a 2-frame GIF decodes both frames and the renderer
    /// draws the time-selected frame.
    #[test]
    fn test_animated_gif_frames_decode_and_pick() {
        let _serial = serial();
        let gif_bytes = two_frame_gif();
        let frames = decode_gif_frames(&gif_bytes).expect("gif frames decode");
        assert_eq!(frames.len(), 2);
        assert_eq!(frames[0].delay_ms, 50);
        assert_eq!(frames[0].width, 2);
        assert_eq!(frames[1].pixels[..4], [0, 0, 255, 255], "frame 1 blue");

        let mut r = BitrasRenderer::new();
        let handle = image::Handle::from_bytes(gif_bytes);
        let hid = handle.id();
        let bounds = iced_core::Rectangle {
            x: 0.0,
            y: 0.0,
            width: 2.0,
            height: 1.0,
        };
        r.draw_image(image::Image::new(handle.clone()), bounds, bounds);
        // Poll until the background decode lands in the animated map.
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        while !r.animated_images.contains_key(&hid) {
            poll_pending_image_decodes(
                &r.image_scope,
                &mut r.pending_image_decodes,
                &mut r.image_ids,
                &mut r.animated_images,
            );
            assert!(std::time::Instant::now() < deadline, "decode never landed");
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        let frame_ids = r.animated_images[&hid].frame_ids.clone();
        assert_eq!(frame_ids.len(), 2);
        assert_eq!(r.animated_images[&hid].delays_ms, [50, 50]);

        // Backdate the clock 75 ms -> second frame (50..100 ms window).
        r.animated_images.get_mut(&hid).unwrap().started =
            std::time::Instant::now() - std::time::Duration::from_millis(75);
        r.clear();
        r.draw_image(image::Image::new(handle), bounds, bounds);
        let node_id = match &r.scene().nodes[0].kind {
            NodeKind::Image(n) => n.handle.0,
            other => panic!("expected Image node, got {other:?}"),
        };
        assert_eq!(node_id, frame_ids[1], "elapsed 75ms selects frame 1");

        for fid in frame_ids {
            bitras_core::image_store::unregister_image(fid);
        }
        r.animated_images.clear();
        r.image_ids.clear();
    }

    fn two_frame_apng() -> Vec<u8> {
        let mut buf = Vec::new();
        let mut enc = png::Encoder::new(&mut buf, 2, 1);
        enc.set_color(png::ColorType::Rgba);
        enc.set_depth(png::BitDepth::Eight);
        enc.set_animated(2, 0).unwrap();
        let mut w = enc.write_header().unwrap();
        w.set_frame_delay(1, 20).unwrap();
        w.write_image_data(&[255, 0, 0, 255, 255, 0, 0, 255])
            .unwrap();
        w.set_frame_delay(1, 20).unwrap();
        w.set_blend_op(png::BlendOp::Source).unwrap();
        w.write_image_data(&[0, 0, 255, 255, 0, 0, 255, 255])
            .unwrap();
        drop(w);
        buf
    }

    /// F-088 (#51): APNG frames decode composited and animate
    /// through the same poll/pick path as GIF.
    #[test]
    fn test_animated_apng_frames_decode_and_pick() {
        let _serial = serial();
        let apng = two_frame_apng();
        let frames = decode_apng_frames(&apng).expect("apng frames decode");
        assert_eq!(frames.len(), 2);
        assert_eq!(frames[0].delay_ms, 50);
        assert_eq!(frames[1].pixels[..4], [0, 0, 255, 255], "frame 1 blue");

        let mut r = BitrasRenderer::new();
        let handle = image::Handle::from_bytes(apng);
        let hid = handle.id();
        let bounds = iced_core::Rectangle {
            x: 0.0,
            y: 0.0,
            width: 2.0,
            height: 1.0,
        };
        r.draw_image(image::Image::new(handle.clone()), bounds, bounds);
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        while !r.animated_images.contains_key(&hid) {
            poll_pending_image_decodes(
                &r.image_scope,
                &mut r.pending_image_decodes,
                &mut r.image_ids,
                &mut r.animated_images,
            );
            assert!(std::time::Instant::now() < deadline, "decode never landed");
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        let frame_ids = r.animated_images[&hid].frame_ids.clone();
        assert_eq!(frame_ids.len(), 2);
        assert_eq!(r.animated_images[&hid].delays_ms, [50, 50]);

        r.animated_images.get_mut(&hid).unwrap().started =
            std::time::Instant::now() - std::time::Duration::from_millis(75);
        r.clear();
        r.draw_image(image::Image::new(handle), bounds, bounds);
        let node_id = match &r.scene().nodes[0].kind {
            NodeKind::Image(n) => n.handle.0,
            other => panic!("expected Image node, got {other:?}"),
        };
        assert_eq!(node_id, frame_ids[1], "elapsed 75ms selects frame 1");

        for fid in frame_ids {
            bitras_core::image_store::unregister_image(fid);
        }
        r.animated_images.clear();
        r.image_ids.clear();
    }

    /// B-013: dropping a renderer releases every image it registered, even
    /// ones still mapped in `image_ids`, instead of leaking them to global
    /// LRU eviction.
    #[test]
    fn test_renderer_drop_clears_its_images() {
        let _serial = serial();
        let id = {
            let mut r = BitrasRenderer::new();
            let handle = image::Handle::from_rgba(1, 1, vec![255, 0, 0, 255]);
            let hid = handle.id();
            let bounds = iced_core::Rectangle {
                x: 0.0,
                y: 0.0,
                width: 1.0,
                height: 1.0,
            };
            r.draw_image(image::Image::new(handle), bounds, bounds);
            let id = *r.image_ids.get(&hid).expect("draw must register");
            assert!(
                bitras_core::image_store::get_image(id).is_some(),
                "entry must exist while the renderer is alive"
            );
            id
        };
        assert!(
            bitras_core::image_store::get_image(id).is_none(),
            "dropping the renderer must clear its image scope"
        );
    }

    /// B-013: a malformed RGBA handle is a visible rejection (no scene node,
    /// no store entry) instead of a silent lookup miss.
    #[test]
    fn test_invalid_rgba_buffer_is_dropped_not_registered() {
        let _serial = serial();
        let before = store_len();
        let mut r = BitrasRenderer::new();
        let handle = image::Handle::from_rgba(2, 2, vec![0u8; 12]); // needs 16
        let bounds = iced_core::Rectangle {
            x: 0.0,
            y: 0.0,
            width: 2.0,
            height: 2.0,
        };
        r.draw_image(image::Image::new(handle), bounds, bounds);
        assert!(r.scene.nodes.is_empty(), "no node for a rejected image");
        assert!(r.image_ids.is_empty(), "no id mapping for a rejected image");
        assert_eq!(store_len(), before, "nothing entered the global store");
    }

    /// B-014: the PNG-dimension cache evicts one entry at its cap instead of
    /// flushing all 128 (a flush would re-decode every live image's header on
    /// the next layout pass).
    #[test]
    fn test_png_dims_cache_evicts_one_not_all() {
        let _serial = serial();
        png_dims_cache()
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clear();
        let mut ids = Vec::new();
        for i in 0..128u32 {
            let id = image::Handle::from_bytes(vec![i as u8]).id();
            ids.push(id);
            cache_png_dims(id, (i + 1, i + 2));
        }
        {
            let c = png_dims_cache().lock().unwrap_or_else(|e| e.into_inner());
            assert_eq!(c.len(), 128, "cache is bounded");
            assert_eq!(c.get(&ids[0]).copied(), Some((1, 2)));
        }

        let extra = image::Handle::from_bytes(vec![255]).id();
        cache_png_dims(extra, (9, 9));
        {
            let c = png_dims_cache().lock().unwrap_or_else(|e| e.into_inner());
            assert_eq!(c.len(), 128, "one insertion evicts exactly one entry");
            assert!(c.contains_key(&extra));
            let survived = ids.iter().filter(|id| c.contains_key(id)).count();
            assert_eq!(survived, 127, "no wholesale flush");
        }
        png_dims_cache()
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clear();
    }

    /// N1: load_image must not grow the global store (it has &self and could
    /// never unregister); exactly one entry appears after draw_image.
    #[test]
    fn test_n1_load_image_does_not_leak() {
        let _serial = serial();
        let mut r = BitrasRenderer::new();
        let handle = image::Handle::from_bytes(RED_2X2_PNG.to_vec());
        let before = store_len();
        r.load_image(&handle).expect("valid PNG loads");
        r.load_image(&handle).expect("second load loads");
        assert_eq!(store_len(), before, "load_image must not register");
        // C6 fallback: measurable via decode even though nothing is tracked.
        assert_eq!(
            r.measure_image(&handle),
            Some(iced_core::Size::new(2, 2)),
            "undrawn image measurable without registration"
        );
        assert_eq!(store_len(), before, "measuring must not register");

        r.draw_image(
            image::Image::new(handle.clone()),
            iced_core::Rectangle {
                x: 0.0,
                y: 0.0,
                width: 2.0,
                height: 2.0,
            },
            iced_core::Rectangle {
                x: 0.0,
                y: 0.0,
                width: 8.0,
                height: 8.0,
            },
        );
        assert_eq!(store_len(), before + 1, "exactly one entry per drawn image");
        assert_eq!(
            r.measure_image(&handle),
            Some(iced_core::Size::new(2, 2)),
            "drawn image is measurable"
        );
        for id in r.image_ids.values() {
            bitras_core::image_store::unregister_image(*id);
        }
        r.image_ids.clear();
        assert_eq!(store_len(), before, "cleanup restores the store");
    }

    /// D1: drawing the same handle twice in one frame must keep BOTH command
    /// references resolvable. The old per-draw unregister removed the ID that
    /// the first DrawImage had already recorded, so the first copy vanished.
    #[test]
    fn test_same_handle_twice_keeps_both_live() {
        let _serial = serial();
        let mut r = BitrasRenderer::new();
        let handle = image::Handle::from_rgba(2, 2, [255, 0, 0, 255].repeat(4));
        for x in [0.0f32, 16.0] {
            r.draw_image(
                image::Image::new(handle.clone()),
                iced_core::Rectangle {
                    x,
                    y: 0.0,
                    width: 2.0,
                    height: 2.0,
                },
                iced_core::Rectangle {
                    x: 0.0,
                    y: 0.0,
                    width: 32.0,
                    height: 8.0,
                },
            );
        }
        let cmds = bitras_core::render_graph::build(r.scene());
        let ids: Vec<u64> = cmds
            .iter()
            .filter_map(|c| match c {
                bitras_core::command::RenderCommand::DrawImage { handle, .. } => Some(handle.0),
                _ => None,
            })
            .collect();
        assert_eq!(ids.len(), 2, "two DrawImage commands");
        let store = bitras_core::image_store::lock_store();
        for id in &ids {
            assert!(
                store.get(id).is_some(),
                "DrawImage id {id} must still resolve in the store"
            );
        }
        assert_eq!(
            ids[0], ids[1],
            "one handle -> one stable store id per frame"
        );
        drop(store);
        for id in r.image_ids.values() {
            bitras_core::image_store::unregister_image(*id);
        }
        r.image_ids.clear();
    }

    /// C6: measuring an undrawn image works and grows nothing.
    #[test]
    fn test_c6_measure_without_draw() {
        let _serial = serial();
        let r = BitrasRenderer::new();
        let handle = image::Handle::from_bytes(RED_2X2_PNG.to_vec());
        let before = store_len();
        assert_eq!(
            r.measure_image(&handle),
            Some(iced_core::Size::new(2, 2)),
            "undrawn PNG is measurable via decode fallback"
        );
        assert_eq!(store_len(), before, "measuring must not register");
        let rgba = image::Handle::from_rgba(2, 2, vec![0u8; 16]);
        assert_eq!(
            r.measure_image(&rgba),
            Some(iced_core::Size::new(2, 2)),
            "Rgba dims need no decode"
        );
        assert_eq!(store_len(), before, "Rgba measure registers nothing");
    }

    /// F7 (image hide cycle). A handle keeps ONE stable store id for as long
    /// as the entry survives; a per-frame re-register would invalidate every
    /// DrawImage command already recorded for the same handle earlier in the
    /// frame (D1). On a store miss (eviction) the entry is re-created and the
    /// tracked id is replaced, so the store stays bounded by A3 eviction.
    ///
    /// Locked here: drawing the same handle every frame, hiding it for a run
    /// of frames, then showing it again never accumulates store entries and
    /// never leaves the image missing -- exactly one tracked id throughout.
    #[test]
    fn test_f7_hide_cycle_stays_bounded() {
        let _serial = serial();
        let mut r = BitrasRenderer::new();
        let handle = image::Handle::from_bytes(RED_2X2_PNG.to_vec());
        let draw = |r: &mut BitrasRenderer| {
            r.draw_image(
                image::Image::new(handle.clone()),
                iced_core::Rectangle {
                    x: 0.0,
                    y: 0.0,
                    width: 2.0,
                    height: 2.0,
                },
                iced_core::Rectangle {
                    x: 0.0,
                    y: 0.0,
                    width: 8.0,
                    height: 8.0,
                },
            );
            r.scene.clear();
        };
        let before = store_len();
        // A3 sibling tests may hold up to 2 transient entries mid-flight, so
        // bound the global store loosely; OUR handle's footprint is exact.
        let bounded = |r: &BitrasRenderer| {
            assert!(store_len() <= before + 3, "global store stays bounded");
            assert_eq!(r.image_ids.len(), 1, "one handle -> one tracked id");
            let id = *r.image_ids.values().next().expect("tracked id");
            assert!(
                bitras_core::image_store::lock_store().get(&id).is_some(),
                "the shown image is present in the store"
            );
            id
        };
        // Shown every frame for 64 frames.
        for _ in 0..64 {
            draw(&mut r);
            bounded(&r);
        }
        // Hidden for 40 frames (undrawn): entry persists, nothing grows.
        for _ in 0..40 {
            r.scene.clear();
        }
        assert_eq!(r.image_ids.len(), 1, "hidden frames keep the tracked id");
        // Re-shown after the hide cycle: still exactly one entry.
        for _ in 0..8 {
            draw(&mut r);
            bounded(&r);
        }
        let id = *r.image_ids.values().next().expect("tracked id");
        bitras_core::image_store::unregister_image(id);
        r.image_ids.clear();
        assert!(store_len() <= before + 2, "cleanup restores the store");
    }

    /// D20: a hidden handle must leave both `image_ids` and the global store
    /// after the TTL, while a handle drawn every frame survives the same
    /// number of sweeps (the mapping must not grow for the session's life).
    #[test]
    fn test_d20_image_ids_pruned_after_ttl_but_live_one_survives() {
        use iced_core::Renderer as _;

        let _serial = serial();
        let mut r = BitrasRenderer::new();
        let handle = image::Handle::from_rgba(1, 1, vec![255, 0, 0, 255]);
        let handle_id = handle.id();
        let bounds = iced_core::Rectangle {
            x: 0.0,
            y: 0.0,
            width: 1.0,
            height: 1.0,
        };
        let draw = |r: &mut BitrasRenderer| {
            r.draw_image(image::Image::new(handle.clone()), bounds, bounds);
        };
        draw(&mut r);
        let store_id = *r.image_ids.get(&handle_id).expect("first draw must map");
        assert!(bitras_core::image_store::get_image(store_id).is_some());

        // Keep it displayed for longer than the TTL: each draw refreshes the
        // generation, so the sweeper must never collect it.
        for _ in 0..(crate::renderer::IMAGE_ID_TTL_FRAMES + 10) {
            draw(&mut r);
            r.reset(bounds);
        }
        assert!(
            r.image_ids.contains_key(&handle_id),
            "image drawn every frame must survive TTL sweeps"
        );
        assert!(bitras_core::image_store::get_image(store_id).is_some());

        // Hide it: after the TTL, both the mapping and the pixels must go.
        for _ in 0..(crate::renderer::IMAGE_ID_TTL_FRAMES + 2) {
            r.reset(bounds);
        }
        assert!(
            !r.image_ids.contains_key(&handle_id),
            "hidden image mapping must be pruned"
        );
        assert!(
            bitras_core::image_store::get_image(store_id).is_none(),
            "hidden image store entry must be unregistered"
        );
    }
}

#[cfg(test)]
#[cfg(not(feature = "software"))]
mod no_software_tests {
    use super::super::*;
    use iced_core::image::Renderer as _;

    /// D2: a GPU-only build still decodes PNG bytes (the decoder no longer
    /// depends on the `software` feature).
    #[test]
    fn test_bytes_decode_without_software_feature() {
        let r = BitrasRenderer::new();
        let handle = image::Handle::from_bytes(super::RED_2X2_PNG.to_vec());
        assert!(r.load_image(&handle).is_ok());
        assert_eq!(r.measure_image(&handle), Some(iced_core::Size::new(2, 2)));
    }

    #[test]
    fn test_garbage_bytes_are_invalid() {
        let r = BitrasRenderer::new();
        let handle = image::Handle::from_bytes(vec![0, 1, 2, 3]);
        assert!(r.load_image(&handle).is_err());
        assert_eq!(r.measure_image(&handle), None);
    }

    #[test]
    fn test_rgba_without_decoder_still_works() {
        let r = BitrasRenderer::new();
        let handle = image::Handle::from_rgba(2, 2, vec![255u8; 16]);
        assert!(r.load_image(&handle).is_ok());
        assert_eq!(r.measure_image(&handle), Some(iced_core::Size::new(2, 2)));
    }
}

#[cfg(test)]
mod rgba_alpha_tests {
    use super::super::*;
    use iced_core::image::Renderer as _;

    /// D7: the store's contract is premultiplied RGBA, but `Handle::Rgba` is
    /// straight-alpha iced pixel data. Drawing a half-transparent red handle
    /// must store (128, 0, 0, 128), not (255, 0, 0, 128), or every backend
    /// that blends premultiplied pixels renders it too bright (and OpenGL,
    /// which used SRC_ALPHA, double-multiplied the alpha).
    #[test]
    fn test_rgba_handle_is_premultiplied_on_draw() {
        let mut r = BitrasRenderer::new();
        let handle = image::Handle::from_rgba(1, 1, vec![255, 0, 0, 128]);
        r.draw_image(
            image::Image::new(handle),
            iced_core::Rectangle {
                x: 0.0,
                y: 0.0,
                width: 1.0,
                height: 1.0,
            },
            iced_core::Rectangle {
                x: 0.0,
                y: 0.0,
                width: 8.0,
                height: 8.0,
            },
        );
        let id = *r.image_ids.values().next().expect("tracked image id");
        let pixels = {
            let store = bitras_core::image_store::lock_store();
            let (w, h, px) = store.get(&id).expect("registered image");
            assert_eq!((*w, *h), (1, 1));
            px[..4].to_vec()
        };
        assert_eq!(
            pixels,
            vec![128, 0, 0, 128],
            "straight RGBA must be premultiplied at the store boundary"
        );
        bitras_core::image_store::unregister_image(id);
        r.image_ids.clear();
    }
}

#[cfg(test)]
mod format_tests {
    use super::super::*;
    use iced_core::image::Renderer as _;

    const RED_JPEG: &[u8] = include_bytes!("../../tests/fixtures/red_2x2.jpg");
    const RED_GIF: &[u8] = include_bytes!("../../tests/fixtures/red_2x2.gif");
    const RED_BMP: &[u8] = include_bytes!("../../tests/fixtures/red_2x2.bmp");
    /// B-006: lossy WebP (PIL, quality 95) -- the common photo-ish case.
    const RED_WEBP: &[u8] = include_bytes!("../../tests/fixtures/red_2x2.webp");

    fn assert_red_2x2(name: &str, data: &[u8]) {
        let (w, h, px) = decode_image(data).unwrap_or_else(|| panic!("{name} must decode"));
        assert_eq!((w, h), (2, 2), "{name} dimensions");
        assert_eq!(px.len(), 2 * 2 * 4, "{name} RGBA bytes");
        let px = &px[..4];
        assert!(px[0] > 200, "{name} red channel: {px:?}");
        assert!(px[1] < 60 && px[2] < 60, "{name} is red: {px:?}");
        assert_eq!(px[3], 255, "{name} opaque");
    }

    /// D13: JPEG icons used to be dropped because only PNG bytes decoded.
    #[test]
    fn test_jpeg_decodes_to_rgba() {
        assert_red_2x2("jpeg", RED_JPEG);
    }

    #[test]
    fn test_gif_decodes_first_frame_to_rgba() {
        assert_red_2x2("gif", RED_GIF);
    }

    #[test]
    fn test_bmp_decodes_to_rgba() {
        assert_red_2x2("bmp", RED_BMP);
    }

    /// B-006: lossy WebP bytes decode through the same premultiplied path.
    #[test]
    fn test_webp_lossy_decodes_to_rgba() {
        assert_red_2x2("webp", RED_WEBP);
    }

    /// B-006: lossless WebP with alpha exercises the RGB->RGBA expansion
    /// guard and the premultiply contract on the WebP path.
    #[test]
    fn test_webp_lossless_alpha_premultiplies() {
        // 2x1: opaque red, then half-alpha blue.
        let straight = [255u8, 0, 0, 255, 0, 0, 255, 128];
        let mut encoded = Vec::new();
        image_webp::WebPEncoder::new(&mut encoded)
            .encode(&straight, 2, 1, image_webp::ColorType::Rgba8)
            .expect("lossless webp encode");
        let (w, h, px) = decode_image(&encoded).expect("lossless webp decodes");
        assert_eq!((w, h), (2, 1));
        assert_eq!(&px[0..4], &[255, 0, 0, 255]);
        assert_eq!(&px[4..8], &[0, 0, 128, 128]);
    }

    #[test]
    fn test_webp_truncated_is_rejected() {
        let mut data = b"RIFF\0\0\0\0WEBP".to_vec();
        data.extend_from_slice(b"VP8 \0\0\0\0");
        assert!(decode_image(&data).is_none());
    }

    /// Every D13 format must be measurable without the software backend and
    /// without registering into the shared store.
    #[test]
    fn test_formats_measure_without_registration() {
        let r = BitrasRenderer::new();
        for (name, data) in [
            ("jpeg", RED_JPEG),
            ("gif", RED_GIF),
            ("bmp", RED_BMP),
            ("webp", RED_WEBP),
        ] {
            let handle = image::Handle::from_bytes(data.to_vec());
            assert_eq!(
                r.measure_image(&handle),
                Some(iced_core::Size::new(2, 2)),
                "{name} measurable"
            );
            assert!(r.load_image(&handle).is_ok(), "{name} loadable");
        }
    }

    /// B-003: EXIF orientation 6 rotates a stored 8x4 (left red, right
    /// blue) photo 90 degrees clockwise into 4x8 with red on top.
    #[test]
    fn test_jpeg_exif_orientation_6() {
        let data = include_bytes!("../../tests/fixtures/orient6.jpg");
        let (w, h, px) = decode_image(data).expect("oriented jpeg decodes");
        assert_eq!((w, h), (4, 8), "orientation 6 swaps the dimensions");
        let at = |x: usize, y: usize| {
            let i = (y * w as usize + x) * 4;
            (px[i], px[i + 1], px[i + 2], px[i + 3])
        };
        let top = at(2, 1);
        assert!(
            top.0 > 200 && top.2 < 60 && top.3 == 255,
            "top is red: {top:?}"
        );
        let bottom = at(2, 6);
        assert!(
            bottom.2 > 200 && bottom.0 < 60,
            "bottom is blue: {bottom:?}"
        );
    }

    /// B-003: orientation 8 rotates the other way, so the blue half lands
    /// on top of the 4x8 result.
    #[test]
    fn test_jpeg_exif_orientation_8() {
        let data = include_bytes!("../../tests/fixtures/orient8.jpg");
        let (w, h, px) = decode_image(data).expect("oriented jpeg decodes");
        assert_eq!((w, h), (4, 8));
        let at = |x: usize, y: usize| {
            let i = (y * w as usize + x) * 4;
            (px[i], px[i + 1], px[i + 2])
        };
        let top = at(2, 1);
        assert!(top.2 > 200 && top.0 < 60, "top is blue: {top:?}");
        let bottom = at(2, 6);
        assert!(bottom.0 > 200 && bottom.2 < 60, "bottom is red: {bottom:?}");
    }

    /// A JPEG without EXIF (or with orientation 1) keeps its stored size.
    #[test]
    fn test_jpeg_without_exif_is_unrotated() {
        let data = include_bytes!("../../tests/fixtures/red_2x2.jpg");
        let (w, h, _) = decode_image(data).expect("plain jpeg decodes");
        assert_eq!((w, h), (2, 2));
    }

    fn multi_frame_gif(frames: usize) -> Vec<u8> {
        let mut out = Vec::new();
        {
            let mut enc =
                gif::Encoder::new(&mut out, 4, 4, &[0, 0, 0, 255, 0, 0]).expect("gif encoder");
            enc.set_repeat(gif::Repeat::Infinite).expect("repeat");
            for _ in 0..frames {
                let frame = gif::Frame {
                    width: 4,
                    height: 4,
                    delay: 10,
                    buffer: std::borrow::Cow::Owned(vec![0u8; 16]),
                    ..Default::default()
                };
                enc.write_frame(&frame).expect("gif frame");
            }
        }
        out
    }

    fn multi_frame_apng(frames: usize) -> Vec<u8> {
        let mut out = Vec::new();
        {
            let mut enc = png::Encoder::new(&mut out, 4, 4);
            enc.set_color(png::ColorType::Rgba);
            enc.set_depth(png::BitDepth::Eight);
            enc.set_animated(frames as u32, 0).expect("animated png");
            let mut writer = enc.write_header().expect("png header");
            for i in 0..frames {
                let value = if i % 2 == 0 { 255u8 } else { 0 };
                writer
                    .write_image_data(&[value; 4 * 4 * 4])
                    .expect("apng frame");
            }
        }
        out
    }

    /// B-004: GIF frame decoding stops at the byte budget instead of
    /// accumulating every full-canvas frame.
    #[test]
    fn test_gif_animation_frame_budget() {
        let data = multi_frame_gif(8);
        assert_eq!(decode_gif_frames(&data).expect("full gif").len(), 8);
        let frame_bytes = 4 * 4 * 4;
        let capped = decode_gif_frames_with_budget(&data, frame_bytes * 3).expect("capped gif");
        assert_eq!(capped.len(), 3, "budget allows exactly three frames");
        // The NOTES scenario: 4000x4000 RGBA cannot reach 64 frames.
        assert!(!animation_frame_fits(
            4000 * 4000 * 4,
            63,
            MAX_ANIMATED_BYTES
        ));
    }

    /// B-004: APNG uses the same ceiling.
    #[test]
    fn test_apng_animation_frame_budget() {
        let data = multi_frame_apng(6);
        assert_eq!(decode_apng_frames(&data).expect("full apng").len(), 6);
        let frame_bytes = 4 * 4 * 4;
        let capped = decode_apng_frames_with_budget(&data, frame_bytes * 2).expect("capped apng");
        assert_eq!(capped.len(), 2, "budget allows exactly two frames");
    }

    /// The decoder is magic-byte based; arbitrary bytes stay invalid even
    /// when their extension promises a format.
    #[test]
    fn test_unknown_magic_is_rejected() {
        assert!(decode_image(&[0xFF, 0xD8, 0x00, 0x00]).is_none());
        assert!(decode_image(b"BM").is_none());
        assert!(decode_image(b"GIF89a").is_none());
        // B-006: RIFF alone is not enough; the WEBP fourcc must follow.
        assert!(decode_image(b"RIFF\0\0\0\0WEBP").is_none());
    }
}

#[cfg(test)]
mod path_validation_tests {
    use super::super::read_icon_file;

    #[test]
    fn rejects_parent_dir_escape() {
        assert!(read_icon_file(std::path::Path::new("/tmp/../etc/passwd.png")).is_none());
        assert!(read_icon_file(std::path::Path::new("a/../../b.png")).is_none());
    }

    #[test]
    fn rejects_unsupported_extension() {
        assert!(read_icon_file(std::path::Path::new("/tmp/icon.svg")).is_none());
        assert!(read_icon_file(std::path::Path::new("/tmp/icon")).is_none());
        assert!(read_icon_file(std::path::Path::new("/tmp/icon.tiff")).is_none());
    }

    /// D13: JPEG/GIF/BMP icon paths are accepted by the same bounded reader.
    /// B-006: WebP joins them.
    #[test]
    fn accepts_d13_extensions() {
        let dir = std::env::temp_dir();
        for (name, ext) in [
            ("bitras-icon-jpg", "jpg"),
            ("bitras-icon-jpeg", "jpeg"),
            ("bitras-icon-gif", "gif"),
            ("bitras-icon-bmp", "bmp"),
            ("bitras-icon-webp", "webp"),
        ] {
            let p = dir.join(format!("{name}-{}.{}", std::process::id(), ext));
            std::fs::write(&p, b"probe").expect("temp icon written");
            assert!(
                read_icon_file(&p).is_some(),
                "{ext} icon path must be readable"
            );
            std::fs::remove_file(&p).ok();
        }
    }

    #[test]
    fn rejects_missing_and_directory() {
        assert!(read_icon_file(std::path::Path::new("/tmp/bitras-no-such-icon-xyz.png")).is_none());
        assert!(read_icon_file(std::path::Path::new("/tmp")).is_none());
    }
}

#[cfg(test)]
mod b006_tests {
    use super::super::*;

    /// B-006: the default pixel ceiling admits a 48 MP photo (8000x6000)
    /// and rejects one pixel more.
    #[test]
    fn test_default_pixel_cap_admits_48mp() {
        assert!(checked_dims_with(8000, 6000, DEFAULT_MAX_IMAGE_PIXELS).is_some());
        assert!(checked_dims_with(8000, 6001, DEFAULT_MAX_IMAGE_PIXELS).is_none());
        assert!(checked_dims_with(0, 6000, DEFAULT_MAX_IMAGE_PIXELS).is_none());
    }

    #[test]
    fn test_cap_overrides_accept_positive_values_only() {
        assert_eq!(parse_positive_usize(Some(" 123 ".into())), Some(123));
        assert_eq!(parse_positive_usize(Some("0".into())), None);
        assert_eq!(parse_positive_usize(Some("-5".into())), None);
        assert_eq!(parse_positive_usize(Some("junk".into())), None);
        assert_eq!(parse_positive_usize(None), None);
        assert_eq!(
            parse_positive_u64(Some("48000000".into())),
            Some(48_000_000)
        );
        assert_eq!(parse_positive_u64(Some("0".into())), None);
    }

    #[test]
    fn test_failure_reason_names_unsupported_format() {
        let reason = decode_failure_reason(b"not an image");
        assert!(reason.contains("unsupported"), "{reason}");
        assert!(reason.contains("WebP"), "{reason}");
    }

    /// A PNG header that declares 100000x100000 must be named as a pixel-cap
    /// rejection, not as corruption.
    #[test]
    fn test_failure_reason_names_pixel_cap() {
        let mut data = b"\x89PNG\r\n\x1a\n".to_vec();
        data.extend_from_slice(&13u32.to_be_bytes());
        data.extend_from_slice(b"IHDR");
        data.extend_from_slice(&100_000u32.to_be_bytes());
        data.extend_from_slice(&100_000u32.to_be_bytes());
        data.extend_from_slice(&[8, 6, 0, 0, 0]);
        let reason = decode_failure_reason(&data);
        assert!(reason.contains("image cap"), "{reason}");
        assert!(reason.contains("BITRAS_MAX_IMAGE_PIXELS"), "{reason}");
        let error = decode_image_detailed(&data).expect_err("oversized header rejected");
        assert_eq!(error, reason);
    }

    #[test]
    fn test_failure_reason_names_corrupt_known_format() {
        let mut data = b"\x89PNG\r\n\x1a\n".to_vec();
        data.extend_from_slice(&[0, 0, 0, 0]);
        let reason = decode_failure_reason(&data);
        assert!(reason.contains("PNG"), "{reason}");
        assert!(reason.contains("corrupt"), "{reason}");
    }

    #[test]
    fn test_byte_cap_message_names_the_override() {
        let message = byte_cap_message(max_image_bytes() + 1);
        assert!(message.contains("byte cap"), "{message}");
        assert!(message.contains("BITRAS_MAX_IMAGE_BYTES"), "{message}");
    }
}

#[cfg(test)]
mod clip_tests {
    use super::super::*;
    use iced_core::image::Renderer as _;
    use iced_core::Renderer as _;

    /// D6: `draw_image` must honour iced's per-draw `clip_bounds`, not only
    /// the active layer clip.
    #[test]
    fn draw_image_uses_per_draw_clip_bounds() {
        let mut r = BitrasRenderer::new();
        let handle = image::Handle::from_rgba(2, 2, vec![255u8; 16]);
        r.start_layer(iced_core::Rectangle {
            x: 0.0,
            y: 0.0,
            width: 100.0,
            height: 100.0,
        });
        r.draw_image(
            image::Image::new(handle),
            iced_core::Rectangle {
                x: 10.0,
                y: 10.0,
                width: 20.0,
                height: 20.0,
            },
            iced_core::Rectangle {
                x: 5.0,
                y: 5.0,
                width: 10.0,
                height: 10.0,
            },
        );
        let node = r.scene.nodes.last().expect("image node");
        assert_eq!(node.clip, Some(BitrasRect::new(5.0, 5.0, 10.0, 10.0)));
        // DrawImage registers the handle; clean up the shared store.
        for id in r.image_ids.values() {
            bitras_core::image_store::unregister_image(*id);
        }
    }
}

#[cfg(test)]
#[cfg(feature = "software")]
mod path_live_tests {
    use super::super::*;
    use super::RED_2X2_PNG;
    use iced_core::image::Renderer as _;

    fn temp_icon(name: &str) -> std::path::PathBuf {
        let p = std::env::temp_dir().join(format!(
            "bitras-icon-test-{}-{name}.png",
            std::process::id()
        ));
        std::fs::write(&p, RED_2X2_PNG).expect("temp icon written");
        p
    }

    #[test]
    fn test_path_loads_and_measures() {
        let p = temp_icon("ok");
        let r = BitrasRenderer::new();
        let handle = image::Handle::from_path(&p);
        assert!(r.load_image(&handle).is_ok(), "path icon must load");
        assert_eq!(r.measure_image(&handle), Some(iced_core::Size::new(2, 2)));
        std::fs::remove_file(&p).ok();
    }

    /// B-003: EXIF orientation applies to `Handle::Path` too, since both
    /// handle kinds converge on the same bounded decoder.
    #[test]
    fn test_path_jpeg_orientation_applies() {
        let p = std::env::temp_dir().join(format!("bitras-icon-orient-{}.jpg", std::process::id()));
        std::fs::write(&p, include_bytes!("../../tests/fixtures/orient6.jpg"))
            .expect("temp oriented jpeg written");
        let r = BitrasRenderer::new();
        let handle = image::Handle::from_path(&p);
        assert_eq!(r.measure_image(&handle), Some(iced_core::Size::new(4, 8)));
        assert!(r.load_image(&handle).is_ok());
        std::fs::remove_file(&p).ok();
    }

    #[test]
    fn test_path_missing_is_invalid() {
        let r = BitrasRenderer::new();
        let handle = image::Handle::from_path("/tmp/bitras-no-such-icon-xyz.png");
        assert!(r.load_image(&handle).is_err());
        assert_eq!(r.measure_image(&handle), None);
    }
}

#[cfg(test)]
mod failure_reporting_tests {
    use super::super::{take_image_failures, warn_image_failure};
    use iced_core::image;

    /// The public drain must carry the same first failure as the log, and
    /// the per-handle dedupe must not enqueue it again.
    #[test]
    fn failed_image_is_reported_once_and_drainable() {
        let handle = image::Handle::from_rgba(1, 1, vec![255, 0, 0, 255]);
        let id = handle.id();
        let _ = take_image_failures();
        warn_image_failure(id, "bytes", "corrupt test payload");
        warn_image_failure(id, "bytes", "corrupt test payload");
        let failures = take_image_failures();
        let mine: Vec<_> = failures.iter().filter(|f| f.handle == id).collect();
        assert_eq!(mine.len(), 1, "one report per handle: {failures:?}");
        assert_eq!(mine[0].source, "bytes");
        assert!(mine[0].reason.contains("corrupt"));
        assert!(
            take_image_failures().iter().all(|f| f.handle != id),
            "drained failures are not re-queued"
        );
    }

    /// F-231 (eval D-32): QOI sniff + decode (hand-built 2x1 stream:
    /// OP_RGB red, OP_RGBA blue).
    #[test]
    fn decode_qoi_2x1() {
        let mut qoi: Vec<u8> = Vec::new();
        qoi.extend_from_slice(b"qoif");
        qoi.extend_from_slice(&2u32.to_be_bytes());
        qoi.extend_from_slice(&1u32.to_be_bytes());
        qoi.push(4); // channels RGBA
        qoi.push(0); // colorspace sRGB
        qoi.extend_from_slice(&[0xFE, 255, 0, 0]); // OP_RGB red
        qoi.extend_from_slice(&[0xFF, 0, 0, 255, 255]); // OP_RGBA blue
        qoi.extend_from_slice(&[0, 0, 0, 0, 0, 0, 0, 1]); // end marker
        let (w, h, px) = crate::image_render::decode_image_detailed(&qoi).expect("qoi decodes");
        assert_eq!((w, h), (2, 1));
        assert_eq!(&px[..], &[255, 0, 0, 255, 0, 0, 255, 255]);
    }

    /// F-231 (eval D-32): minimal uncompressed little-endian TIFF
    /// (2x1, 8-bit grayscale) decodes to opaque gray RGBA.
    #[test]
    fn decode_tiff_2x1_gray() {
        fn entry(tag: u16, typ: u16, count: u32, val: u32) -> [u8; 12] {
            let mut e = [0u8; 12];
            e[0..2].copy_from_slice(&tag.to_le_bytes());
            e[2..4].copy_from_slice(&typ.to_le_bytes());
            e[4..8].copy_from_slice(&count.to_le_bytes());
            e[8..12].copy_from_slice(&val.to_le_bytes());
            e
        }
        const N: usize = 9;
        let ifd_at = 8usize;
        let data_at = ifd_at + 2 + N * 12 + 4;
        let mut t: Vec<u8> = Vec::new();
        t.extend_from_slice(b"II*\0");
        t.extend_from_slice(&(ifd_at as u32).to_le_bytes());
        t.extend_from_slice(&(N as u16).to_le_bytes());
        // SHORT (3) / LONG (4); values inline in the 4-byte field.
        for e in [
            entry(256, 4, 1, 2),              // ImageWidth
            entry(257, 4, 1, 1),              // ImageLength
            entry(258, 3, 1, 8),              // BitsPerSample
            entry(259, 3, 1, 1),              // Compression = none
            entry(262, 3, 1, 1),              // Photometric = BlackIsZero
            entry(273, 4, 1, data_at as u32), // StripOffsets
            entry(277, 3, 1, 1),              // SamplesPerPixel
            entry(278, 4, 1, 1),              // RowsPerStrip
            entry(279, 4, 1, 2),              // StripByteCounts
        ] {
            t.extend_from_slice(&e);
        }
        t.extend_from_slice(&0u32.to_le_bytes()); // next IFD = none
        assert_eq!(t.len(), data_at);
        t.extend_from_slice(&[128, 255]);
        let (w, h, px) = crate::image_render::decode_image_detailed(&t).expect("tiff decodes");
        assert_eq!((w, h), (2, 1));
        assert_eq!(&px[..], &[128, 128, 128, 255, 255, 255, 255, 255]);
    }

    /// F-231 (eval D-32): an ICO wrapping a PNG entry decodes it.
    /// (The image crate's ICO decoder requires RGBA PNG entries, so
    /// encode a fresh 2x2 RGBA PNG instead of reusing the RGB fixture.)
    #[test]
    fn decode_ico_wrapping_png() {
        let mut png: Vec<u8> = Vec::new();
        {
            let mut enc = png::Encoder::new(&mut png, 2, 2);
            enc.set_color(png::ColorType::Rgba);
            enc.set_depth(png::BitDepth::Eight);
            let mut w = enc.write_header().expect("png header");
            w.write_image_data(&[255, 0, 0, 255].repeat(4))
                .expect("png data");
        }
        let mut ico: Vec<u8> = Vec::new();
        ico.extend_from_slice(&[0, 0, 1, 0, 1, 0]); // reserved, type=icon, count=1
        ico.push(2); // width
        ico.push(2); // height
        ico.push(0); // palette colors
        ico.push(0); // reserved
        ico.extend_from_slice(&1u16.to_le_bytes()); // planes
        ico.extend_from_slice(&32u16.to_le_bytes()); // bit count
        ico.extend_from_slice(&(png.len() as u32).to_le_bytes());
        ico.extend_from_slice(&22u32.to_le_bytes()); // data offset
        ico.extend_from_slice(&png);
        let (w, h, px) = crate::image_render::decode_image_detailed(&ico).expect("ico decodes");
        assert_eq!((w, h), (2, 2));
        assert_eq!(&px[..], &[255, 0, 0, 255].repeat(4)[..]);
    }
}

/// F31: an APNG with a separate default image (`set_sep_def_img(true)`)
/// must decode only its `fcTL` frames -- the default image is not part of
/// the animation and must neither be counted nor surfaced as frame 0.
#[test]
fn apng_separate_default_image_decodes_animation_only() {
    use super::decode_apng_frames;

    let mut buf = Vec::new();
    {
        let mut enc = png::Encoder::new(&mut buf, 2, 1);
        enc.set_color(png::ColorType::Rgba);
        enc.set_depth(png::BitDepth::Eight);
        enc.set_animated(2, 0).expect("png animated header");
        enc.set_sep_def_img(true).expect("png separate default");
        let mut w = enc.write_header().expect("png header");
        // Default image (not part of the animation): green.
        w.write_image_data(&[0, 255, 0, 255, 0, 255, 0, 255])
            .expect("png default image");
        // Animated frame 0: red.
        w.set_frame_delay(1, 20).expect("png frame delay");
        w.set_blend_op(png::BlendOp::Source).expect("png blend op");
        w.set_dispose_op(png::DisposeOp::None)
            .expect("png dispose op");
        w.write_image_data(&[255, 0, 0, 255, 255, 0, 0, 255])
            .expect("png frame 0");
        // Animated frame 1: blue.
        w.set_frame_delay(1, 20).expect("png frame delay");
        w.set_blend_op(png::BlendOp::Source).expect("png blend op");
        w.write_image_data(&[0, 0, 255, 255, 0, 0, 255, 255])
            .expect("png frame 1");
    }

    let frames = decode_apng_frames(&buf).expect("separate default image APNG decodes");
    assert_eq!(frames.len(), 2, "default image must not count as a frame");
    assert_eq!(frames[0].delay_ms, 50);
    assert_eq!(frames[0].pixels[..4], [255, 0, 0, 255], "frame 0 red");
    assert_eq!(frames[1].pixels[..4], [0, 0, 255, 255], "frame 1 blue");
}
