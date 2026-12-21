//! Filter chains, clip/CSS resolution, element and text
//! parsing (split from `parse.rs`, WP-19 pure move).
//! Tag scanning and defs collection stay in the parent.

use super::*;

mod clip;
mod elements;

#[cfg(all(test, feature = "svg-text"))]
pub(super) use elements::{cdata_literal, decode_text_content};
pub(crate) use elements::{decode_xml_entities, parse_attrs, parse_elements};

pub(crate) use clip::{apply_css, collect_clip_defs, collect_style_rules, StyleRule};
use clip::{resolve_clip_ref, resolve_pattern_ref, resolve_stroke_pattern_ref, use_placement};

/// The (at most one) layer primitive of a resolved chain (F-058).
fn chain_layer_prim<'a>(
    attrs: &HashMap<String, String>,
    chains: &'a HashMap<String, ParsedFilterGraph>,
) -> Option<&'a FilterPrim> {
    let id = fragment_id(attrs.get("filter")?)?;
    chains
        .get(id)?
        .nodes
        .iter()
        .find(|n| n.prim.is_layer())
        .map(|n| &n.prim)
}

fn chain_blur(
    attrs: &HashMap<String, String>,
    chains: &HashMap<String, ParsedFilterGraph>,
) -> Option<f32> {
    match chain_layer_prim(attrs, chains) {
        Some(FilterPrim::Blur(s)) => Some(*s),
        _ => None,
    }
}

fn chain_offset(
    attrs: &HashMap<String, String>,
    chains: &HashMap<String, ParsedFilterGraph>,
) -> Option<(f32, f32)> {
    match chain_layer_prim(attrs, chains) {
        Some(FilterPrim::Offset(dx, dy)) => Some((*dx, *dy)),
        _ => None,
    }
}

fn chain_morphology(
    attrs: &HashMap<String, String>,
    chains: &HashMap<String, ParsedFilterGraph>,
) -> Option<crate::scene::Morphology> {
    match chain_layer_prim(attrs, chains) {
        Some(FilterPrim::Morphology(m)) => Some(*m),
        _ => None,
    }
}

fn chain_turbulence(
    attrs: &HashMap<String, String>,
    chains: &HashMap<String, ParsedFilterGraph>,
) -> Option<crate::scene::Turbulence> {
    match chain_layer_prim(attrs, chains) {
        Some(FilterPrim::Turbulence(t)) => Some(*t),
        _ => None,
    }
}

fn chain_displacement(
    attrs: &HashMap<String, String>,
    chains: &HashMap<String, ParsedFilterGraph>,
) -> Option<crate::scene::Displacement> {
    match chain_layer_prim(attrs, chains) {
        Some(FilterPrim::Displacement(d)) => Some(*d),
        _ => None,
    }
}

fn chain_convolve(
    attrs: &HashMap<String, String>,
    chains: &HashMap<String, ParsedFilterGraph>,
) -> Option<crate::scene::Convolve> {
    match chain_layer_prim(attrs, chains) {
        Some(FilterPrim::Convolve(c)) => Some(*c),
        _ => None,
    }
}

/// Convert internal parse nodes to the public scene form
/// (F-066; F-106 named inputs ride along 1:1). Bakeables stay as
/// pass-through nodes (ColorMatrix identity for transfers): the
/// split expands them to their input surface because the paints
/// were already baked by `apply_filter` -- keeping node indices
/// stable for `Named` edges.
fn chain_to_scene(chain: &[ParsedFilterNode]) -> Vec<crate::scene::FilterNode> {
    const IDENTITY: [f32; 20] = [
        1.0, 0.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 0.0,
        1.0, 0.0,
    ];
    chain
        .iter()
        .map(|n| crate::scene::FilterNode {
            prim: match &n.prim {
                FilterPrim::ColorMatrix(m) => crate::scene::FilterPrim::ColorMatrix(*m),
                FilterPrim::Transfer(_) => crate::scene::FilterPrim::ColorMatrix(IDENTITY),
                FilterPrim::Blur(s) => crate::scene::FilterPrim::Blur(*s),
                FilterPrim::Offset(dx, dy) => crate::scene::FilterPrim::Offset(*dx, *dy),
                FilterPrim::Morphology(m) => crate::scene::FilterPrim::Morphology(*m),
                FilterPrim::Convolve(c) => crate::scene::FilterPrim::Convolve(*c),
                FilterPrim::Turbulence(t) => crate::scene::FilterPrim::Turbulence(*t),
                FilterPrim::Displacement(d) => crate::scene::FilterPrim::Displacement(*d),
                FilterPrim::Merge => crate::scene::FilterPrim::Merge,
                FilterPrim::Lighting(l) => crate::scene::FilterPrim::Lighting(*l),
                FilterPrim::Flood(f) => crate::scene::FilterPrim::Flood {
                    color: f.color,
                    x: f.x,
                    y: f.y,
                    width: f.width,
                    height: f.height,
                    object_bounding_box: f.object_bounding_box,
                },
                FilterPrim::Composite { blend } => {
                    crate::scene::FilterPrim::Composite { blend: *blend }
                }
                FilterPrim::ClipIn => crate::scene::FilterPrim::ClipIn,
            },
            inputs: n.inputs.clone(),
            subregion: n.subregion,
        })
        .collect()
}

/// F-074/F-106: a merge/composite whose operands are only
/// Previous/SourceGraphic needs a preceding layer primitive to
/// differ from the source surface (bakeables alone are baked
/// into paints, so both operands would be identical and a
/// double-draw would saturate alpha). Explicit SourceAlpha or
/// named inputs are always meaningful.
fn chain_usable(chain: &[crate::scene::FilterNode]) -> bool {
    use crate::scene::{FilterInput, FilterPrim};
    let mut seen_layer = false;
    for node in chain {
        match node.prim {
            FilterPrim::Merge | FilterPrim::Composite { .. } | FilterPrim::ClipIn => {
                if !seen_layer
                    && node
                        .inputs
                        .iter()
                        .all(|i| matches!(i, FilterInput::Previous | FilterInput::SourceGraphic))
                {
                    return false;
                }
            }
            FilterPrim::ColorMatrix(_) => {}
            _ => seen_layer = true,
        }
    }
    true
}

/// Set a shape's layer-filter field from its resolved chain (F-058;
/// F-066: chains with 2+ layer primitives populate `filter_chain`
/// instead and leave single fields untouched).
fn apply_chain_to_shape(
    shape: &mut crate::svg::SvgShape,
    attrs: &HashMap<String, String>,
    chains: &HashMap<String, ParsedFilterGraph>,
) {
    let Some(id) = attrs.get("filter").and_then(|v| fragment_id(v)) else {
        return;
    };
    let Some(chain) = chains.get(id) else {
        return;
    };
    let scene_chain = chain_to_scene(&chain.nodes);
    if !chain_usable(&scene_chain) {
        return;
    }
    // F-058 routing preserved: a chain reducing to ONE layer
    // primitive (plus bakeables) rides the single field; anything
    // else (2+ layer prims, flood, merges, explicit inputs,
    // lighting) goes through the graph.
    let non_bakeable: Vec<&crate::scene::FilterNode> = scene_chain
        .iter()
        .filter(|n| !matches!(n.prim, crate::scene::FilterPrim::ColorMatrix(_)))
        .collect();
    let single_routable = chain.region.is_none()
        && scene_chain.iter().all(|n| n.subregion.is_none())
        && non_bakeable.len() == 1
        && non_bakeable[0].inputs.len() == 1
        && non_bakeable[0].inputs.iter().all(|i| {
            matches!(
                i,
                crate::scene::FilterInput::Previous | crate::scene::FilterInput::SourceGraphic
            )
        })
        && matches!(
            non_bakeable[0].prim,
            crate::scene::FilterPrim::Blur(_)
                | crate::scene::FilterPrim::Offset(..)
                | crate::scene::FilterPrim::Morphology(_)
                | crate::scene::FilterPrim::Convolve(_)
                | crate::scene::FilterPrim::Turbulence(_)
                | crate::scene::FilterPrim::Displacement(_)
        );
    if !single_routable {
        shape.filter_chain = Some(crate::scene::FilterGraph {
            nodes: scene_chain,
            region: chain.region,
            primitive_units_object_bounding_box: chain.primitive_units_object_bounding_box,
        });
        return;
    }
    match chain_layer_prim(attrs, chains) {
        Some(FilterPrim::Blur(s)) => shape.blur = Some(*s),
        Some(FilterPrim::Offset(dx, dy)) => shape.filter_offset = Some((*dx, *dy)),
        Some(FilterPrim::Morphology(m)) => shape.morphology = Some(*m),
        Some(FilterPrim::Convolve(c)) => shape.convolve = Some(*c),
        Some(FilterPrim::Turbulence(t)) => shape.turbulence = Some(*t),
        Some(FilterPrim::Displacement(d)) => shape.displacement = Some(*d),
        _ => {}
    }
}

/// Set a group's layer-filter fields from its resolved chain
/// (F-066; mirrors apply_chain_to_shape).
fn apply_chain_to_group(
    group: &mut crate::svg::SvgGroup,
    attrs: &HashMap<String, String>,
    chains: &HashMap<String, ParsedFilterGraph>,
) {
    let Some(id) = attrs.get("filter").and_then(|v| fragment_id(v)) else {
        return;
    };
    let Some(chain) = chains.get(id) else {
        return;
    };
    let scene_chain = chain_to_scene(&chain.nodes);
    if !chain_usable(&scene_chain) {
        return;
    }
    // F-058 routing preserved: a chain reducing to ONE layer
    // primitive (plus bakeables) rides the single field; anything
    // else (2+ layer prims, flood, merges, explicit inputs,
    // lighting) goes through the graph.
    let non_bakeable: Vec<&crate::scene::FilterNode> = scene_chain
        .iter()
        .filter(|n| !matches!(n.prim, crate::scene::FilterPrim::ColorMatrix(_)))
        .collect();
    let single_routable = chain.region.is_none()
        && scene_chain.iter().all(|n| n.subregion.is_none())
        && non_bakeable.len() == 1
        && non_bakeable[0].inputs.len() == 1
        && non_bakeable[0].inputs.iter().all(|i| {
            matches!(
                i,
                crate::scene::FilterInput::Previous | crate::scene::FilterInput::SourceGraphic
            )
        })
        && matches!(
            non_bakeable[0].prim,
            crate::scene::FilterPrim::Blur(_)
                | crate::scene::FilterPrim::Offset(..)
                | crate::scene::FilterPrim::Morphology(_)
                | crate::scene::FilterPrim::Convolve(_)
                | crate::scene::FilterPrim::Turbulence(_)
                | crate::scene::FilterPrim::Displacement(_)
        );
    if !single_routable {
        group.filter_chain = Some(crate::scene::FilterGraph {
            nodes: scene_chain,
            region: chain.region,
            primitive_units_object_bounding_box: chain.primitive_units_object_bounding_box,
        });
        return;
    }
    match chain_layer_prim(attrs, chains) {
        Some(FilterPrim::Blur(s)) => group.blur = Some(*s),
        Some(FilterPrim::Offset(dx, dy)) => group.filter_offset = Some((*dx, *dy)),
        Some(FilterPrim::Morphology(m)) => group.morphology = Some(*m),
        Some(FilterPrim::Convolve(c)) => group.convolve = Some(*c),
        Some(FilterPrim::Turbulence(t)) => group.turbulence = Some(*t),
        Some(FilterPrim::Displacement(d)) => group.displacement = Some(*d),
        _ => {}
    }
}

/// Apply a shape's resolved `filter` color matrix to its paints (F-027):
/// fill, stroke, and gradient stops. The matrix is affine in color, so
/// transforming stops and interpolating equals transforming the ramp;
/// for a single-path shape this matches element-level filtering except
/// where fill/stroke overlap with alpha < 1 (documented subset).
fn apply_filter(
    shape: &mut crate::svg::SvgShape,
    attrs: &HashMap<String, String>,
    filters: &HashMap<String, [f32; 20]>,
    extras: &HashMap<String, SvgFilterExtra>,
    chains: &HashMap<String, ParsedFilterGraph>,
) {
    let Some(id) = attrs.get("filter").and_then(|v| fragment_id(v)) else {
        return;
    };
    // F-058: chained filters bake their paint primitives in order;
    // the (at most one) layer primitive rides the shape fields via
    // apply_chain_to_shape. Order vs the layer primitive is
    // approximated (baked at parse regardless of position).
    if let Some(chain) = chains.get(id) {
        for prim in chain.nodes.iter().map(|n| &n.prim) {
            match prim {
                FilterPrim::ColorMatrix(m) => {
                    if let Some(f) = shape.fill {
                        shape.fill = Some(crate::svg::paints::apply_color_matrix(f, m));
                    }
                    if let Some(st) = shape.stroke {
                        shape.stroke = Some(crate::svg::paints::apply_color_matrix(st, m));
                    }
                    if let Some(g) = shape.fill_gradient.as_mut() {
                        let m = *m;
                        g.for_each_stop_mut(|s| {
                            s.color = crate::svg::paints::apply_color_matrix(s.color, &m)
                        });
                    }
                    if let Some(g) = shape.stroke_gradient.as_mut() {
                        let m = *m;
                        g.for_each_stop_mut(|s| {
                            s.color = crate::svg::paints::apply_color_matrix(s.color, &m)
                        });
                    }
                }
                FilterPrim::Transfer(fns) => {
                    if let Some(f) = shape.fill {
                        shape.fill = Some(crate::svg::paints::apply_component_transfer(f, fns));
                    }
                    if let Some(st) = shape.stroke {
                        shape.stroke = Some(crate::svg::paints::apply_component_transfer(st, fns));
                    }
                    if let Some(g) = shape.fill_gradient.as_mut() {
                        let fns = fns.clone();
                        g.for_each_stop_mut(|s| {
                            s.color = crate::svg::paints::apply_component_transfer(s.color, &fns)
                        });
                    }
                    if let Some(g) = shape.stroke_gradient.as_mut() {
                        let fns = fns.clone();
                        g.for_each_stop_mut(|s| {
                            s.color = crate::svg::paints::apply_component_transfer(s.color, &fns)
                        });
                    }
                }
                _ => {}
            }
        }
        return;
    }
    // A shape's filter id resolves to at most one single primitive, so
    // the matrix and transfer lookups are mutually exclusive in practice.
    if let Some(m) = filters.get(id) {
        if let Some(f) = shape.fill {
            shape.fill = Some(crate::svg::paints::apply_color_matrix(f, m));
        }
        if let Some(s) = shape.stroke {
            shape.stroke = Some(crate::svg::paints::apply_color_matrix(s, m));
        }
        if let Some(g) = shape.fill_gradient.as_mut() {
            let m = *m;
            g.for_each_stop_mut(|s| s.color = crate::svg::paints::apply_color_matrix(s.color, &m));
        }
        if let Some(g) = shape.stroke_gradient.as_mut() {
            let m = *m;
            g.for_each_stop_mut(|s| s.color = crate::svg::paints::apply_color_matrix(s.color, &m));
        }
    }
    // F-040: feComponentTransfer bakes into paints like feColorMatrix.
    // Exact for solid paints and for linear functions on ramps; for
    // nonlinear functions (table/discrete/gamma) gradient stops are
    // transformed at the knots and then interpolated (documented
    // subset -- element-level filtering would curve the ramp itself).
    if let Some(SvgFilterExtra::Transfer(fns)) = extras.get(id) {
        if let Some(f) = shape.fill {
            shape.fill = Some(crate::svg::paints::apply_component_transfer(f, fns));
        }
        if let Some(s) = shape.stroke {
            shape.stroke = Some(crate::svg::paints::apply_component_transfer(s, fns));
        }
        if let Some(g) = shape.fill_gradient.as_mut() {
            let fns = fns.clone();
            g.for_each_stop_mut(|s| {
                s.color = crate::svg::paints::apply_component_transfer(s.color, &fns)
            });
        }
        if let Some(g) = shape.stroke_gradient.as_mut() {
            let fns = fns.clone();
            g.for_each_stop_mut(|s| {
                s.color = crate::svg::paints::apply_component_transfer(s.color, &fns)
            });
        }
    }
}
