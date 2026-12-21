//! Tests extracted from the parent module file (WP-19
//! pure move, no behavior change).

use super::*;

/// D12: when a group holding a gradient is dissolved, its transform must
/// survive for BOTH the extracted gradient geometry and the solid shapes
/// left in the chunk. Before the fix the group vanished from the tree and
/// the chunk shapes landed at the origin.
/// D18: a gradient shape keeps its `fill-rule`; the gradient is clipped
/// with the same rule the solid fill would use.
#[cfg(feature = "svg-gradient")]
#[test]
fn test_gradient_shape_keeps_evenodd_fill_rule() {
    let mut doc = SvgDocument::parse(
        r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 20 20">
            <defs>
                <linearGradient id="g">
                    <stop offset="0" stop-color="#ff0000"/>
                    <stop offset="1" stop-color="#0000ff"/>
                </linearGradient>
            </defs>
            <path d="M0 0 H20 V20 H0 Z M5 5 H15 V15 H5 Z"
                  fill="url(#g)" fill-rule="evenodd"/>
        </svg>"##,
    )
    .unwrap();

    let mut commands = Vec::new();
    assert!(expand_svg_gradients(
        &mut doc,
        &Rect::new(0.0, 0.0, 20.0, 20.0),
        0.0,
        None,
        None,
        &mut commands,
    ));

    let rule = commands
        .iter()
        .find_map(|c| match c {
            RenderCommand::SetClipPath { rule, .. } => Some(*rule),
            _ => None,
        })
        .expect("gradient clip path");
    assert_eq!(rule, crate::scene::ClipRule::EvenOdd);
}

/// Gradient strokes paint the gradient clipped to the stroke
/// outline (tiny-skia pattern), not the solid fallback colour.
#[cfg(feature = "svg-gradient")]
#[test]
fn test_gradient_stroke_clips_to_stroke_outline() {
    let mut doc = SvgDocument::parse(
        r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 60 40">
            <defs>
                <linearGradient id="g">
                    <stop offset="0" stop-color="#ff0000"/>
                    <stop offset="1" stop-color="#0000ff"/>
                </linearGradient>
            </defs>
            <rect x="10" y="10" width="40" height="20" fill="none" stroke="url(#g)" stroke-width="4"/>
        </svg>"##,
    )
    .unwrap();
    assert!(
        document_needs_split(&doc),
        "stroke gradient needs the splitter"
    );

    let mut commands = Vec::new();
    assert!(expand_svg_gradients(
        &mut doc,
        &Rect::new(0.0, 0.0, 60.0, 40.0),
        0.0,
        None,
        None,
        &mut commands,
    ));
    assert!(
        !commands
            .iter()
            .any(|c| matches!(c, RenderCommand::StrokePath { .. })),
        "no solid-stroke fallback command: {commands:?}"
    );
    let gradient = commands.iter().find_map(|c| match c {
        RenderCommand::FillGradient { gradient, .. } => Some(gradient),
        _ => None,
    });
    let gradient = gradient.expect("gradient stroke FillGradient command");
    let stops = gradient.stops();
    assert_eq!(
        stops.first().map(|s| s.color),
        Some(Color::rgba(1.0, 0.0, 0.0, 1.0))
    );
    assert_eq!(
        stops.last().map(|s| s.color),
        Some(Color::rgba(0.0, 0.0, 1.0, 1.0))
    );
    // The clip is the stroke outline (expanded by half the
    // 4px stroke on every side), not the rect itself.
    let clip_bb = commands.iter().find_map(|c| match c {
        RenderCommand::SetClipPath { path, .. } => path.bounding_box(),
        _ => None,
    });
    let clip_bb = clip_bb.expect("stroke outline clip");
    assert!(
        (clip_bb.x - 8.0).abs() < 0.01 && (clip_bb.width - 44.0).abs() < 0.01,
        "outline bbox expanded by half stroke: {clip_bb:?}"
    );
}

/// F-079: identical cached expansions replay without re-splitting;
/// different rects and tinted expansions miss.
#[test]
fn test_expand_svg_cached_hit_and_miss() {
    let doc = std::sync::Arc::new(SvgDocument::parse(
        r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 60 40">
            <defs><linearGradient id="g"><stop offset="0" stop-color="#ff0000"/><stop offset="1" stop-color="#0000ff"/></linearGradient></defs>
            <rect x="0" y="0" width="60" height="40" fill="url(#g)"/>
        </svg>"##,
    )
    .unwrap());
    assert!(document_needs_split(&doc));
    let rect = Rect::new(0.0, 0.0, 60.0, 40.0);

    let hits0 = svg_split_cache_hits();
    let mut first = Vec::new();
    assert!(expand_svg_cached(&doc, &rect, 0.0, None, None, &mut first));
    assert!(!first.is_empty());
    let mut second = Vec::new();
    assert!(expand_svg_cached(&doc, &rect, 0.0, None, None, &mut second));
    assert_eq!(first, second, "cached replay is identical");
    assert_eq!(svg_split_cache_hits(), hits0 + 1, "second expansion hits");

    // Different rect misses (and re-splits).
    let hits1 = svg_split_cache_hits();
    let mut third = Vec::new();
    assert!(expand_svg_cached(
        &doc,
        &Rect::new(0.0, 0.0, 30.0, 40.0),
        0.0,
        None,
        None,
        &mut third,
    ));
    assert_eq!(svg_split_cache_hits(), hits1, "different rect must miss");

    // Tinted expansions bypass the cache entirely.
    let mut fourth = Vec::new();
    assert!(expand_svg_cached(
        &doc,
        &rect,
        0.0,
        Some(crate::color::Color::rgba(0.0, 1.0, 0.0, 1.0)),
        None,
        &mut fourth,
    ));
    assert_eq!(svg_split_cache_hits(), hits1, "tinted expansion must miss");
}

/// B-014: overflowing the 16-entry thread-local split cache evicts the
/// oldest document instead of flushing every cached expansion; a hit
/// refreshes the entry so it survives the next insertion.
#[test]
fn test_svg_split_cache_evicts_oldest_not_whole_map() {
    SVG_SPLIT_CACHE.with(|c| c.borrow_mut().clear());
    let doc = std::sync::Arc::new(
        SvgDocument::parse(
            r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 100 40">
                <defs><linearGradient id="g"><stop offset="0" stop-color="#ff0000"/><stop offset="1" stop-color="#0000ff"/></linearGradient></defs>
                <rect x="0" y="0" width="100" height="40" fill="url(#g)"/>
            </svg>"##,
        )
        .unwrap(),
    );
    let rect = |i: usize| Rect::new(0.0, 0.0, 60.0 + i as f32, 40.0);
    for i in 0..16 {
        let mut out = Vec::new();
        assert!(expand_svg_cached(&doc, &rect(i), 0.0, None, None, &mut out));
    }
    assert_eq!(SVG_SPLIT_CACHE.with(|c| c.borrow().len()), 16);

    // Touch the oldest entry, then insert a 17th: the untouched oldest
    // (rect 1) must be the single victim, not the whole map.
    let hits = svg_split_cache_hits();
    let mut refreshed = Vec::new();
    assert!(expand_svg_cached(
        &doc,
        &rect(0),
        0.0,
        None,
        None,
        &mut refreshed,
    ));
    assert_eq!(svg_split_cache_hits(), hits + 1, "entry 0 is cached");

    let mut seventeenth = Vec::new();
    assert!(expand_svg_cached(
        &doc,
        &rect(16),
        0.0,
        None,
        None,
        &mut seventeenth,
    ));
    assert_eq!(
        SVG_SPLIT_CACHE.with(|c| c.borrow().len()),
        16,
        "cache stays bounded"
    );

    let hits = svg_split_cache_hits();
    let mut again = Vec::new();
    assert!(expand_svg_cached(
        &doc,
        &rect(0),
        0.0,
        None,
        None,
        &mut again
    ));
    assert_eq!(
        svg_split_cache_hits(),
        hits + 1,
        "refreshed entry survived eviction"
    );

    let mut evicted = Vec::new();
    assert!(expand_svg_cached(
        &doc,
        &rect(1),
        0.0,
        None,
        None,
        &mut evicted,
    ));
    assert_eq!(
        svg_split_cache_hits(),
        hits + 1,
        "only the oldest entry was evicted"
    );
}

#[test]
fn test_clipped_shape_emits_bracketed_clip_commands() {
    // F-022: a clip-carrying solid shape (no gradient anywhere) still
    // splits: SetClipPath(mapped left-half clip) -> DrawSvg -> Reset.
    let mut doc = SvgDocument::parse(
        r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 60 40">
            <defs><clipPath id="c"><rect x="0" y="0" width="30" height="40"/></clipPath></defs>
            <rect x="0" y="0" width="60" height="40" fill="#ff0000" clip-path="url(#c)"/>
        </svg>"##,
    )
    .unwrap();
    assert!(document_needs_split(&doc));

    let mut commands = Vec::new();
    assert!(expand_svg_gradients(
        &mut doc,
        &Rect::new(0.0, 0.0, 60.0, 40.0),
        0.0,
        None,
        None,
        &mut commands,
    ));
    let kinds: Vec<&str> = commands
        .iter()
        .map(|c| match c {
            RenderCommand::SetClipPath { .. } => "set",
            RenderCommand::DrawSvg { .. } => "draw",
            RenderCommand::ResetClipPath => "reset",
            _ => "other",
        })
        .collect();
    assert_eq!(kinds, ["set", "draw", "reset"]);
    let RenderCommand::SetClipPath { path, .. } = &commands[0] else {
        panic!("first command must be the clip");
    };
    let bb = path.bounding_box().expect("mapped clip bounds");
    assert_eq!(
        (bb.x, bb.y, bb.width, bb.height),
        (0.0, 0.0, 30.0, 40.0),
        "clip maps into destination space"
    );
}

#[cfg(feature = "svg-gradient")]
#[test]
fn test_nested_group_clips_restore_full_stack_after_reset() {
    let mut doc = SvgDocument::parse(
        r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 60 60">
            <defs>
                <clipPath id="a"><rect x="0" y="0" width="50" height="50"/></clipPath>
                <clipPath id="b"><rect x="10" y="10" width="40" height="40"/></clipPath>
                <linearGradient id="g">
                    <stop offset="0" stop-color="#ff0000"/>
                    <stop offset="1" stop-color="#0000ff"/>
                </linearGradient>
            </defs>
            <g clip-path="url(#a)">
                <g clip-path="url(#b)">
                    <rect x="20" y="20" width="20" height="20" fill="url(#g)"/>
                </g>
            </g>
        </svg>"##,
    )
    .unwrap();
    assert!(document_needs_split(&doc));
    let mut commands = Vec::new();
    assert!(expand_svg_gradients(
        &mut doc,
        &Rect::new(0.0, 0.0, 60.0, 60.0),
        0.0,
        None,
        None,
        &mut commands,
    ));
    let kinds: Vec<&str> = commands
        .iter()
        .map(|c| match c {
            RenderCommand::SetClipPath { .. } => "set",
            RenderCommand::FillGradient { .. } => "fill",
            RenderCommand::ResetClipPath => "reset",
            other => panic!("unexpected command {other:?}"),
        })
        .collect();
    assert_eq!(
        kinds,
        ["set", "set", "set", "fill", "reset", "set", "set", "reset", "set", "reset"],
        "nested group clips must be replayed after each reset"
    );
    let widths: Vec<f32> = commands
        .iter()
        .filter_map(|c| match c {
            RenderCommand::SetClipPath { path, .. } => path.bounding_box().map(|bb| bb.width),
            _ => None,
        })
        .collect();
    assert_eq!(
        widths,
        vec![50.0, 40.0, 20.0, 50.0, 40.0, 50.0],
        "outer and inner group clips both restored in order"
    );
}

#[test]
fn test_decoded_image_emits_fitted_draw_image() {
    // F-023: decoded <image> splits into DrawImage fitted (meet,
    // centred) inside the mapped element rect: 2x2 intrinsic in a
    // 40x20 viewport -> scale 10, 20x20 centred horizontally.
    let id = crate::image_store::register_image(2, 2, vec![255u8; 16]).expect("valid test image");
    let handle = crate::resources::handle::ImageHandle::new(id);
    let mut doc = SvgDocument::parse(
        r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 40 20"><image href="data:image/png;base64,AAAA" width="40" height="20"/></svg>"##,
    )
    .unwrap();
    doc.resolve_images(|_, _| Some(handle));
    assert!(document_needs_split(&doc));

    let mut commands = Vec::new();
    let split = expand_svg_gradients(
        &mut doc,
        &Rect::new(0.0, 0.0, 40.0, 20.0),
        0.0,
        None,
        None,
        &mut commands,
    );
    crate::image_store::unregister_image(id);
    assert!(split);
    let RenderCommand::DrawImage {
        rect,
        handle: h,
        opacity,
        ..
    } = &commands[0]
    else {
        panic!("expected DrawImage, got {:?}", commands[0]);
    };
    assert_eq!(*h, handle);
    assert_eq!(*opacity, 1.0);
    assert_eq!(
        (rect.x, rect.y, rect.width, rect.height),
        (10.0, 0.0, 20.0, 20.0),
        "meet fit centres the square intrinsic image"
    );
}

#[test]
fn test_pattern_shape_emits_tiled_cells_inside_clip() {
    // F-025: 60x40 shape, 20x20 userSpace tile -> 3x2 = 6 cells,
    // bracketed by the shape clip like a gradient fill.
    let mut doc = SvgDocument::parse(
        r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 60 40">
            <defs><pattern id="p" width="20" height="20" patternUnits="userSpaceOnUse"><rect width="10" height="10" fill="#ff0000"/></pattern></defs>
            <rect x="0" y="0" width="60" height="40" fill="url(#p)"/>
        </svg>"##,
    )
    .unwrap();
    assert!(document_needs_split(&doc));

    let mut commands = Vec::new();
    assert!(expand_svg_gradients(
        &mut doc,
        &Rect::new(0.0, 0.0, 60.0, 40.0),
        0.0,
        None,
        None,
        &mut commands,
    ));
    let kinds: Vec<&str> = commands
        .iter()
        .map(|c| match c {
            RenderCommand::SetClipPath { .. } => "set",
            RenderCommand::DrawSvg { .. } => "draw",
            RenderCommand::ResetClipPath => "reset",
            _ => "other",
        })
        .collect();
    assert_eq!(kinds, ["set", "draw", "reset"]);
    let RenderCommand::DrawSvg { document, .. } = &commands[1] else {
        panic!("expected the cells DrawSvg");
    };
    let SvgElement::Group(wrap) = &document.elements[0] else {
        panic!("expected the opacity wrap group");
    };
    assert_eq!(wrap.children.len(), 6, "3x2 tile cells over the shape");
}

#[test]
fn test_opacity_group_emits_isolated_layer() {
    // F-032: a translucent group dissolves into PushLayer/PopLayer
    // even without any gradient/clip content.
    let mut doc = SvgDocument::parse(
        r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 60 20"><g opacity="0.5"><rect x="0" y="0" width="30" height="20" fill="#ff0000"/><rect x="15" y="0" width="30" height="20" fill="#ff0000"/></g></svg>"##,
    )
    .unwrap();
    assert!(document_needs_split(&doc));
    let mut commands = Vec::new();
    assert!(expand_svg_gradients(
        &mut doc,
        &Rect::new(0.0, 0.0, 60.0, 20.0),
        0.0,
        None,
        None,
        &mut commands,
    ));
    let idx_push = commands
        .iter()
        .position(|c| matches!(c, RenderCommand::PushLayer { opacity, .. } if *opacity == 0.5))
        .expect("PushLayer with group opacity");
    let idx_pop = commands
        .iter()
        .position(|c| matches!(c, RenderCommand::PopLayer))
        .expect("PopLayer");
    assert!(idx_push < idx_pop, "layer brackets its content");
}

/// F-074: merge chains draw the shape twice -- filtered result
/// and plain source composited in merge order.
#[test]
fn test_merge_chain_double_draw_order() {
    // F-124: surface-aware classification -- the source is drawn
    // once into slot 15 (SRC); node surfaces compose by blits.
    let kinds = |svg: &str| -> Vec<String> {
        let mut doc = SvgDocument::parse(svg).unwrap();
        let mut commands = Vec::new();
        assert!(expand_svg_gradients(
            &mut doc,
            &Rect::new(0.0, 0.0, 60.0, 40.0),
            0.0,
            None,
            None,
            &mut commands,
        ));
        commands
            .iter()
            .filter_map(|c| match c {
                RenderCommand::PushLayer { .. } => Some("push".to_string()),
                RenderCommand::PopLayer => Some("pop".to_string()),
                RenderCommand::PushSurface { slot } => Some(format!("spush{slot}")),
                RenderCommand::PopSurface => Some("spop".to_string()),
                RenderCommand::DrawSurface { slot } => Some(format!("draw{slot}")),
                RenderCommand::DrawSvg { .. } => Some("src".to_string()),
                _ => None,
            })
            .collect()
    };
    let expect = |v: &[&str]| -> Vec<String> { v.iter().map(|s| s.to_string()).collect() };
    // source_on_top: merge blits offset surface (0) then source (15).
    let on_top = kinds(
        r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 60 40"><defs><filter id="m"><feOffset dx="10" dy="0" result="o"/><feMerge><feMergeNode in="o"/><feMergeNode in="SourceGraphic"/></feMerge></filter></defs><rect x="10" y="10" width="20" height="20" fill="#ff0000" filter="url(#m)"/></svg>"##,
    );
    assert_eq!(
        on_top,
        expect(&[
            "spush15", "src", "spop", "spush0", "push", "draw15", "pop", "spop", "spush1", "draw0",
            "draw15", "spop", "draw1",
        ]),
        "source over prev"
    );
    // prev on top: merge blits source (15) then offset surface (0).
    let prev_top = kinds(
        r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 60 40"><defs><filter id="m"><feOffset dx="10" dy="0" result="o"/><feMerge><feMergeNode in="SourceGraphic"/><feMergeNode in="o"/></feMerge></filter></defs><rect x="10" y="10" width="20" height="20" fill="#ff0000" filter="url(#m)"/></svg>"##,
    );
    assert_eq!(
        prev_top,
        expect(&[
            "spush15", "src", "spop", "spush0", "push", "draw15", "pop", "spop", "spush1",
            "draw15", "draw0", "spop", "draw1",
        ]),
        "prev over source"
    );
}

#[test]
fn test_mix_blend_group_emits_blend_layer() {
    // F-033: mix-blend-mode on a group brackets a PushLayer carrying
    // the blend mode even at full opacity.
    let mut doc = SvgDocument::parse(
        r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 60 20"><g mix-blend-mode="multiply"><rect x="0" y="0" width="30" height="20" fill="#0000ff"/></g></svg>"##,
    )
    .unwrap();
    let mut commands = Vec::new();
    assert!(expand_svg_gradients(
        &mut doc,
        &Rect::new(0.0, 0.0, 60.0, 20.0),
        0.0,
        None,
        None,
        &mut commands,
    ));
    assert!(
        commands.iter().any(|c| matches!(
            c,
            RenderCommand::PushLayer {
                rect: None,
                blend: crate::scene::BlendMode::Multiply,
                opacity: 1.0,
                ..
            }
        )),
        "expected a multiply PushLayer, got {commands:?}"
    );
    assert!(commands
        .iter()
        .any(|c| matches!(c, RenderCommand::PopLayer)));
}

#[test]
fn test_masked_shape_emits_layer_and_mask_brackets() {
    // F-034: masked shape -> PushLayer, element, PushMask, mask
    // content, PopMask, PopLayer (in that order).
    let mut doc = SvgDocument::parse(
        r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 60 20"><defs><mask id="m" maskUnits="userSpaceOnUse" x="0" y="0" width="30" height="20"><rect width="30" height="20" fill="#ffffff"/></mask></defs><rect x="0" y="0" width="60" height="20" fill="#ff0000" mask="url(#m)"/></svg>"##,
    )
    .unwrap();
    let mut commands = Vec::new();
    assert!(expand_svg_gradients(
        &mut doc,
        &Rect::new(0.0, 0.0, 60.0, 20.0),
        0.0,
        None,
        None,
        &mut commands,
    ));
    let kinds: Vec<&str> = commands
        .iter()
        .map(|c| match c {
            RenderCommand::PushLayer { .. } => "layer",
            RenderCommand::PushMask { .. } => "pushmask",
            RenderCommand::PopMask => "popmask",
            RenderCommand::PopLayer => "poplayer",
            RenderCommand::SetClipPath { .. } => "setclip",
            RenderCommand::DrawSvg { .. } => "draw",
            RenderCommand::ResetClipPath => "reset",
            _ => "other",
        })
        .collect();
    let pos = |k: &str| kinds.iter().position(|x| *x == k).expect(k);
    assert!(
        pos("layer") < pos("pushmask"),
        "layer opens first: {kinds:?}"
    );
    assert!(
        pos("pushmask") < pos("popmask"),
        "mask brackets content: {kinds:?}"
    );
    assert!(
        pos("popmask") < pos("poplayer"),
        "mask closes before layer: {kinds:?}"
    );
}

#[test]
fn test_turbulence_shape_emits_turbulence_layer() {
    // F-060: feTurbulence -> PushLayer turbulence (and a chained
    // blur+turbulence does NOT resolve: two layer prims).
    let mut doc = SvgDocument::parse(
        r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 60 40"><defs><filter id="t"><feTurbulence baseFrequency="0.05" numOctaves="2" seed="3"/></filter></defs><rect x="10" y="10" width="20" height="20" fill="#ff0000" filter="url(#t)"/></svg>"##,
    )
    .unwrap();
    let mut commands = Vec::new();
    assert!(expand_svg_gradients(
        &mut doc,
        &Rect::new(0.0, 0.0, 60.0, 40.0),
        0.0,
        None,
        None,
        &mut commands,
    ));
    assert!(
        commands.iter().any(|c| matches!(
            c,
            RenderCommand::PushLayer {
                rect: None,
                turbulence: Some(crate::scene::Turbulence {
                    seed: 3,
                    octaves: 2,
                    ..
                }),
                ..
            }
        )),
        "turbulence layer expected: {commands:?}"
    );
}

#[test]
fn test_chained_shape_emits_ordered_layers() {
    // F-066: blur+offset chain emits two nested PushLayers in
    // document order (blur outer after offset inner).
    let mut doc = SvgDocument::parse(
        r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 60 40"><defs><filter id="c"><feGaussianBlur stdDeviation="2"/><feOffset dx="3" dy="4"/></filter></defs><rect x="10" y="10" width="20" height="20" fill="#ff0000" filter="url(#c)"/></svg>"##,
    )
    .unwrap();
    let mut commands = Vec::new();
    assert!(expand_svg_gradients(
        &mut doc,
        &Rect::new(0.0, 0.0, 60.0, 40.0),
        0.0,
        None,
        None,
        &mut commands,
    ));
    let layers: Vec<_> = commands
        .iter()
        .filter_map(|c| match c {
            RenderCommand::PushLayer { blur, offset, .. } => Some((*blur, *offset)),
            _ => None,
        })
        .collect();
    assert_eq!(layers.len(), 2, "two nested chain layers: {commands:?}");
}

#[test]
fn test_convolved_group_emits_convolve_layer() {
    // F-055: feConvolveMatrix on a group -> PushLayer convolve.
    let mut doc = SvgDocument::parse(
        r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 60 40"><defs><filter id="c"><feConvolveMatrix order="3" kernelMatrix="0 -1 0 -1 4 -1 0 -1 0"/></filter></defs><g filter="url(#c)"><rect x="0" y="0" width="30" height="40" fill="#404040"/><rect x="30" y="0" width="30" height="40" fill="#c0c0c0"/></g></svg>"##,
    )
    .unwrap();
    let mut commands = Vec::new();
    assert!(expand_svg_gradients(
        &mut doc,
        &Rect::new(0.0, 0.0, 60.0, 40.0),
        0.0,
        None,
        None,
        &mut commands,
    ));
    assert!(
        commands.iter().any(|c| matches!(
            c,
            RenderCommand::PushLayer {
                rect: None,
                convolve: Some(crate::scene::Convolve { order: (3, 3), .. }),
                ..
            }
        )),
        "convolve layer expected: {commands:?}"
    );
}

#[test]
fn test_morphed_shape_emits_morphology_layer() {
    // F-054: feMorphology dilate radius 3 -> PushLayer morphology.
    let mut doc = SvgDocument::parse(
        r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 60 40"><defs><filter id="d"><feMorphology operator="dilate" radius="3"/></filter></defs><rect x="20" y="15" width="20" height="10" fill="#ff0000" filter="url(#d)"/></svg>"##,
    )
    .unwrap();
    let mut commands = Vec::new();
    assert!(expand_svg_gradients(
        &mut doc,
        &Rect::new(0.0, 0.0, 60.0, 40.0),
        0.0,
        None,
        None,
        &mut commands,
    ));
    assert!(
        commands.iter().any(|c| matches!(
            c,
            RenderCommand::PushLayer {
                rect: None,
                morphology: Some(crate::scene::Morphology {
                    op: crate::scene::MorphOp::Dilate,
                    radius: [3.0, 3.0]
                }),
                ..
            }
        )),
        "morphology layer expected: {commands:?}"
    );
    assert!(commands
        .iter()
        .any(|c| matches!(c, RenderCommand::PopLayer)));
}

#[test]
fn test_blurred_shape_emits_blur_layer() {
    // F-035: feGaussianBlur sigma 2 -> PushLayer blur 4.0 (sigma*2).
    let mut doc = SvgDocument::parse(
        r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 60 20"><defs><filter id="b"><feGaussianBlur stdDeviation="2"/></filter></defs><rect x="20" y="0" width="20" height="20" fill="#ff0000" filter="url(#b)"/></svg>"##,
    )
    .unwrap();
    let mut commands = Vec::new();
    assert!(expand_svg_gradients(
        &mut doc,
        &Rect::new(0.0, 0.0, 60.0, 20.0),
        0.0,
        None,
        None,
        &mut commands,
    ));
    assert!(
        commands
            .iter()
            .any(|c| matches!(c, RenderCommand::PushLayer { blur: 4.0, .. })),
        "expected blur PushLayer, got {commands:?}"
    );
}

#[test]
fn test_flood_shape_emits_region_fill_and_offset_layer() {
    // F-036: feFlood emits a FillRect over the default OBB region
    // (bbox expanded 10%); feOffset wraps in an offset PushLayer.
    let mut doc = SvgDocument::parse(
        r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 100 100"><defs><filter id="fl"><feFlood flood-color="#00ff00"/></filter><filter id="of"><feOffset dx="10" dy="5"/></filter></defs><rect x="20" y="20" width="20" height="20" fill="#ff0000" filter="url(#fl)"/><rect x="60" y="20" width="20" height="20" fill="#ff0000" filter="url(#of)"/></svg>"##,
    )
    .unwrap();
    let mut commands = Vec::new();
    assert!(expand_svg_gradients(
        &mut doc,
        &Rect::new(0.0, 0.0, 100.0, 100.0),
        0.0,
        None,
        None,
        &mut commands,
    ));
    let fill = commands.iter().find_map(|c| match c {
        RenderCommand::FillRect { rect, color, .. } => Some((*rect, *color)),
        _ => None,
    });
    let (rect, color) = fill.expect("flood FillRect");
    assert!(color.g > 0.95 && color.r < 0.05, "flood green: {color:?}");
    assert_eq!(
        (rect.x, rect.y, rect.width, rect.height),
        (18.0, 18.0, 24.0, 24.0),
        "default OBB region expands the 20x20 bbox by 10% per side"
    );
    assert!(
        commands.iter().any(|c| matches!(
            c,
            RenderCommand::PushLayer {
                rect: None,
                offset: [10.0, 5.0],
                ..
            }
        )),
        "offset layer expected, got {commands:?}"
    );
}

#[cfg(feature = "svg-gradient")]
#[test]
fn test_dissolved_group_transform_survives_chunk_and_gradient() {
    let mut doc = SvgDocument::parse(
        r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 100 100">
            <defs>
                <linearGradient id="g">
                    <stop offset="0" stop-color="#ff0000"/>
                    <stop offset="1" stop-color="#0000ff"/>
                </linearGradient>
            </defs>
            <g transform="translate(60 60)">
                <rect x="0" y="0" width="20" height="20" fill="url(#g)"/>
                <rect x="0" y="40" width="20" height="20" fill="#00ff00"/>
            </g>
        </svg>"##,
    )
    .unwrap();

    let mut commands = Vec::new();
    assert!(expand_svg_gradients(
        &mut doc,
        &Rect::new(0.0, 0.0, 100.0, 100.0),
        0.0,
        None,
        None,
        &mut commands,
    ));

    // The solid sibling stays in a DrawSvg chunk; its baked transform must
    // still place it at +60,+60.
    let chunk_shape = commands
        .iter()
        .find_map(|c| match c {
            RenderCommand::DrawSvg { document, .. } => {
                document.elements.iter().find_map(|e| match e {
                    SvgElement::Shape(s) => Some(s),
                    _ => None,
                })
            }
            _ => None,
        })
        .expect("solid chunk shape");
    let t = chunk_shape.transform.expect("baked group transform");
    assert_eq!(t.apply(0.0, 40.0), (60.0, 100.0));

    // The extracted gradient clip path is in destination space already.
    let clip_first = commands
        .iter()
        .find_map(|c| match c {
            RenderCommand::SetClipPath { path, .. } => path.commands.first().copied(),
            _ => None,
        })
        .expect("gradient clip path");
    assert_eq!(clip_first, PathCommand::MoveTo(60.0, 60.0));

    // ...and its gradient endpoints follow the same transform.
    let gradient = commands
        .iter()
        .find_map(|c| match c {
            RenderCommand::FillGradient { gradient, .. } => Some(gradient.clone()),
            _ => None,
        })
        .expect("gradient fill");
    match gradient {
        crate::color::Gradient::Linear(l) => {
            assert_eq!(l.start, (60.0, 60.0));
            assert_eq!(l.end, (80.0, 60.0));
        }
        other => panic!("expected linear gradient, got {other:?}"),
    }
}

/// D12: the gradient-split path must use the same `xMidYMid meet` mapping
/// as `fit_to_rect`; the old per-axis scale stretched a 2:1 viewBox to a
/// square destination instead of letterboxing it.
#[cfg(feature = "svg-gradient")]
#[test]
fn test_split_preserves_aspect_ratio_letterbox() {
    let mut doc = SvgDocument::parse(
        r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 100 50">
            <defs>
                <linearGradient id="g">
                    <stop offset="0" stop-color="#ff0000"/>
                    <stop offset="1" stop-color="#0000ff"/>
                </linearGradient>
            </defs>
            <rect x="0" y="0" width="100" height="50" fill="url(#g)"/>
        </svg>"##,
    )
    .unwrap();

    let mut commands = Vec::new();
    assert!(expand_svg_gradients(
        &mut doc,
        &Rect::new(0.0, 0.0, 100.0, 100.0),
        0.0,
        None,
        None,
        &mut commands,
    ));

    let clip_first = commands
        .iter()
        .find_map(|c| match c {
            RenderCommand::SetClipPath { path, .. } => path.commands.first().copied(),
            _ => None,
        })
        .expect("gradient clip path");
    assert_eq!(
        clip_first,
        PathCommand::MoveTo(0.0, 25.0),
        "2:1 viewBox must letterbox inside a square destination"
    );

    let gradient = commands
        .iter()
        .find_map(|c| match c {
            RenderCommand::FillGradient { gradient, .. } => Some(gradient.clone()),
            _ => None,
        })
        .expect("gradient fill");
    match gradient {
        crate::color::Gradient::Linear(l) => {
            assert_eq!(l.start, (0.0, 25.0));
            assert_eq!(l.end, (100.0, 25.0));
        }
        other => panic!("expected linear gradient, got {other:?}"),
    }
}

/// D18: `preserveAspectRatio="none"` feeds distinct x/y scales into the
/// gradient mapping instead of the uniform meet scale.
#[cfg(feature = "svg-gradient")]
#[test]
fn test_split_preserve_aspect_none_stretches_gradient() {
    let mut doc = SvgDocument::parse(
        r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 100 50"
                  preserveAspectRatio="none">
            <defs>
                <linearGradient id="g" x1="0" y1="0" x2="0" y2="1">
                    <stop offset="0" stop-color="#ff0000"/>
                    <stop offset="1" stop-color="#0000ff"/>
                </linearGradient>
            </defs>
            <rect x="0" y="0" width="100" height="50" fill="url(#g)"/>
        </svg>"##,
    )
    .unwrap();

    let mut commands = Vec::new();
    assert!(expand_svg_gradients(
        &mut doc,
        &Rect::new(0.0, 0.0, 100.0, 100.0),
        0.0,
        None,
        None,
        &mut commands,
    ));

    let gradient = commands
        .iter()
        .find_map(|c| match c {
            RenderCommand::FillGradient { gradient, .. } => Some(gradient.clone()),
            _ => None,
        })
        .expect("gradient fill");
    match gradient {
        crate::color::Gradient::Linear(l) => {
            assert_eq!(l.start, (0.0, 0.0));
            assert_eq!(l.end, (0.0, 100.0));
        }
        other => panic!("expected linear gradient, got {other:?}"),
    }
}
/// F-116: the filter effects region clips the graph result and
/// a primitive subregion clips that node's output, both as
/// destination-space rect clips in the split stream.
#[test]
fn test_split_filter_region_and_subregion_clip() {
    // B6#16: primitiveUnits defaults to userSpaceOnUse, so the 0.25
    // subregion is 0.25 user units (not 5px from OBB); the explicit
    // objectBoundingBox filter keeps the fractional 0.25*20 = 5px.
    let mut doc = SvgDocument::parse(
        r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 20 20">
            <defs>
                <filter id="r" x="0" y="0" width="0.5" height="1">
                    <feGaussianBlur stdDeviation="2" x="0" y="0" width="0.25" height="1"/>
                    <feOffset dx="1" dy="1"/>
                </filter>
                <filter id="ro" primitiveUnits="objectBoundingBox" x="0" y="0" width="0.5" height="1">
                    <feGaussianBlur stdDeviation="2" x="0" y="0" width="0.25" height="1"/>
                    <feOffset dx="1" dy="1"/>
                </filter>
            </defs>
            <rect x="0" y="0" width="20" height="20" fill="#ff0000" filter="url(#r)"/>
            <rect x="0" y="0" width="20" height="20" fill="#ff0000" filter="url(#ro)"/>
        </svg>"##,
    )
    .unwrap();
    let mut commands = Vec::new();
    assert!(expand_svg_gradients(
        &mut doc,
        &Rect::new(0.0, 0.0, 20.0, 20.0),
        0.0,
        None,
        None,
        &mut commands
    ));
    let widths: Vec<f32> = commands
        .iter()
        .filter_map(|c| match c {
            RenderCommand::SetClipPath { path, .. } => path.bounding_box().map(|bb| bb.width),
            _ => None,
        })
        .collect();
    assert!(
        widths.iter().any(|w| (w - 10.0).abs() < 0.01),
        "filter region clip width 10 in {widths:?}"
    );
    assert!(
        widths.iter().any(|w| (w - 0.25).abs() < 0.01),
        "default userSpaceOnUse subregion clip width 0.25 in {widths:?}"
    );
    assert!(
        widths.iter().any(|w| (w - 5.0).abs() < 0.01),
        "objectBoundingBox subregion clip width 5 in {widths:?}"
    );
    let resets = commands
        .iter()
        .filter(|c| matches!(c, RenderCommand::ResetClipPath))
        .count();
    assert!(
        resets >= 4,
        "region/subregion clips reset afterwards: {resets}"
    );
}
