use std::collections::{HashMap, VecDeque};
use std::sync::{Arc, Mutex, OnceLock};

use iced_core::svg;
use iced_core::{Rectangle, Size};

use bitras_core::geometry::Rect as BitrasRect;
use bitras_core::scene::{Node, NodeKind, SvgNode};
use bitras_core::svg::SvgDocument;

use crate::BitrasRenderer;

const MAX_SVG_DIMENSION: f32 = 8192.0;
const MAX_SVG_DOC_ENTRIES: usize = 64;
/// Per-document cache cap: the parser's own 4MiB ceiling (B-007). The old
/// 1MiB cap silently refused 1-4MiB documents, so they were re-parsed on
/// every measure/draw.
const MAX_SVG_DOC_ENTRY_BYTES: usize = bitras_core::svg::MAX_SVG_BYTES;
/// Total bytes across all cached documents.
const MAX_SVG_DOC_BYTES: usize = 16 * 1024 * 1024;

struct CachedSvg {
    dims: (u32, u32),
    document: Arc<SvgDocument>,
    bytes: usize,
    /// B-013: embedded `<image>` store entries belong to this document's
    /// scope and are released when the cache entry is replaced or evicted.
    images: bitras_core::image_store::ImageScope,
}

struct SvgDocCache {
    map: HashMap<u64, CachedSvg>,
    order: VecDeque<u64>,
    bytes: usize,
}

fn svg_doc_cache() -> &'static Mutex<SvgDocCache> {
    static CACHE: OnceLock<Mutex<SvgDocCache>> = OnceLock::new();
    CACHE.get_or_init(|| {
        Mutex::new(SvgDocCache {
            map: HashMap::new(),
            order: VecDeque::new(),
            bytes: 0,
        })
    })
}

fn cached_svg(id: u64) -> Option<((u32, u32), Arc<SvgDocument>)> {
    svg_doc_cache()
        .lock()
        .ok()
        .and_then(|c| c.map.get(&id).map(|e| (e.dims, Arc::clone(&e.document))))
}

/// Insert a parsed SVG document if `id` is not cached yet and return the
/// canonical cached entry. Concurrent misses for the same handle race here:
/// the first inserter wins, and every caller gets that same `Arc` while the
/// loser's freshly parsed document (and its image scope) is discarded.
fn cache_svg(
    id: u64,
    dims: (u32, u32),
    document: Arc<SvgDocument>,
    nbytes: usize,
    images: bitras_core::image_store::ImageScope,
) -> ((u32, u32), Arc<SvgDocument>) {
    if nbytes > MAX_SVG_DOC_ENTRY_BYTES {
        return (dims, document);
    }
    // Scope teardown locks the image store; clear after releasing the SVG
    // cache lock so the two stores never nest in opposite orders.
    let mut evicted = Vec::new();
    let canonical = {
        let mut c = svg_doc_cache().lock().unwrap_or_else(|e| e.into_inner());
        if let Some(existing) = c.map.get(&id) {
            (existing.dims, Arc::clone(&existing.document))
        } else {
            while c.map.len() >= MAX_SVG_DOC_ENTRIES || c.bytes + nbytes > MAX_SVG_DOC_BYTES {
                let Some(oldest) = c.order.pop_front() else {
                    break;
                };
                if let Some(old) = c.map.remove(&oldest) {
                    c.bytes -= old.bytes;
                    evicted.push(old.images);
                }
            }
            let entry = (dims, Arc::clone(&document));
            c.order.push_back(id);
            c.bytes += nbytes;
            c.map.insert(
                id,
                CachedSvg {
                    dims,
                    document,
                    bytes: nbytes,
                    images,
                },
            );
            entry
        }
    };
    for images in evicted {
        images.clear();
    }
    canonical
}

#[cfg(feature = "svg-gzip")]
fn decompress_gzip(bytes: &[u8]) -> Option<Vec<u8>> {
    use std::io::{BufRead, BufReader, Read};
    if bytes.len() < 2 || bytes.len() > bitras_core::svg::MAX_SVG_BYTES {
        return None;
    }
    let cap = bitras_core::svg::MAX_SVG_BYTES + 1;
    let mut reader = BufReader::new(bytes);
    let mut out = Vec::new();
    {
        let mut decoder = flate2::bufread::GzDecoder::new(reader.by_ref());
        decoder
            .by_ref()
            .take(cap as u64)
            .read_to_end(&mut out)
            .ok()?;
    }
    if out.len() > bitras_core::svg::MAX_SVG_BYTES {
        return None;
    }
    if !reader.fill_buf().ok()?.is_empty() {
        return None;
    }
    Some(out)
}

/// F-023: decode embedded `<image>` data URIs into registered handles
/// before caching, so the split emits `DrawImage` for them on every
/// backend. Uses the integration's own PNG/JPEG/GIF/BMP decoders.
fn resolve_svg_images(document: &mut SvgDocument, images: &bitras_core::image_store::ImageScope) {
    document.resolve_images(|_mime, bytes| crate::image_render::decode_and_register(images, bytes));
}

/// Parse SVG source bytes (raw UTF-8 or gzip) into a document.
fn parse_svg_bytes(
    bytes: &[u8],
    images: &bitras_core::image_store::ImageScope,
) -> Option<(SvgDocument, usize)> {
    #[cfg(feature = "svg-gzip")]
    if bytes.len() >= 2 && bytes[0] == 0x1F && bytes[1] == 0x8B {
        let out = decompress_gzip(bytes)?;
        let source = std::str::from_utf8(&out).ok()?;
        let mut document = SvgDocument::parse(source).ok()?;
        resolve_svg_images(&mut document, images);
        return Some((document, out.len()));
    }
    let source = std::str::from_utf8(bytes).ok()?;
    let mut document = SvgDocument::parse(source).ok()?;
    resolve_svg_images(&mut document, images);
    Some((document, bytes.len()))
}

fn parse_document(
    handle: &svg::Handle,
    images: &bitras_core::image_store::ImageScope,
) -> Option<(SvgDocument, usize)> {
    match handle.data() {
        svg::Data::Path(path) => {
            // B-002: iced's standard `Svg::from_path` must work for icons the
            // application itself supplies. Only the explicit handle path is
            // read (never a URL/reference inside a document), and the read is
            // bounded by the same 4MiB parser cap as in-memory SVG bytes.
            let parsed = (|| {
                let len = std::fs::metadata(path).ok()?.len();
                if len > bitras_core::svg::MAX_SVG_BYTES as u64 {
                    return None;
                }
                parse_svg_bytes(&std::fs::read(path).ok()?, images)
            })();
            if parsed.is_none() {
                static WARNED: std::sync::Once = std::sync::Once::new();
                WARNED.call_once(|| {
                    bitras_core::bitras_warn!(
                        "[bitras] SVG file handle unreadable or invalid (limit {} bytes): {}",
                        bitras_core::svg::MAX_SVG_BYTES,
                        path.display()
                    );
                });
            }
            parsed
        }
        svg::Data::Bytes(bytes) => parse_svg_bytes(bytes, images),
    }
}

fn doc_dims(document: &SvgDocument) -> Option<(u32, u32)> {
    let (w, h) = if let (Some(w), Some(h)) = (document.width, document.height) {
        (w, h)
    } else {
        let (_, _, w, h) = document.view_box?;
        (w, h)
    };
    if !w.is_finite() || !h.is_finite() || w > MAX_SVG_DIMENSION || h > MAX_SVG_DIMENSION {
        return None;
    }
    Some((w.max(1.0) as u32, h.max(1.0) as u32))
}

#[cfg(feature = "svg-color-rotation")]
fn finite_rotation(radians: f32) -> f32 {
    if radians.is_finite() {
        radians
    } else {
        0.0
    }
}

impl svg::Renderer for BitrasRenderer {
    fn measure_svg(&self, handle: &svg::Handle) -> Size<u32> {
        let id = handle.id();
        if let Some((dims, _)) = cached_svg(id) {
            return Size::new(dims.0, dims.1);
        }
        let images = bitras_core::image_store::ImageScope::new();
        let Some((document, nbytes)) = parse_document(handle, &images) else {
            return Size::new(100, 100);
        };
        let dims = doc_dims(&document).unwrap_or((100, 100));
        let (dims, _) = cache_svg(id, dims, Arc::new(document), nbytes, images);
        Size::new(dims.0, dims.1)
    }

    fn draw_svg(&mut self, svg: svg::Svg, bounds: Rectangle, clip_bounds: Rectangle) {
        // D6: honour iced's per-draw clip (container/scroll viewport),
        // intersecting it with any active layer clip.
        let clip =
            crate::renderer::clip_with_bounds_transformed(self.clip, clip_bounds, self.transform);
        push_svg_node(self, svg, bounds, self.transform, clip);
    }
}

/// Shared worker for [`svg::Renderer::draw_svg`] and the canvas pipeline:
/// resolves (or registers) the parsed document and pushes the `Svg` node
/// with the caller-supplied screen-space `clip` and the node `transform`
/// (identity or frame-local, already composed with any outer
/// transformation by the caller).
pub(crate) fn push_svg_node(
    renderer: &mut BitrasRenderer,
    svg: svg::Svg,
    bounds: Rectangle,
    transform: Option<[f32; 16]>,
    clip: Option<BitrasRect>,
) {
    let id = svg.handle.id();
    let document = match cached_svg(id) {
        Some((_, document)) => document,
        None => {
            let images = bitras_core::image_store::ImageScope::new();
            let Some((document, nbytes)) = parse_document(&svg.handle, &images) else {
                return;
            };
            let dims = doc_dims(&document).unwrap_or((100, 100));
            let document = Arc::new(document);
            let (_, document) = cache_svg(id, dims, document, nbytes, images);
            document
        }
    };
    #[cfg(feature = "svg-color-rotation")]
    let (color, rotation) = (
        svg.color.map(crate::conversions::to_bitras_color),
        finite_rotation(svg.rotation.0),
    );
    #[cfg(not(feature = "svg-color-rotation"))]
    let (color, rotation) = (None, 0.0);
    renderer.scene.add(Node {
        transform,
        opacity: svg.opacity.clamp(0.0, 1.0),
        clip,
        clip_path: None,
        mask_filter: None,
        kind: NodeKind::Svg(SvgNode {
            rect: BitrasRect::new(bounds.x, bounds.y, bounds.width, bounds.height),
            document,
            color,
            rotation,
        }),
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use iced_core::svg::Renderer as _;

    #[cfg(feature = "software")]
    use bitras_core::backend::RenderBackend;
    #[cfg(feature = "software")]
    use bitras_software::SoftwareBackend;

    const RED_SVG: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" width="10" height="10" viewBox="0 0 10 10"><rect x="0" y="0" width="10" height="10" fill="red"/></svg>"#;

    /// Serializes tests that assert cache identity: the eviction test fills
    /// the shared process cache past capacity, which would otherwise evict a
    /// document between two draw/cache lookups in a parallel test.
    static CACHE_IDENTITY_LOCK: Mutex<()> = Mutex::new(());

    fn lock_cache_identity() -> std::sync::MutexGuard<'static, ()> {
        CACHE_IDENTITY_LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner())
    }

    /// B-013: evicting a cached SVG releases the store images owned by the
    /// evicted document scope instead of leaking them to global LRU eviction.
    #[test]
    fn test_svg_cache_eviction_clears_document_images() {
        let _guard = lock_cache_identity();
        let old_scope = bitras_core::image_store::ImageScope::new();
        let image_id = old_scope
            .register(1, 1, vec![0, 0, 0, 0])
            .expect("valid image");
        let document = Arc::new(SvgDocument::parse(RED_SVG).expect("parse test svg"));
        // Private key that cannot collide with a real iced handle in this
        // test binary.
        let cache_key = 0xFFFF_0001;
        cache_svg(cache_key, (10, 10), Arc::clone(&document), 100, old_scope);
        assert!(bitras_core::image_store::get_image(image_id).is_some());

        // Push MAX_SVG_DOC_ENTRIES newer entries to force the target out.
        for i in 0..MAX_SVG_DOC_ENTRIES {
            let key = 0xFFFF_1000 + i as u64;
            let scope = bitras_core::image_store::ImageScope::new();
            cache_svg(key, (10, 10), Arc::clone(&document), 100, scope);
        }
        assert!(
            bitras_core::image_store::get_image(image_id).is_none(),
            "evicted cache entry must clear its document image scope"
        );
    }

    /// Concurrent misses for one handle must converge on the first inserted
    /// document instead of replacing it (and clearing the winner's images).
    #[test]
    fn test_svg_cache_same_id_keeps_first_document() {
        let _guard = lock_cache_identity();
        let cache_key = 0xFFFF_0002;
        let first_scope = bitras_core::image_store::ImageScope::new();
        let first_image = first_scope
            .register(1, 1, vec![0, 0, 0, 0])
            .expect("valid image");
        let first = Arc::new(SvgDocument::parse(RED_SVG).expect("parse test svg"));
        let (_, cached_first) =
            cache_svg(cache_key, (10, 10), Arc::clone(&first), 100, first_scope);
        assert!(Arc::ptr_eq(&first, &cached_first));

        let second_scope = bitras_core::image_store::ImageScope::new();
        let second_image = second_scope
            .register(1, 1, vec![0, 0, 0, 0])
            .expect("valid image");
        let second = Arc::new(SvgDocument::parse(RED_SVG).expect("parse test svg"));
        let (_, cached_second) = cache_svg(cache_key, (10, 10), second, 100, second_scope);
        assert!(
            Arc::ptr_eq(&first, &cached_second),
            "same-id insert must return the canonical first document"
        );
        assert!(bitras_core::image_store::get_image(first_image).is_some());
        assert!(
            bitras_core::image_store::get_image(second_image).is_none(),
            "losing parse must clear its own image scope"
        );
    }

    #[test]
    fn test_measure_svg_from_memory() {
        let r = BitrasRenderer::new();
        let handle = svg::Handle::from_memory(RED_SVG.as_bytes().to_vec());
        assert_eq!(r.measure_svg(&handle), Size::new(10, 10));
    }

    #[test]
    #[cfg(feature = "software")]
    fn test_svg_end_to_end_pixels() {
        let mut r = BitrasRenderer::new();
        let handle = svg::Handle::from_memory(RED_SVG.as_bytes().to_vec());
        r.draw_svg(
            svg::Svg::new(handle),
            Rectangle {
                x: 0.0,
                y: 0.0,
                width: 10.0,
                height: 10.0,
            },
            Rectangle {
                x: 0.0,
                y: 0.0,
                width: 10.0,
                height: 10.0,
            },
        );

        let cmds = bitras_core::render_graph::build(r.scene());
        assert!(
            cmds.iter()
                .any(|c| matches!(c, bitras_core::command::RenderCommand::DrawSvg { .. })),
            "expected a DrawSvg command"
        );

        let mut backend = SoftwareBackend::new(10, 10).expect("backend");
        backend.begin_frame();
        backend.execute(&cmds);
        let (w, h, px) = backend.pixels();
        assert_eq!((w, h), (10, 10));
        let at = |x: u32, y: u32| -> [u8; 4] {
            let i = ((y * w + x) * 4) as usize;
            [px[i], px[i + 1], px[i + 2], px[i + 3]]
        };
        assert_eq!(at(5, 5), [255, 0, 0, 255]);
    }

    #[test]
    fn test_measure_svg_fallback_defaults() {
        let r = BitrasRenderer::new();
        let handle = svg::Handle::from_memory(b"not an svg".to_vec());
        assert_eq!(r.measure_svg(&handle), Size::new(100, 100));
    }

    /// B-007: a 2MiB document (between the old 1MiB cache cap and the 4MiB
    /// parser cap) must be cached after the first measure; the old cap
    /// refused it and re-parsed on every frame.
    #[test]
    fn test_two_mib_svg_is_cached_not_reparsed() {
        let _guard = lock_cache_identity();
        let mut source = String::with_capacity(2 * 1024 * 1024 + 128);
        source.push_str(
            r#"<svg xmlns="http://www.w3.org/2000/svg" width="10" height="10" viewBox="0 0 10 10">"#,
        );
        let rect = r#"<rect x="0" y="0" width="1" height="1"/>"#;
        while source.len() < 2 * 1024 * 1024 {
            source.push_str(rect);
        }
        source.push_str("</svg>");
        assert!(source.len() <= bitras_core::svg::MAX_SVG_BYTES);

        let handle = svg::Handle::from_memory(source.into_bytes());
        let renderer = BitrasRenderer::new();
        assert_eq!(renderer.measure_svg(&handle), Size::new(10, 10));

        let first = cached_svg(handle.id()).expect("2MiB document must be cached");
        assert_eq!(renderer.measure_svg(&handle), Size::new(10, 10));
        let second = cached_svg(handle.id()).expect("document must stay cached");
        assert!(
            Arc::ptr_eq(&first.1, &second.1),
            "second measure must hit the cached document, not re-parse"
        );
    }

    fn temp_svg(name: &str, source: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("bitras-svg-{}-{name}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("temp svg dir");
        let path = dir.join("icon.svg");
        std::fs::write(&path, source).expect("write temp svg");
        path
    }

    /// B-002: an application-supplied file path is read (bounded) instead of
    /// silently measuring 100x100 and drawing nothing.
    #[test]
    fn test_path_handle_reads_app_file() {
        let path = temp_svg("read", RED_SVG);
        let handle = svg::Handle::from_path(&path);

        let r = BitrasRenderer::new();
        assert_eq!(r.measure_svg(&handle), Size::new(10, 10));

        let mut r = BitrasRenderer::new();
        r.draw_svg(
            svg::Svg::new(handle),
            Rectangle {
                x: 0.0,
                y: 0.0,
                width: 10.0,
                height: 10.0,
            },
            Rectangle {
                x: 0.0,
                y: 0.0,
                width: 10.0,
                height: 10.0,
            },
        );
        let cmds = bitras_core::render_graph::build(r.scene());
        assert!(
            cmds.iter()
                .any(|c| matches!(c, bitras_core::command::RenderCommand::DrawSvg { .. })),
            "file-backed SVG must emit DrawSvg"
        );
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn test_missing_path_handle_degrades() {
        let r = BitrasRenderer::new();
        let handle = svg::Handle::from_path("/tmp/does-not-exist-bitras.svg");
        assert_eq!(r.measure_svg(&handle), Size::new(100, 100));

        let mut r = BitrasRenderer::new();
        r.draw_svg(
            svg::Svg::new(handle),
            Rectangle {
                x: 0.0,
                y: 0.0,
                width: 10.0,
                height: 10.0,
            },
            Rectangle {
                x: 0.0,
                y: 0.0,
                width: 10.0,
                height: 10.0,
            },
        );
        let cmds = bitras_core::render_graph::build(r.scene());
        assert!(
            !cmds
                .iter()
                .any(|c| matches!(c, bitras_core::command::RenderCommand::DrawSvg { .. })),
            "missing path must not emit DrawSvg"
        );
    }

    #[test]
    fn test_non_utf8_bytes_rejected() {
        let r = BitrasRenderer::new();
        let handle = svg::Handle::from_memory(vec![0xFF, 0xFE, 0x3C, 0x00]);
        assert_eq!(r.measure_svg(&handle), Size::new(100, 100));

        let mut r = BitrasRenderer::new();
        r.draw_svg(
            svg::Svg::new(handle),
            Rectangle {
                x: 0.0,
                y: 0.0,
                width: 10.0,
                height: 10.0,
            },
            Rectangle {
                x: 0.0,
                y: 0.0,
                width: 10.0,
                height: 10.0,
            },
        );
        let cmds = bitras_core::render_graph::build(r.scene());
        assert!(
            !cmds
                .iter()
                .any(|c| matches!(c, bitras_core::command::RenderCommand::DrawSvg { .. })),
            "non-UTF8 bytes must not emit DrawSvg"
        );
    }

    #[test]
    fn test_huge_dimensions_rejected() {
        let src = RED_SVG
            .replace("width=\"10\"", "width=\"1e20\"")
            .replace("height=\"10\"", "height=\"1e20\"");
        let r = BitrasRenderer::new();
        let handle = svg::Handle::from_memory(src.into_bytes());
        assert_eq!(r.measure_svg(&handle), Size::new(100, 100));
    }

    #[test]
    fn test_opacity_clamped_to_unit_range() {
        let mut r = BitrasRenderer::new();
        let bounds = Rectangle {
            x: 0.0,
            y: 0.0,
            width: 10.0,
            height: 10.0,
        };
        r.draw_svg(
            svg::Svg {
                handle: svg::Handle::from_memory(RED_SVG.as_bytes().to_vec()),
                color: None,
                rotation: iced_core::Radians(0.0),
                opacity: 5.0,
            },
            bounds,
            bounds,
        );
        assert_eq!(r.scene.nodes.len(), 1);
        assert_eq!(r.scene.nodes[0].opacity, 1.0);

        let mut r = BitrasRenderer::new();
        r.draw_svg(
            svg::Svg {
                handle: svg::Handle::from_memory(RED_SVG.as_bytes().to_vec()),
                color: None,
                rotation: iced_core::Radians(0.0),
                opacity: -1.0,
            },
            bounds,
            bounds,
        );
        assert_eq!(r.scene.nodes[0].opacity, 0.0);
    }

    #[test]
    #[cfg(feature = "software")]
    fn test_svg_half_opacity_blends() {
        let mut r = BitrasRenderer::new();
        let bounds = Rectangle {
            x: 0.0,
            y: 0.0,
            width: 10.0,
            height: 10.0,
        };
        r.draw_svg(
            svg::Svg {
                handle: svg::Handle::from_memory(RED_SVG.as_bytes().to_vec()),
                color: None,
                rotation: iced_core::Radians(0.0),
                opacity: 0.5,
            },
            bounds,
            bounds,
        );

        let cmds = bitras_core::render_graph::build(r.scene());
        let mut backend = SoftwareBackend::new(10, 10).expect("backend");
        backend.begin_frame();
        backend.execute(&cmds);
        let (w, h, px) = backend.pixels();
        assert_eq!((w, h), (10, 10));
        let i = (5 * w + 5) as usize * 4;
        let (r, g, b, a) = (px[i], px[i + 1], px[i + 2], px[i + 3]);
        assert!(a > 0 && a < 255, "half opacity must blend");
        assert_eq!((r, g, b), (a, 0, 0));
    }

    /// D6: `draw_svg` must honour iced's per-draw `clip_bounds`, not only
    /// the active layer clip.
    #[test]
    fn test_draw_svg_uses_per_draw_clip_bounds() {
        use iced_core::Renderer as _;
        let mut r = BitrasRenderer::new();
        let bounds = Rectangle {
            x: 0.0,
            y: 0.0,
            width: 10.0,
            height: 10.0,
        };
        r.start_layer(Rectangle {
            x: 0.0,
            y: 0.0,
            width: 100.0,
            height: 100.0,
        });
        r.draw_svg(
            svg::Svg::new(svg::Handle::from_memory(RED_SVG.as_bytes().to_vec())),
            bounds,
            Rectangle {
                x: 2.0,
                y: 3.0,
                width: 4.0,
                height: 5.0,
            },
        );
        let node = r.scene.nodes.last().expect("svg node");
        assert_eq!(node.clip, Some(BitrasRect::new(2.0, 3.0, 4.0, 5.0)));
    }

    #[test]
    fn test_color_rotation_passthrough() {
        let mut r = BitrasRenderer::new();
        let bounds = Rectangle {
            x: 0.0,
            y: 0.0,
            width: 10.0,
            height: 10.0,
        };
        r.draw_svg(
            svg::Svg {
                handle: svg::Handle::from_memory(RED_SVG.as_bytes().to_vec()),
                color: Some(iced_core::Color::from_rgb(0.0, 0.0, 1.0)),
                rotation: iced_core::Radians(1.0),
                opacity: 1.0,
            },
            bounds,
            bounds,
        );
        assert_eq!(r.scene.nodes.len(), 1);
        match &r.scene.nodes[0].kind {
            NodeKind::Svg(node) => {
                if cfg!(feature = "svg-color-rotation") {
                    assert_eq!(
                        node.color,
                        Some(bitras_core::color::Color::rgba(0.0, 0.0, 1.0, 1.0))
                    );
                    assert_eq!(node.rotation, 1.0);
                } else {
                    assert_eq!(node.color, None);
                    assert_eq!(node.rotation, 0.0);
                }
            }
            _ => panic!("expected Svg node"),
        }
    }

    #[test]
    fn test_non_finite_rotation_neutralized() {
        let mut r = BitrasRenderer::new();
        let bounds = Rectangle {
            x: 0.0,
            y: 0.0,
            width: 10.0,
            height: 10.0,
        };
        r.draw_svg(
            svg::Svg {
                handle: svg::Handle::from_memory(RED_SVG.as_bytes().to_vec()),
                color: None,
                rotation: iced_core::Radians(f32::NAN),
                opacity: 1.0,
            },
            bounds,
            bounds,
        );
        match &r.scene.nodes[0].kind {
            NodeKind::Svg(node) => assert_eq!(node.rotation, 0.0),
            _ => panic!("expected Svg node"),
        }
    }

    #[cfg(feature = "svg-gzip")]
    fn gzip_bytes(data: &[u8]) -> Vec<u8> {
        use std::io::Write;
        let mut encoder = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
        encoder.write_all(data).expect("encode");
        encoder.finish().expect("finish")
    }

    #[cfg(feature = "svg-gzip")]
    #[test]
    fn test_gzip_roundtrip() {
        let gz = gzip_bytes(RED_SVG.as_bytes());
        let r = BitrasRenderer::new();
        let handle = svg::Handle::from_memory(gz);
        assert_eq!(r.measure_svg(&handle), Size::new(10, 10));

        let mut r = BitrasRenderer::new();
        r.draw_svg(
            svg::Svg::new(handle),
            Rectangle {
                x: 0.0,
                y: 0.0,
                width: 10.0,
                height: 10.0,
            },
            Rectangle {
                x: 0.0,
                y: 0.0,
                width: 10.0,
                height: 10.0,
            },
        );
        let cmds = bitras_core::render_graph::build(r.scene());
        assert!(
            cmds.iter()
                .any(|c| matches!(c, bitras_core::command::RenderCommand::DrawSvg { .. })),
            "gzip svg must draw"
        );
    }

    #[cfg(feature = "svg-gzip")]
    #[test]
    fn test_gzip_output_cap_rejects_bomb() {
        let big = vec![0u8; 2 * 1024 * 1024];
        let gz = gzip_bytes(&big);
        assert!(gz.len() < 1024 * 1024, "test setup: must compress small");
        let r = BitrasRenderer::new();
        let handle = svg::Handle::from_memory(gz);
        assert_eq!(r.measure_svg(&handle), Size::new(100, 100));
    }

    #[cfg(feature = "svg-gzip")]
    #[test]
    fn test_gzip_input_cap_and_truncation_rejected() {
        let mut oversized = vec![0x1Fu8, 0x8B];
        oversized.resize(bitras_core::svg::MAX_SVG_BYTES + 3, 0);
        assert!(decompress_gzip(&oversized).is_none());

        let truncated = &gzip_bytes(RED_SVG.as_bytes())[..10];
        assert!(decompress_gzip(truncated).is_none());

        let r = BitrasRenderer::new();
        let handle = svg::Handle::from_memory(truncated.to_vec());
        assert_eq!(r.measure_svg(&handle), Size::new(100, 100));
    }

    #[cfg(feature = "svg-gzip")]
    #[test]
    fn test_gzip_multi_member_rejected() {
        let mut two = gzip_bytes(RED_SVG.as_bytes());
        two.extend_from_slice(&gzip_bytes(RED_SVG.as_bytes()));
        assert!(decompress_gzip(&two).is_none());
    }

    #[test]
    #[cfg(feature = "software")]
    fn test_svg_24px_scales_without_artifacts() {
        const ICON_24: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24"><rect x="0" y="0" width="24" height="24" fill="red"/></svg>"#;
        fn opaque_pixels(size: u32) -> usize {
            let mut r = BitrasRenderer::new();
            let handle = svg::Handle::from_memory(ICON_24.as_bytes().to_vec());
            assert_eq!(r.measure_svg(&handle), Size::new(24, 24));
            let side = size as f32;
            r.draw_svg(
                svg::Svg::new(handle),
                Rectangle {
                    x: 0.0,
                    y: 0.0,
                    width: side,
                    height: side,
                },
                Rectangle {
                    x: 0.0,
                    y: 0.0,
                    width: side,
                    height: side,
                },
            );
            let cmds = bitras_core::render_graph::build(r.scene());
            let mut backend = SoftwareBackend::new(size, size).expect("backend");
            backend.begin_frame();
            backend.execute(&cmds);
            let (_, _, px) = backend.pixels();
            px.as_chunks::<4>().0.iter().filter(|p| p[3] == 255).count()
        }
        assert_eq!(opaque_pixels(24), 24 * 24);
        assert_eq!(opaque_pixels(12), 12 * 12);
    }

    #[test]
    fn test_measure_after_draw_consistent() {
        let mut r = BitrasRenderer::new();
        let handle = svg::Handle::from_memory(RED_SVG.as_bytes().to_vec());
        r.draw_svg(
            svg::Svg::new(handle.clone()),
            Rectangle {
                x: 0.0,
                y: 0.0,
                width: 10.0,
                height: 10.0,
            },
            Rectangle {
                x: 0.0,
                y: 0.0,
                width: 10.0,
                height: 10.0,
            },
        );
        assert_eq!(r.measure_svg(&handle), Size::new(10, 10));
    }

    /// D15: the cache and every frame's `DrawSvg` command share one
    /// `Arc<SvgDocument>` instead of deep-cloning the document per frame.
    #[test]
    fn test_cached_svg_shares_document_across_frames() {
        let _guard = lock_cache_identity();
        let mut r = BitrasRenderer::new();
        let handle = svg::Handle::from_memory(RED_SVG.as_bytes().to_vec());
        let bounds = Rectangle {
            x: 0.0,
            y: 0.0,
            width: 10.0,
            height: 10.0,
        };
        r.draw_svg(svg::Svg::new(handle.clone()), bounds, bounds);
        let cached = match &r.scene.nodes[0].kind {
            NodeKind::Svg(node) => Arc::clone(&node.document),
            _ => panic!("expected Svg node"),
        };

        // A second draw with the same handle must reuse the cached Arc.
        r.draw_svg(svg::Svg::new(handle), bounds, bounds);
        match &r.scene.nodes[1].kind {
            NodeKind::Svg(node) => assert!(
                Arc::ptr_eq(&cached, &node.document),
                "cache must not deep-clone a parsed document per draw"
            ),
            _ => panic!("expected Svg node"),
        }

        let cmds = bitras_core::render_graph::build(r.scene());
        let docs: Vec<_> = cmds
            .iter()
            .filter_map(|c| match c {
                bitras_core::command::RenderCommand::DrawSvg { document, .. } => {
                    Some(Arc::clone(document))
                }
                _ => None,
            })
            .collect();
        assert_eq!(docs.len(), 2);
        assert!(
            Arc::ptr_eq(&cached, &docs[0]) && Arc::ptr_eq(&docs[0], &docs[1]),
            "nodes and commands must all share the cached document"
        );
    }
}
