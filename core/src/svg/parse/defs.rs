//! Marker, mask and pattern definition collectors
//! (split from `parse.rs`, WP-19 pure move).

use super::*;

/// Index `<marker>` definitions from the use index (F-024).
pub(crate) fn collect_marker_defs(uses: &HashMap<String, UseDef>) -> HashMap<String, MarkerDef> {
    uses.iter()
        .filter(|(_, d)| d.tag == "marker")
        .map(|(id, d)| {
            (
                id.clone(),
                MarkerDef {
                    inner: d.inner.clone(),
                    attrs: d.attrs.clone(),
                },
            )
        })
        .collect()
}

/// Strip a `url(#id)` reference to its fragment id (bounded like the
/// gradient/clip id rules). Shared by clip-path and marker resolution.
pub(super) fn fragment_id(value: &str) -> Option<&str> {
    let s = value.trim();
    if !s.get(..4).is_some_and(|p| p.eq_ignore_ascii_case("url(")) {
        return None;
    }
    let after = &s[4..];
    let close = after.find(')').unwrap_or(after.len());
    let mut inner = after[..close].trim();
    if inner.len() >= 2 {
        let b = inner.as_bytes();
        if (b[0] == b'"' && b[b.len() - 1] == b'"') || (b[0] == b'\'' && b[b.len() - 1] == b'\'') {
            inner = inner[1..inner.len() - 1].trim();
        }
    }
    let id = inner.strip_prefix('#').unwrap_or(inner).trim();
    (!id.is_empty() && id.len() <= 128).then_some(id)
}

/// A path vertex with its incoming/outgoing tangent directions (marker
/// placement, F-024). Tangents use the neighbouring control point, so
/// curves orient markers along their true end tangents.
struct MarkerVertex {
    x: f32,
    y: f32,
    in_dir: Option<(f32, f32)>,
    out_dir: Option<(f32, f32)>,
}

/// Split a path into subpaths of vertices with tangents. Each subpath is
/// `(vertices, closed)`; a closed subpath's last vertex carries the
/// closing segment as its `out_dir`.
fn path_vertices(path: &crate::geometry::Path2D) -> Vec<(Vec<MarkerVertex>, bool)> {
    use crate::geometry::PathCommand;
    let mut subs: Vec<(Vec<MarkerVertex>, bool)> = Vec::new();
    let mut cur: Vec<MarkerVertex> = Vec::new();
    let mut closed = false;
    let mut pos = (0.0f32, 0.0f32);
    let mut start = (0.0f32, 0.0f32);
    for cmd in &path.commands {
        match *cmd {
            PathCommand::MoveTo(x, y) => {
                if !cur.is_empty() {
                    subs.push((std::mem::take(&mut cur), closed));
                }
                closed = false;
                cur.push(MarkerVertex {
                    x,
                    y,
                    in_dir: None,
                    out_dir: None,
                });
                pos = (x, y);
                start = (x, y);
            }
            PathCommand::LineTo(x, y) => {
                if let Some(last) = cur.last_mut() {
                    last.out_dir = Some((x - pos.0, y - pos.1));
                }
                cur.push(MarkerVertex {
                    x,
                    y,
                    in_dir: Some((x - pos.0, y - pos.1)),
                    out_dir: None,
                });
                pos = (x, y);
            }
            PathCommand::QuadTo(cx, cy, x, y) => {
                if let Some(last) = cur.last_mut() {
                    last.out_dir = Some((cx - pos.0, cy - pos.1));
                }
                cur.push(MarkerVertex {
                    x,
                    y,
                    in_dir: Some((x - cx, y - cy)),
                    out_dir: None,
                });
                pos = (x, y);
            }
            PathCommand::ConicTo(cx, cy, x, y, _w) => {
                if let Some(last) = cur.last_mut() {
                    last.out_dir = Some((cx - pos.0, cy - pos.1));
                }
                cur.push(MarkerVertex {
                    x,
                    y,
                    in_dir: Some((x - cx, y - cy)),
                    out_dir: None,
                });
                pos = (x, y);
            }
            PathCommand::CubicTo(c1x, c1y, c2x, c2y, x, y) => {
                if let Some(last) = cur.last_mut() {
                    last.out_dir = Some((c1x - pos.0, c1y - pos.1));
                }
                cur.push(MarkerVertex {
                    x,
                    y,
                    in_dir: Some((x - c2x, y - c2y)),
                    out_dir: None,
                });
                pos = (x, y);
            }
            PathCommand::Close => {
                closed = true;
                if let Some(last) = cur.last_mut() {
                    last.out_dir = Some((start.0 - pos.0, start.1 - pos.1));
                }
                pos = start;
            }
        }
    }
    if !cur.is_empty() {
        subs.push((cur, closed));
    }
    subs
}

fn dir_angle(d: Option<(f32, f32)>) -> f32 {
    d.map(|(x, y)| y.atan2(x)).unwrap_or(0.0)
}

fn norm_dir(d: Option<(f32, f32)>) -> Option<(f32, f32)> {
    d.and_then(|(x, y)| {
        let l = x.hypot(y);
        (l > 1e-12).then_some((x / l, y / l))
    })
}

/// Marker orientation at a vertex: `orient` resolves per kind -- fixed
/// degrees verbatim, `auto` follows the path direction (outgoing at the
/// start, incoming at the end, the bisector at mid vertices),
/// `auto-start-reverse` flips the start by pi.
#[derive(Clone, Copy, PartialEq)]
enum MarkerKind {
    Start,
    Mid,
    End,
}

fn marker_angle(orient: Option<&str>, kind: MarkerKind, v: &MarkerVertex) -> f32 {
    let auto = match kind {
        MarkerKind::Start => dir_angle(v.out_dir),
        MarkerKind::End => dir_angle(v.in_dir),
        MarkerKind::Mid => match (norm_dir(v.in_dir), norm_dir(v.out_dir)) {
            (Some(a), Some(b)) => {
                let (x, y) = (a.0 + b.0, a.1 + b.1);
                if x.hypot(y) > 1e-12 {
                    y.atan2(x)
                } else {
                    dir_angle(v.in_dir)
                }
            }
            (a, b) => dir_angle(a.or(b)),
        },
    };
    match orient {
        Some("auto-start-reverse") if kind == MarkerKind::Start => auto + std::f32::consts::PI,
        Some(s) => parse_finite(s).map(|d| d.to_radians()).unwrap_or(auto),
        _ => auto,
    }
}

/// Instance transform placing one marker copy on a vertex (F-024), in
/// spec order: content -> viewBox fit into the marker viewport
/// (markerWidth x markerHeight) -> align the fitted ref point -> scale by
/// the stroke width for `markerUnits="strokeWidth"` (the default; 1.0
/// for `userSpaceOnUse`) -> rotate by the marker angle -> translate to the
/// vertex -> the referencing shape's own transform.
fn marker_instance_tf(
    shape_tf: crate::svg::SvgTransform,
    v: &MarkerVertex,
    angle: f32,
    def: &MarkerDef,
    stroke_width: f32,
) -> crate::svg::SvgTransform {
    let unit = if def
        .attrs
        .get("markerUnits")
        .is_some_and(|u| u.trim() == "userSpaceOnUse")
    {
        1.0
    } else {
        stroke_width.max(0.0)
    };
    let mw = def
        .attrs
        .get("markerWidth")
        .and_then(|s| parse_finite(s))
        .unwrap_or(3.0);
    let mh = def
        .attrs
        .get("markerHeight")
        .and_then(|s| parse_finite(s))
        .unwrap_or(3.0);
    let refx = def
        .attrs
        .get("refX")
        .and_then(|s| parse_finite(s))
        .unwrap_or(0.0);
    let refy = def
        .attrs
        .get("refY")
        .and_then(|s| parse_finite(s))
        .unwrap_or(0.0);
    let vb = def.attrs.get("viewBox").and_then(|s| {
        let parts: Vec<f32> = s.split_whitespace().filter_map(parse_finite).collect();
        (parts.len() == 4).then_some((parts[0], parts[1], parts[2], parts[3]))
    });
    let (fit_tf, ref_vp) = match vb {
        Some((min_x, min_y, vb_w, vb_h)) => {
            let par = def
                .attrs
                .get("preserveAspectRatio")
                .map(|s| crate::svg::PreserveAspectRatio::parse(s))
                .unwrap_or_default();
            match par.fit(&Rect::new(0.0, 0.0, mw.max(0.0), mh.max(0.0)), vb_w, vb_h) {
                Some(fit) => {
                    let tf = crate::svg::SvgTransform::translate(fit.offset_x, fit.offset_y)
                        .then(crate::svg::SvgTransform::scale(fit.scale_x, fit.scale_y))
                        .then(crate::svg::SvgTransform::translate(-min_x, -min_y));
                    let rp = tf.apply(refx, refy);
                    (tf, rp)
                }
                None => (crate::svg::SvgTransform::IDENTITY, (refx, refy)),
            }
        }
        None => (crate::svg::SvgTransform::IDENTITY, (refx, refy)),
    };
    let local = crate::svg::SvgTransform::translate(v.x, v.y)
        .then(crate::svg::SvgTransform::rotate(
            angle.to_degrees(),
            0.0,
            0.0,
        ))
        .then(crate::svg::SvgTransform::scale(unit, unit))
        .then(crate::svg::SvgTransform::translate(-ref_vp.0, -ref_vp.1))
        .then(fit_tf);
    shape_tf.then(local)
}

/// Expand `marker`/`marker-start`/`marker-mid`/`marker-end` references on
/// a just-built shape into sibling groups (F-024). Marker contents are
/// parsed per instance with the referencing shape's inheritance (plus
/// the marker element's own presentation attributes), so every backend
/// paints them through the ordinary element path.
#[allow(clippy::too_many_arguments)]
pub(super) fn append_marker_instances(
    elements: &mut Vec<SvgElement>,
    shape: &crate::svg::SvgShape,
    attrs: &HashMap<String, String>,
    inh: &Inherited,
    markers: &HashMap<String, MarkerDef>,
    uses: &HashMap<String, UseDef>,
    gradients: &HashMap<String, Gradient>,
    clips: &HashMap<String, crate::svg::SvgClip>,
    patterns: &HashMap<String, crate::svg::SvgPattern>,
    filters: &HashMap<String, [f32; 20]>,
    masks: &HashMap<String, crate::svg::SvgMask>,
    blurs: &HashMap<String, f32>,
    extras: &HashMap<String, SvgFilterExtra>,
    styles: &[crate::svg::parse::filters::StyleRule],
    chains: &HashMap<String, crate::svg::parse::filter_prims::ParsedFilterGraph>,
    depth: usize,
    count: &mut usize,
) -> Result<(), crate::svg::SvgError> {
    let resolve = |name: &str| -> Option<String> {
        let raw = attrs.get(name).or_else(|| attrs.get("marker"))?;
        fragment_id(raw).map(|s| s.to_string())
    };
    let start_id = resolve("marker-start");
    let mid_id = resolve("marker-mid");
    let end_id = resolve("marker-end");
    if start_id.is_none() && mid_id.is_none() && end_id.is_none() {
        return Ok(());
    }
    let shape_tf = shape.transform.unwrap_or_default();
    for (verts, closed) in path_vertices(&shape.path) {
        if verts.is_empty() {
            continue;
        }
        let mut placements: Vec<(MarkerKind, &MarkerVertex)> = Vec::new();
        if start_id.is_some() {
            placements.push((MarkerKind::Start, &verts[0]));
        }
        if mid_id.is_some() {
            let mid_range: &[MarkerVertex] = if closed {
                &verts[1..]
            } else if verts.len() > 2 {
                &verts[1..verts.len() - 1]
            } else {
                &[]
            };
            for v in mid_range {
                placements.push((MarkerKind::Mid, v));
            }
        }
        if end_id.is_some() {
            let end_v = &verts[verts.len() - 1];
            placements.push((MarkerKind::End, end_v));
        }
        for (kind, v) in placements {
            let id = match kind {
                MarkerKind::Start => &start_id,
                MarkerKind::Mid => &mid_id,
                MarkerKind::End => &end_id,
            }
            .as_ref()
            .expect("placement only when ref present");
            let Some(def) = markers.get(id) else {
                continue;
            };
            // Closed-subpath end marker sits on the start vertex with the
            // closing segment as its incoming direction.
            let (angle_v, angle) = if kind == MarkerKind::End && closed {
                let first = &verts[0];
                let pseudo = MarkerVertex {
                    x: first.x,
                    y: first.y,
                    in_dir: verts[verts.len() - 1].out_dir,
                    out_dir: first.out_dir,
                };
                let a = marker_angle(def.attrs.get("orient").map(|s| s.trim()), kind, &pseudo);
                (pseudo, a)
            } else {
                (
                    MarkerVertex {
                        x: v.x,
                        y: v.y,
                        in_dir: v.in_dir,
                        out_dir: v.out_dir,
                    },
                    marker_angle(def.attrs.get("orient").map(|s| s.trim()), kind, v),
                )
            };
            let tf = marker_instance_tf(shape_tf, &angle_v, angle, def, shape.stroke_width);
            let mut children = Vec::new();
            let mut chain: Vec<String> = Vec::new();
            let mut use_budget = MAX_USE_INSTANTIATIONS;
            parse_elements(
                &def.inner,
                &mut children,
                gradients,
                depth + 1,
                count,
                inh.child("marker", &def.attrs),
                uses,
                &mut chain,
                clips,
                markers,
                patterns,
                filters,
                masks,
                blurs,
                extras,
                styles,
                chains,
                &mut use_budget,
            )?;
            if children.is_empty() {
                continue;
            }
            *count += 1;
            if *count > MAX_SVG_ELEMENTS {
                if *count == MAX_SVG_ELEMENTS + 1 {
                    crate::bitras_warn!("[bitras/svg] element count exceeds {MAX_SVG_ELEMENTS}; remaining elements skipped");
                }
                continue;
            }
            elements.push(SvgElement::Group(SvgGroup {
                children,
                opacity: def.attrs.get("opacity").and_then(|s| parse_finite(s)),
                transform: (!tf.is_identity()).then_some(tf),
                clip: None,
                mask: None,
                blur: None,
                flood: None,
                filter_offset: None,
                morphology: None,
                convolve: None,
                turbulence: None,
                displacement: None,
                filter_chain: None,
                mix_blend: BlendMode::SourceOver,
            }));
        }
    }
    Ok(())
}

/// Resolve `<mask>` definitions (F-034) from the use index: content
/// elements parsed once (document-root inheritance, like patterns).
/// Region defaults follow SVG: objectBoundingBox fractions
/// -10%/-10%/120%/120% when x/y/width/height are absent.
#[allow(clippy::too_many_arguments)]
pub(crate) fn collect_mask_defs(
    gradients: &HashMap<String, Gradient>,
    uses: &HashMap<String, UseDef>,
    clips: &HashMap<String, crate::svg::SvgClip>,
    markers: &HashMap<String, MarkerDef>,
    patterns: &HashMap<String, crate::svg::SvgPattern>,
    filters: &HashMap<String, [f32; 20]>,
    masks: &HashMap<String, crate::svg::SvgMask>,
    blurs: &HashMap<String, f32>,
    extras: &HashMap<String, SvgFilterExtra>,
    styles: &[crate::svg::parse::filters::StyleRule],
    chains: &HashMap<String, crate::svg::parse::filter_prims::ParsedFilterGraph>,
    viewport: (f32, f32),
) -> Result<HashMap<String, crate::svg::SvgMask>, crate::svg::SvgError> {
    let mut out: HashMap<String, crate::svg::SvgMask> = HashMap::new();
    let (vw, vh) = viewport;
    for (id, def) in uses {
        if def.tag != "mask" {
            continue;
        }
        let mut els = Vec::new();
        let mut count = 0usize;
        let mut chain: Vec<String> = Vec::new();
        let mut use_budget = MAX_USE_INSTANTIATIONS;
        // B6#6: mask content inherits from the <mask> element itself
        // and resolves refs against the full document maps.
        parse_elements(
            &def.inner,
            &mut els,
            gradients,
            0,
            &mut count,
            Inherited::root().child("mask", &def.attrs),
            uses,
            &mut chain,
            clips,
            markers,
            patterns,
            filters,
            masks,
            blurs,
            extras,
            styles,
            chains,
            &mut use_budget,
        )?;
        let obb = def
            .attrs
            .get("maskUnits")
            .is_none_or(|u| u.trim() != "userSpaceOnUse");
        let num = |name: &str, axis: f32, obb_default: f32, user_default: f32| {
            def.attrs
                .get(name)
                .and_then(|s| super::filter_prims::region_num(s, obb, axis))
                .unwrap_or(if obb { obb_default } else { user_default })
        };
        out.insert(
            id.clone(),
            crate::svg::SvgMask {
                elements: els,
                x: num("x", vw, -0.1, 0.0),
                y: num("y", vh, -0.1, 0.0),
                width: num("width", vw, 1.2, 0.0),
                height: num("height", vh, 1.2, 0.0),
                object_bounding_box: obb,
                content_object_bounding_box: def
                    .attrs
                    .get("maskContentUnits")
                    .is_some_and(|u| u.trim() == "objectBoundingBox"),
                alpha: def
                    .attrs
                    .get("mask-type")
                    .is_some_and(|u| u.trim() == "alpha"),
            },
        );
    }
    Ok(out)
}

/// Resolve an element's own `mask="url(#id)"` against the mask index.
pub(super) fn resolve_mask_ref(
    attrs: &HashMap<String, String>,
    masks: &HashMap<String, crate::svg::SvgMask>,
) -> Option<crate::svg::SvgMask> {
    let id = fragment_id(attrs.get("mask")?)?;
    masks.get(id).cloned()
}

/// Resolve `<pattern>` definitions (F-025) from the use index: tile
/// contents are parsed once (document-root inheritance -- tile contents
/// referencing the shape's own inherited paints are a documented subset
/// limit) and cloned per tile cell at paint time. Nested pattern fills
/// inside tile contents do not resolve in this subset.
#[allow(clippy::too_many_arguments)]
pub(crate) fn collect_pattern_defs(
    gradients: &HashMap<String, Gradient>,
    uses: &HashMap<String, UseDef>,
    clips: &HashMap<String, crate::svg::SvgClip>,
    markers: &HashMap<String, MarkerDef>,
    patterns: &HashMap<String, crate::svg::SvgPattern>,
    filters: &HashMap<String, [f32; 20]>,
    masks: &HashMap<String, crate::svg::SvgMask>,
    blurs: &HashMap<String, f32>,
    extras: &HashMap<String, SvgFilterExtra>,
    styles: &[crate::svg::parse::filters::StyleRule],
    chains: &HashMap<String, crate::svg::parse::filter_prims::ParsedFilterGraph>,
    viewport: (f32, f32),
) -> Result<HashMap<String, crate::svg::SvgPattern>, crate::svg::SvgError> {
    let mut out: HashMap<String, crate::svg::SvgPattern> = HashMap::new();
    let (vw, vh) = viewport;
    for (id, def) in uses {
        if def.tag != "pattern" {
            continue;
        }
        let mut els = Vec::new();
        let mut count = 0usize;
        let mut chain: Vec<String> = Vec::new();
        let mut use_budget = MAX_USE_INSTANTIATIONS;
        // B6#6: pattern content inherits from the <pattern> element
        // itself and resolves refs against the full document maps.
        parse_elements(
            &def.inner,
            &mut els,
            gradients,
            0,
            &mut count,
            Inherited::root().child("pattern", &def.attrs),
            uses,
            &mut chain,
            clips,
            markers,
            patterns,
            filters,
            masks,
            blurs,
            extras,
            styles,
            chains,
            &mut use_budget,
        )?;
        // B6#7: patternUnits defaults to objectBoundingBox (absent or
        // invalid values keep the default); B6#6: x/y/w/h accept
        // lengths and OBB percentages.
        let obb = def
            .attrs
            .get("patternUnits")
            .is_none_or(|u| u.trim() != "userSpaceOnUse");
        let pnum = |name: &str, axis: f32| {
            def.attrs
                .get(name)
                .and_then(|s| super::filter_prims::region_num(s, obb, axis))
                .unwrap_or(0.0)
        };
        out.insert(
            id.clone(),
            crate::svg::SvgPattern {
                elements: els,
                x: pnum("x", vw),
                y: pnum("y", vh),
                width: pnum("width", vw),
                height: pnum("height", vh),
                object_bounding_box: obb,
                content_object_bounding_box: def
                    .attrs
                    .get("patternContentUnits")
                    .is_some_and(|u| u.trim() == "objectBoundingBox"),
                transform: def
                    .attrs
                    .get("patternTransform")
                    .and_then(|s| crate::svg::SvgTransform::parse(s)),
            },
        );
    }
    Ok(out)
}

/// Extra single-primitive filter resolutions (F-036): feFlood and
/// feOffset share one index param to limit walker plumbing.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum SvgFilterExtra {
    Flood(crate::svg::SvgFlood),
    Offset(f32, f32),
    /// Single-`feMorphology` (F-054).
    Morphology(crate::scene::Morphology),
    /// Single-`feConvolveMatrix` (F-055).
    Convolve(crate::scene::Convolve),
    /// Single-`feComponentTransfer` channel functions (F-040), R/G/B/A.
    Transfer([crate::svg::paints::TransferFn; 4]),
    /// Single-`feTurbulence` (F-060).
    Turbulence(crate::scene::Turbulence),
    /// Single-`feDisplacementMap` (F-060).
    Displacement(crate::scene::Displacement),
}
