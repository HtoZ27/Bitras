//! SVG filter primitive parsing (split from `parse.rs`,
//! WP-19 pure move).

use super::*;

/// Parse `feTurbulence` attributes (F-060; shared with chains).
fn parse_turbulence_attrs(attrs: &HashMap<String, String>) -> crate::scene::Turbulence {
    let freq: Vec<f32> = attrs
        .get("baseFrequency")
        .map(|v| {
            v.split(|c: char| c == ',' || c.is_whitespace())
                .filter(|t| !t.is_empty())
                .filter_map(parse_finite)
                .collect()
        })
        .unwrap_or_default();
    let fx = freq.first().copied().unwrap_or(0.0);
    let fy = freq.get(1).copied().unwrap_or(fx);
    let octaves = attrs
        .get("numOctaves")
        .and_then(|v| parse_finite(v))
        .map(|v| (v.round() as i64).clamp(1, 16) as u32) // F-220: shader loops are dynamic (eval D-20)
        .unwrap_or(1);
    let seed = attrs
        .get("seed")
        .and_then(|v| v.trim().parse::<i64>().ok())
        .map(|v| v as u32)
        .unwrap_or(0);
    crate::scene::Turbulence {
        base_frequency: (fx, fy),
        octaves,
        seed,
        turb_type: if attrs
            .get("type")
            .is_some_and(|t| t.trim() == "fractalNoise")
        {
            crate::scene::TurbType::FractalNoise
        } else {
            crate::scene::TurbType::Turbulence
        },
    }
}

/// Parse `feDisplacementMap` attributes (F-060; shared with chains).
fn parse_displacement_attrs(attrs: &HashMap<String, String>) -> crate::scene::Displacement {
    let chan = |name: &str| match attrs.get(name).map(|v| v.trim()) {
        Some("R") => 0u8,
        Some("G") => 1u8,
        Some("B") => 2u8,
        _ => 3u8,
    };
    crate::scene::Displacement {
        scale: attrs
            .get("scale")
            .and_then(|v| parse_finite(v))
            .unwrap_or(0.0),
        x_channel: chan("xChannelSelector"),
        y_channel: chan("yChannelSelector"),
        map: None,
    }
}

/// Parse `feConvolveMatrix` attributes into a kernel (F-055 core,
/// shared with filter chains F-058). Order capped 7x7; malformed
/// kernel lists or oversized orders do not resolve.
fn parse_convolve_attrs(attrs: &HashMap<String, String>) -> Option<crate::scene::Convolve> {
    let nums = |name: &str| -> Vec<f32> {
        attrs
            .get(name)
            .map(|v| {
                v.split(|c: char| c == ',' || c.is_whitespace())
                    .filter(|t| !t.is_empty())
                    .filter_map(parse_finite)
                    .collect()
            })
            .unwrap_or_default()
    };
    let order_vals = nums("order");
    let (kw, kh) = if order_vals.len() >= 2 {
        (order_vals[0] as i64, order_vals[1] as i64)
    } else if order_vals.len() == 1 {
        (order_vals[0] as i64, order_vals[0] as i64)
    } else {
        (3, 3)
    };
    let kernel_vals = nums("kernelMatrix");
    if !(1..=7).contains(&kw)
        || !(1..=7).contains(&kh)
        || kernel_vals.len() != (kw * kh) as usize
        || !kernel_vals.iter().all(|v| v.is_finite())
    {
        return None;
    }
    let mut kernel = [0.0f32; 49];
    kernel[..kernel_vals.len()].copy_from_slice(&kernel_vals);
    let sum: f32 = kernel_vals.iter().sum();
    let divisor = attrs
        .get("divisor")
        .and_then(|v| parse_finite(v))
        .filter(|d| *d != 0.0)
        .unwrap_or(if sum != 0.0 { sum } else { 1.0 });
    let bias = attrs
        .get("bias")
        .and_then(|v| parse_finite(v))
        .unwrap_or(0.0);
    // targetX/targetY are optional kernel indices; when present they
    // must lie inside the kernel, otherwise the primitive is rejected
    // (SVG error handling) instead of reaching backends out of bounds.
    let tx = match attrs.get("targetX") {
        Some(v) => {
            let f = parse_finite(v)?;
            if !(0.0..kw as f32).contains(&f) || f.fract() != 0.0 {
                return None;
            }
            f as i32
        }
        None => ((kw - 1) / 2) as i32,
    };
    let ty = match attrs.get("targetY") {
        Some(v) => {
            let f = parse_finite(v)?;
            if !(0.0..kh as f32).contains(&f) || f.fract() != 0.0 {
                return None;
            }
            f as i32
        }
        None => ((kh - 1) / 2) as i32,
    };
    Some(crate::scene::Convolve {
        kernel,
        order: (kw as u32, kh as u32),
        divisor,
        bias,
        preserve_alpha: attrs
            .get("preserveAlpha")
            .is_some_and(|v| v.trim() == "true"),
        target: (tx, ty),
    })
}

/// One primitive of a filter chain (F-058, audit #52 subset).
/// Internal parse form; the walker converts layer primitives to
/// the public `scene::FilterPrim` for storage (F-066).
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum FilterPrim {
    ColorMatrix([f32; 20]),
    Transfer([crate::svg::paints::TransferFn; 4]),
    Blur(f32),
    Offset(f32, f32),
    Morphology(crate::scene::Morphology),
    Convolve(crate::scene::Convolve),
    Turbulence(crate::scene::Turbulence),
    Displacement(crate::scene::Displacement),
    /// `feMerge` (F-074/F-106): source-over the node's inputs in
    /// order (operand selection lives on the node, not the prim).
    Merge,
    /// `feDiffuseLighting` / `feSpecularLighting` (F-076).
    Lighting(crate::scene::Lighting),
    /// `feFlood` (F-106): fill the filter region (fields mirror the
    /// single-prim flood collector's region resolution).
    Flood(crate::svg::SvgFlood),
    /// `feComposite` PD/arithmetic + `feBlend` (F-096/F-106):
    /// inputs[0] (`in`, layer) composited over inputs[1] (`in2`).
    Composite {
        blend: crate::scene::BlendMode,
    },
    /// `feComposite operator="in"` (F-096/F-106): inputs[0]
    /// clipped by inputs[1]'s alpha.
    ClipIn,
}

/// One named-graph node (F-106): a primitive plus its resolved
/// input surfaces (`in`/`in2`/`feMergeNode in` attributes mapped
/// through the `result=` name table, lumped with the public
/// `scene::FilterInput` edge vocabulary).
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct ParsedFilterNode {
    pub prim: FilterPrim,
    pub inputs: Vec<crate::scene::FilterInput>,
    /// Primitive subregion `[x, y, width, height]` (F-116), when
    /// the element specified all four attributes.
    pub subregion: Option<[f32; 4]>,
}

/// Parsed named filter graph plus its effects region (F-116).
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct ParsedFilterGraph {
    pub nodes: Vec<ParsedFilterNode>,
    pub region: Option<crate::scene::FilterRegion>,
    /// B6#16: `primitiveUnits` = objectBoundingBox (SVG default is
    /// userSpaceOnUse = false).
    pub primitive_units_object_bounding_box: bool,
}

impl FilterPrim {
    /// Layer-surface primitives (vs parse-time paint baking).
    pub(crate) fn is_layer(&self) -> bool {
        matches!(
            self,
            FilterPrim::Blur(_)
                | FilterPrim::Offset(..)
                | FilterPrim::Morphology(_)
                | FilterPrim::Convolve(_)
                | FilterPrim::Turbulence(_)
                | FilterPrim::Displacement(_)
                | FilterPrim::Merge
                | FilterPrim::Lighting(_)
                | FilterPrim::Flood(_)
                | FilterPrim::Composite { .. }
                | FilterPrim::ClipIn
        )
    }
}

/// Resolve one `in`/`in2` attribute to a graph edge (F-106):
/// absent = previous result, standard names map directly, any
/// other name must already be registered from a `result=`.
fn resolve_filter_input(
    name: Option<&str>,
    names: &HashMap<String, usize>,
) -> Option<crate::scene::FilterInput> {
    use crate::scene::FilterInput;
    match name {
        None => Some(FilterInput::Previous),
        Some("SourceGraphic") => Some(FilterInput::SourceGraphic),
        Some("SourceAlpha") => Some(FilterInput::SourceAlpha),
        Some(n) => names.get(n).map(|&i| FilterInput::Named(i)),
    }
}

/// B6#8: remove `<!-- -->` comments and `<![CDATA[ ]]>` spans so
/// primitive scans/counts never see `<fe...` text inside them.
pub(crate) fn strip_comments_cdata(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(lt) = rest.find('<') {
        out.push_str(&rest[..lt]);
        let after = &rest[lt..];
        if let Some(c) = after.strip_prefix("<!--") {
            match c.find("-->") {
                Some(end) => {
                    out.push(' ');
                    rest = &c[end + 3..];
                }
                None => break,
            }
        } else if let Some(c) = after.strip_prefix("<![CDATA[") {
            match c.find("]]>") {
                Some(end) => {
                    out.push(' ');
                    rest = &c[end + 3..];
                }
                None => break,
            }
        } else {
            out.push('<');
            rest = &after[1..];
        }
    }
    out.push_str(rest);
    out
}

/// B6#8: count filter-primitive elements in a comment/CDATA-stripped
/// filter body. Child elements of primitives (`feFunc*`, `feMergeNode`,
/// and lighting sources) also start with `<fe` but are not primitives.
fn count_filter_primitives(stripped: &str) -> usize {
    const CHILD_TAGS: [&str; 5] = [
        "<feFunc",
        "<feMergeNode",
        "<feDistantLight",
        "<fePointLight",
        "<feSpotLight",
    ];
    let mut count = 0usize;
    let mut rest = stripped;
    while let Some(at) = rest.find("<fe") {
        let tail = &rest[at..];
        if !CHILD_TAGS.iter().any(|tag| tail.starts_with(tag)) {
            count += 1;
        }
        rest = &tail[3..];
    }
    count
}

/// B6#16: resolve a region/subregion length. In objectBoundingBox
/// space `%` values are bbox fractions (`"25%"` = 0.25) and bare
/// numbers are already fractions; in userSpaceOnUse space bare
/// numbers are user units and percentages resolve against the
/// viewport axis (`viewport` = width for x/width, height for y/height;
/// `"50%"` = half the viewport). A non-positive/non-finite viewport
/// rejects percentages (the caller falls back to the default).
pub(crate) fn region_num(s: &str, obb: bool, viewport: f32) -> Option<f32> {
    let s = s.trim();
    if let Some(pct) = s.strip_suffix('%') {
        let v = parse_finite(pct)?;
        if obb {
            Some(v / 100.0)
        } else if viewport.is_finite() && viewport > 0.0 {
            Some(v / 100.0 * viewport)
        } else {
            None
        }
    } else {
        parse_finite(s)
    }
}

/// B6#16: `primitiveUnits` defaults to userSpaceOnUse (false); only
/// the objectBoundingBox value switches primitive subregions to bbox
/// fractions.
fn primitive_units_obb(attrs: &HashMap<String, String>) -> bool {
    attrs
        .get("primitiveUnits")
        .is_some_and(|u| u.trim() == "objectBoundingBox")
}

/// Parse the `feDistantLight` / `fePointLight` / `feSpotLight`
/// child of a lighting primitive (F-076). `rest` starts right
/// after the lighting prim's open tag.
fn parse_light_source(rest: &str) -> Option<(crate::scene::LightSource, usize)> {
    use crate::scene::LightSource;
    // B6#9: the first light element in document order wins, not a
    // fixed tag-type priority.
    let mut best: Option<(usize, &str, u8)> = None;
    for (tag, kind) in [
        ("<feDistantLight", 0u8),
        ("<fePointLight", 1u8),
        ("<feSpotLight", 2u8),
    ] {
        if let Some(at) = rest.find(tag) {
            if best.as_ref().is_none_or(|(bat, _, _)| at < *bat) {
                best = Some((at, tag, kind));
            }
        }
    }
    if let Some((at, tag, kind)) = best {
        {
            let seg = &rest[at + tag.len()..];
            let gt = find_tag_gt(seg)?;
            let attrs = parse_attrs(&seg[..gt]);
            let f = |k: &str, d: f32| attrs.get(k).and_then(|s| parse_finite(s)).unwrap_or(d);
            let src = match kind {
                0 => LightSource::Distant {
                    azimuth: f("azimuth", 0.0),
                    elevation: f("elevation", 0.0),
                },
                1 => LightSource::Point {
                    x: f("x", 0.0),
                    y: f("y", 0.0),
                    z: f("z", 0.0),
                },
                _ => LightSource::Spot {
                    x: f("x", 0.0),
                    y: f("y", 0.0),
                    z: f("z", 0.0),
                    points_at_x: f("pointsAtX", 0.0),
                    points_at_y: f("pointsAtY", 0.0),
                    points_at_z: f("pointsAtZ", 0.0),
                    exponent: f("specularExponent", 1.0),
                    limiting_cone_angle: f("limitingConeAngle", 90.0),
                },
            };
            return Some((src, at + tag.len() + gt + 1));
        }
    }
    None
}

/// Scan a filter definition's primitives in document order
/// (F-058; named graph edges F-106). Returns None on any
/// unsupported primitive or malformed primitive (the whole
/// chain then does not resolve).
fn scan_filter_primitives(
    inner_src: &str,
    def_attrs: &HashMap<String, String>,
    viewport: (f32, f32),
) -> Option<Vec<ParsedFilterNode>> {
    // B6#8: comments/CDATA never contain primitives.
    let stripped = strip_comments_cdata(inner_src);
    let inner: &str = &stripped;
    let _ = inner_src;
    let (vw, vh) = viewport;
    let mut nodes: Vec<ParsedFilterNode> = Vec::new();
    let mut names: HashMap<String, usize> = HashMap::new();
    let mut pos = 0usize;
    while pos < inner.len() {
        let Some(rel) = inner[pos..].find("<fe") else {
            break;
        };
        let at = pos + rel;
        if inner[at..].starts_with("<feFunc") {
            pos = at + 6;
            continue;
        }
        let tag_start = at + 3;
        let tag_rel_end = inner[tag_start..]
            .find(|c: char| c.is_whitespace() || c == '/' || c == '>')
            .unwrap_or(inner.len() - tag_start);
        let tag = &inner[tag_start..tag_start + tag_rel_end];
        let gt = find_tag_gt(&inner[at..])? + at;
        let attrs = parse_attrs(&inner[tag_start + tag_rel_end..gt]);
        // F-116: primitive subregion when all four attrs are present.
        // B6#16: subregions follow primitiveUnits (default
        // userSpaceOnUse), not filterUnits.
        let prim_obb = primitive_units_obb(def_attrs);
        let prim_subregion: Option<[f32; 4]> = (|| {
            Some([
                region_num(attrs.get("x")?, prim_obb, vw)?,
                region_num(attrs.get("y")?, prim_obb, vh)?,
                region_num(attrs.get("width")?, prim_obb, vw)?,
                region_num(attrs.get("height")?, prim_obb, vh)?,
            ])
        })();
        let mut pos_override: Option<usize> = None;
        match tag {
            "ColorMatrix" => {
                let values = attrs.get("values")?;
                let nums: Vec<f32> = values
                    .split(|c: char| c == ',' || c.is_whitespace())
                    .filter(|t| !t.is_empty())
                    .map(parse_finite)
                    .collect::<Option<Vec<_>>>()?;
                if nums.len() != 20 {
                    return None;
                }
                let mut m = [0.0f32; 20];
                m.copy_from_slice(&nums);
                nodes.push(ParsedFilterNode {
                    prim: FilterPrim::ColorMatrix(m),
                    inputs: vec![resolve_filter_input(
                        attrs.get("in").map(|s| s.trim()),
                        &names,
                    )?],
                    subregion: None,
                });
            }
            "ComponentTransfer" => {
                // B6#3: funcs come from this primitive's own children,
                // not the first feComponentTransfer in the filter.
                let ct_end = inner[gt + 1..]
                    .find("</feComponentTransfer>")
                    .map(|i| gt + 1 + i)
                    .unwrap_or(inner.len());
                let prim_inner = &inner[gt + 1..ct_end];
                nodes.push(ParsedFilterNode {
                    prim: FilterPrim::Transfer(parse_component_transfer(prim_inner)),
                    inputs: vec![resolve_filter_input(
                        attrs.get("in").map(|s| s.trim()),
                        &names,
                    )?],
                    subregion: None,
                });
            }
            "GaussianBlur" => {
                let sd = attrs.get("stdDeviation")?;
                // B6#23: stdDeviation may be a pair (x/y sigma -- the
                // engine stores one radius, so use the max) and 0 is
                // a legal no-op sigma that must not kill the chain.
                let sigmas: Vec<f32> = sd
                    .split(|c: char| c == ',' || c.is_whitespace())
                    .filter(|t| !t.is_empty())
                    .map(parse_finite)
                    .collect::<Option<Vec<_>>>()?;
                if sigmas.is_empty() || sigmas.iter().any(|v| *v < 0.0) {
                    return None;
                }
                let sigma = sigmas.into_iter().fold(0.0f32, f32::max);
                nodes.push(ParsedFilterNode {
                    prim: FilterPrim::Blur(sigma),
                    inputs: vec![resolve_filter_input(
                        attrs.get("in").map(|s| s.trim()),
                        &names,
                    )?],
                    subregion: None,
                });
            }
            "Offset" => {
                let dx = attrs.get("dx").and_then(|s| parse_finite(s)).unwrap_or(0.0);
                let dy = attrs.get("dy").and_then(|s| parse_finite(s)).unwrap_or(0.0);
                nodes.push(ParsedFilterNode {
                    prim: FilterPrim::Offset(dx, dy),
                    inputs: vec![resolve_filter_input(
                        attrs.get("in").map(|s| s.trim()),
                        &names,
                    )?],
                    subregion: None,
                });
            }
            "Morphology" => {
                let dilate = attrs.get("operator").is_some_and(|o| o.trim() == "dilate");
                // B6#17: an invalid radius token rejects the prim
                // instead of silently shifting the remaining values.
                let radius_vals: Vec<f32> = match attrs.get("radius") {
                    None => Vec::new(),
                    Some(v) => v
                        .split(|c: char| c == ',' || c.is_whitespace())
                        .filter(|t| !t.is_empty())
                        .map(parse_finite)
                        .collect::<Option<Vec<_>>>()?,
                };
                let rx = radius_vals.first().copied().unwrap_or(0.0).max(0.0);
                let ry = radius_vals.get(1).copied().unwrap_or(rx).max(0.0);
                nodes.push(ParsedFilterNode {
                    prim: FilterPrim::Morphology(crate::scene::Morphology {
                        op: if dilate {
                            crate::scene::MorphOp::Dilate
                        } else {
                            crate::scene::MorphOp::Erode
                        },
                        radius: [rx, ry],
                    }),
                    inputs: vec![resolve_filter_input(
                        attrs.get("in").map(|s| s.trim()),
                        &names,
                    )?],
                    subregion: None,
                });
            }
            "ConvolveMatrix" => {
                nodes.push(ParsedFilterNode {
                    prim: FilterPrim::Convolve(parse_convolve_attrs(&attrs)?),
                    inputs: vec![resolve_filter_input(
                        attrs.get("in").map(|s| s.trim()),
                        &names,
                    )?],
                    subregion: None,
                });
            }
            "Turbulence" => {
                nodes.push(ParsedFilterNode {
                    prim: FilterPrim::Turbulence(parse_turbulence_attrs(&attrs)),
                    inputs: vec![resolve_filter_input(
                        attrs.get("in").map(|s| s.trim()),
                        &names,
                    )?],
                    subregion: None,
                });
            }
            "DisplacementMap" => {
                // F-106/F-118: the map surface (in2) may differ
                // from the source surface when it is a turbulence
                // result (generated in-shader by the backends).
                // Other distinct rendered maps await named
                // surfaces and leave the chain unresolved.
                let inp = resolve_filter_input(attrs.get("in").map(|s| s.trim()), &names)?;
                let in2 = resolve_filter_input(attrs.get("in2").map(|s| s.trim()), &names)?;
                let mut disp = parse_displacement_attrs(&attrs);
                let mut inputs = vec![inp];
                if in2 != inp {
                    let map_idx = match in2 {
                        crate::scene::FilterInput::Named(i) => Some(i),
                        crate::scene::FilterInput::Previous if !nodes.is_empty() => {
                            Some(nodes.len() - 1)
                        }
                        _ => None,
                    };
                    let turb = map_idx
                        .and_then(|i| nodes.get(i))
                        .and_then(|n| match n.prim {
                            FilterPrim::Turbulence(t) => Some(t),
                            _ => None,
                        });
                    match turb {
                        Some(t) => {
                            disp.map = Some(crate::scene::DisplacementMap::Turbulence(t));
                        }
                        // F-124: any other distinct map resolves as a
                        // rendered surface input (the split assigns
                        // its slot; backends sample its channels).
                        None => {
                            inputs = vec![inp, in2];
                        }
                    }
                }
                nodes.push(ParsedFilterNode {
                    prim: FilterPrim::Displacement(disp),
                    inputs,
                    subregion: None,
                });
            }
            "DiffuseLighting" | "SpecularLighting" => {
                // F-076: alpha-heightmap lighting. Child light
                // element geometry is in surface pixels (see
                // scene::LightSource docs).
                let specular = tag == "SpecularLighting";
                let fnum =
                    |k: &str, d: f32| attrs.get(k).and_then(|s| parse_finite(s)).unwrap_or(d);
                let color = attrs
                    .get(if specular {
                        "specularColor"
                    } else {
                        "diffuseColor"
                    })
                    .and_then(|s| crate::svg::paints::parse_color(s))
                    .unwrap_or_else(|| {
                        if specular {
                            crate::color::Color::rgba(1.0, 1.0, 1.0, 1.0)
                        } else {
                            crate::color::Color::rgba(0.0, 0.0, 0.0, 1.0)
                        }
                    });
                let rest = &inner[gt + 1..];
                let (light, consumed) = parse_light_source(rest)?;
                pos_override = Some(gt + 1 + consumed);
                nodes.push(ParsedFilterNode {
                    prim: FilterPrim::Lighting(crate::scene::Lighting {
                        specular,
                        surface_scale: fnum("surfaceScale", 1.0),
                        constant: fnum(
                            if specular {
                                "specularConstant"
                            } else {
                                "diffuseConstant"
                            },
                            1.0,
                        ),
                        exponent: fnum("specularExponent", 1.0),
                        kernel_unit_length: fnum("kernelUnitLength", 1.0),
                        color,
                        light,
                    }),
                    inputs: vec![resolve_filter_input(
                        attrs.get("in").map(|s| s.trim()),
                        &names,
                    )?],
                    subregion: None,
                });
            }
            "Merge" => {
                // F-106: any number (1..=8) of feMergeNode inputs,
                // each resolved through the name table; painted in
                // document order.
                let mut raw_inputs: Vec<Option<String>> = Vec::new();
                let mut p = gt + 1;
                let close_end = loop {
                    let node_at = inner[p..].find("<feMergeNode").map(|r| p + r);
                    // B6#4: exact close tag -- "</feMerge" also matches
                    // the "</feMergeNode" prefix and truncated the merge.
                    let close_at = inner[p..].find("</feMerge>").map(|r| p + r);
                    match (node_at, close_at) {
                        (Some(n), Some(c)) if n < c => {
                            if raw_inputs.len() >= 8 {
                                return None;
                            }
                            let ngt = find_tag_gt(&inner[n..])? + n;
                            let nattrs = parse_attrs(&inner[n + 12..ngt]);
                            raw_inputs.push(nattrs.get("in").cloned());
                            p = ngt + 1;
                        }
                        (_, Some(c)) => {
                            break find_tag_gt(&inner[c..])? + c + 1;
                        }
                        _ => return None,
                    }
                };
                if raw_inputs.is_empty() {
                    return None;
                }
                let mut inputs = Vec::with_capacity(raw_inputs.len());
                for raw in &raw_inputs {
                    inputs.push(resolve_filter_input(
                        raw.as_deref().map(|s| s.trim()),
                        &names,
                    )?);
                }
                nodes.push(ParsedFilterNode {
                    prim: FilterPrim::Merge,
                    inputs,
                    subregion: None,
                });
                pos_override = Some(close_end);
            }
            "Composite" => {
                // F-106: operands resolve freely (Previous /
                // SourceGraphic / SourceAlpha / named results).
                // over->Merge (paint order in2 then in), in->ClipIn,
                // out/atop/xor/arithmetic->Composite blend prims.
                let op = attrs.get("operator").map(|s| s.trim()).unwrap_or("over");
                let inp = resolve_filter_input(attrs.get("in").map(|s| s.trim()), &names)?;
                let in2 = resolve_filter_input(attrs.get("in2").map(|s| s.trim()), &names)?;
                match op {
                    "over" => nodes.push(ParsedFilterNode {
                        prim: FilterPrim::Merge,
                        inputs: vec![in2, inp],
                        subregion: None,
                    }),
                    "in" => nodes.push(ParsedFilterNode {
                        prim: FilterPrim::ClipIn,
                        inputs: vec![inp, in2],
                        subregion: None,
                    }),
                    "out" => nodes.push(ParsedFilterNode {
                        prim: FilterPrim::Composite {
                            blend: crate::scene::BlendMode::DstOut,
                        },
                        inputs: vec![inp, in2],
                        subregion: None,
                    }),
                    "atop" => nodes.push(ParsedFilterNode {
                        prim: FilterPrim::Composite {
                            blend: crate::scene::BlendMode::SrcAtop,
                        },
                        inputs: vec![inp, in2],
                        subregion: None,
                    }),
                    "xor" => nodes.push(ParsedFilterNode {
                        prim: FilterPrim::Composite {
                            blend: crate::scene::BlendMode::Xor,
                        },
                        inputs: vec![inp, in2],
                        subregion: None,
                    }),
                    "arithmetic" => {
                        let k = |n: &str| attrs.get(n).and_then(|s| parse_finite(s)).unwrap_or(0.0);
                        nodes.push(ParsedFilterNode {
                            prim: FilterPrim::Composite {
                                blend: crate::scene::BlendMode::Arithmetic {
                                    k1: k("k1"),
                                    k2: k("k2"),
                                    k3: k("k3"),
                                    k4: k("k4"),
                                },
                            },
                            inputs: vec![inp, in2],
                            subregion: None,
                        });
                    }
                    _ => return None,
                }
            }
            "Blend" => {
                // F-106: feBlend mode normal/multiply/screen/
                // darken/lighten over (in over in2).
                let mode = attrs.get("mode").map(|s| s.trim()).unwrap_or("normal");
                let inp = resolve_filter_input(attrs.get("in").map(|s| s.trim()), &names)?;
                let in2 = resolve_filter_input(attrs.get("in2").map(|s| s.trim()), &names)?;
                match mode {
                    "normal" => nodes.push(ParsedFilterNode {
                        prim: FilterPrim::Merge,
                        inputs: vec![in2, inp],
                        subregion: None,
                    }),
                    "multiply" | "screen" | "darken" | "lighten" => {
                        let blend = match mode {
                            "multiply" => crate::scene::BlendMode::Multiply,
                            "screen" => crate::scene::BlendMode::Screen,
                            "darken" => crate::scene::BlendMode::Darken,
                            _ => crate::scene::BlendMode::Lighten,
                        };
                        nodes.push(ParsedFilterNode {
                            prim: FilterPrim::Composite { blend },
                            inputs: vec![inp, in2],
                            subregion: None,
                        });
                    }
                    _ => return None,
                }
            }
            "Flood" => {
                // F-106: flood mid-chain (region resolution mirrors
                // the single-prim flood collector, F-036).
                let mut color = attrs
                    .get("flood-color")
                    .and_then(|s| crate::svg::paints::parse_color(s))
                    .unwrap_or_else(|| crate::color::Color::rgba(0.0, 0.0, 0.0, 1.0));
                let opacity = attrs
                    .get("flood-opacity")
                    .and_then(|s| parse_finite(s))
                    .unwrap_or(1.0)
                    .clamp(0.0, 1.0);
                color.a *= opacity;
                let obb = def_attrs
                    .get("filterUnits")
                    .is_none_or(|u| u.trim() != "userSpaceOnUse");
                // F-116: feFlood's own x/y/width/height win; the
                // filter element's region is the default.
                let num = |name: &str, axis: f32, obb_default: f32, user_default: f32| {
                    attrs
                        .get(name)
                        .and_then(|s| region_num(s, obb, axis))
                        .or_else(|| def_attrs.get(name).and_then(|s| region_num(s, obb, axis)))
                        .unwrap_or(if obb { obb_default } else { user_default })
                };
                nodes.push(ParsedFilterNode {
                    prim: FilterPrim::Flood(crate::svg::SvgFlood {
                        color,
                        x: num("x", vw, -0.1, 0.0),
                        y: num("y", vh, -0.1, 0.0),
                        width: num("width", vw, 1.2, 0.0),
                        height: num("height", vh, 1.2, 0.0),
                        object_bounding_box: obb,
                    }),
                    inputs: Vec::new(),
                    subregion: None,
                });
            }
            _ => return None,
        }
        if let Some(last) = nodes.last_mut() {
            last.subregion = prim_subregion;
        }
        if let Some(result) = attrs
            .get("result")
            .map(|s| s.trim())
            .filter(|s| !s.is_empty())
        {
            names.insert(result.to_string(), nodes.len() - 1);
        }
        pos = pos_override.unwrap_or(gt + 1);
    }
    if nodes.is_empty() {
        None
    } else {
        Some(nodes)
    }
}

/// Resolve multi-primitive filter definitions into named graphs
/// (F-058; F-106 named inputs). Bakeable primitives
/// (color-matrix/component-transfer) bake into paints in order --
/// layer position relative to bakeables is approximated (see
/// apply_filter) and they ride the graph as pass-through nodes.
/// Single primitives with only implicit inputs keep their
/// existing collectors; chains resolving any explicit
/// SourceAlpha/named input route through the graph even alone.
/// The `<filter>` effects region (F-116), present only when the
/// element specified region attributes (`x`/`y`/`width`/`height`/
/// `filterUnits`); defaults mirror the SVG initial values.
fn parse_filter_region(
    attrs: &HashMap<String, String>,
    viewport: (f32, f32),
) -> Option<crate::scene::FilterRegion> {
    let specified = ["x", "y", "width", "height", "filterUnits"]
        .iter()
        .any(|k| attrs.contains_key(*k));
    if !specified {
        return None;
    }
    let (vw, vh) = viewport;
    let obb = attrs
        .get("filterUnits")
        .is_none_or(|u| u.trim() != "userSpaceOnUse");
    let num = |name: &str, axis: f32, obb_default: f32, user_default: f32| {
        attrs
            .get(name)
            .and_then(|s| region_num(s, obb, axis))
            .unwrap_or(if obb { obb_default } else { user_default })
    };
    Some(crate::scene::FilterRegion {
        x: num("x", vw, -0.1, 0.0),
        y: num("y", vh, -0.1, 0.0),
        width: num("width", vw, 1.2, 0.0),
        height: num("height", vh, 1.2, 0.0),
        object_bounding_box: obb,
    })
}

pub(crate) fn collect_filter_chains(
    uses: &HashMap<String, UseDef>,
    viewport: (f32, f32),
) -> HashMap<String, ParsedFilterGraph> {
    let mut out: HashMap<String, ParsedFilterGraph> = HashMap::new();
    for (id, def) in uses {
        if def.tag != "filter" {
            continue;
        }
        let Some(prims) = scan_filter_primitives(&def.inner, &def.attrs, viewport) else {
            continue;
        };
        // F-076: a lone lighting prim has no single-field collector,
        // so it resolves through the chain map as a 1-prim chain.
        // F-106: lone prims with explicit SourceAlpha/named inputs
        // likewise need the graph (single-field slots cannot
        // express them).
        let explicit = prims.iter().any(|n| {
            n.inputs.iter().any(|i| {
                matches!(
                    i,
                    crate::scene::FilterInput::SourceAlpha | crate::scene::FilterInput::Named(_)
                )
            })
        });
        if prims.len() < 2
            && !explicit
            && !matches!(
                prims.first().map(|n| &n.prim),
                Some(FilterPrim::Lighting(_))
            )
        {
            continue;
        }
        // F-066: multi-layer-prim chains resolve (ordered nested
        // layers in the split); bakeable position still bakes.
        // F-116: the filter effects region rides the graph.
        out.insert(
            id.clone(),
            ParsedFilterGraph {
                nodes: prims,
                region: parse_filter_region(&def.attrs, viewport),
                primitive_units_object_bounding_box: primitive_units_obb(&def.attrs),
            },
        );
    }
    out
}

/// Resolve `<filter>` definitions holding exactly one `feFlood` or one
/// `feOffset` (F-036). Region geometry for floods follows the SVG
/// initial values (-10%/-10%/120%/120% of the bbox for objectBoundingBox).
pub(crate) fn collect_filter_extras(
    uses: &HashMap<String, UseDef>,
    viewport: (f32, f32),
) -> HashMap<String, SvgFilterExtra> {
    let mut out: HashMap<String, SvgFilterExtra> = HashMap::new();
    let (vw, vh) = viewport;
    for (id, def) in uses {
        if def.tag != "filter" {
            continue;
        }
        // Exactly one primitive; comments/CDATA are stripped and
        // child elements (feFunc*, feMergeNode, light sources) do not
        // count as primitives (F-040/B6#8).
        let stripped = strip_comments_cdata(&def.inner);
        if count_filter_primitives(&stripped) != 1 {
            continue;
        }
        if let Some(at) = stripped.find("<feFlood") {
            let rest = &stripped[at + "<feFlood".len()..];
            let Some(gt) = find_tag_gt(rest) else {
                continue;
            };
            let attrs = parse_attrs(&rest[..gt]);
            let mut color = attrs
                .get("flood-color")
                .and_then(|s| crate::svg::paints::parse_color(s))
                .unwrap_or_else(|| crate::color::Color::rgba(0.0, 0.0, 0.0, 1.0));
            let opacity = attrs
                .get("flood-opacity")
                .and_then(|s| parse_finite(s))
                .unwrap_or(1.0)
                .clamp(0.0, 1.0);
            color.a *= opacity;
            let obb = def
                .attrs
                .get("filterUnits")
                .is_none_or(|u| u.trim() != "userSpaceOnUse");
            let num = |name: &str, axis: f32, obb_default: f32, user_default: f32| {
                def.attrs
                    .get(name)
                    .and_then(|s| region_num(s, obb, axis))
                    .unwrap_or(if obb { obb_default } else { user_default })
            };
            out.insert(
                id.clone(),
                SvgFilterExtra::Flood(crate::svg::SvgFlood {
                    color,
                    x: num("x", vw, -0.1, 0.0),
                    y: num("y", vh, -0.1, 0.0),
                    width: num("width", vw, 1.2, 0.0),
                    height: num("height", vh, 1.2, 0.0),
                    object_bounding_box: obb,
                }),
            );
        } else if stripped.contains("<feComponentTransfer") {
            out.insert(
                id.clone(),
                SvgFilterExtra::Transfer(parse_component_transfer(&stripped)),
            );
        } else if let Some(at) = stripped.find("<feMorphology") {
            let rest = &stripped[at + "<feMorphology".len()..];
            let Some(gt) = find_tag_gt(rest) else {
                continue;
            };
            let attrs = parse_attrs(&rest[..gt]);
            let dilate = attrs.get("operator").is_some_and(|o| o.trim() == "dilate");
            // B6#17: invalid radius tokens reject instead of shifting.
            let radius_vals: Vec<f32> = match attrs.get("radius") {
                None => Vec::new(),
                Some(v) => match v
                    .split(|c: char| c == ',' || c.is_whitespace())
                    .filter(|t| !t.is_empty())
                    .map(parse_finite)
                    .collect::<Option<Vec<_>>>()
                {
                    Some(vals) => vals,
                    None => continue,
                },
            };
            let rx = radius_vals.first().copied().unwrap_or(0.0).max(0.0);
            let ry = radius_vals.get(1).copied().unwrap_or(rx).max(0.0);
            out.insert(
                id.clone(),
                SvgFilterExtra::Morphology(crate::scene::Morphology {
                    op: if dilate {
                        crate::scene::MorphOp::Dilate
                    } else {
                        crate::scene::MorphOp::Erode
                    },
                    radius: [rx, ry],
                }),
            );
        } else if let Some(at) = stripped.find("<feConvolveMatrix") {
            let rest = &stripped[at + "<feConvolveMatrix".len()..];
            if let Some(gt) = find_tag_gt(rest) {
                let attrs = parse_attrs(&rest[..gt]);
                if let Some(c) = parse_convolve_attrs(&attrs) {
                    out.insert(id.clone(), SvgFilterExtra::Convolve(c));
                }
            }
        } else if let Some(at) = stripped.find("<feTurbulence") {
            let rest = &stripped[at + "<feTurbulence".len()..];
            if let Some(gt) = find_tag_gt(rest) {
                let attrs = parse_attrs(&rest[..gt]);
                out.insert(
                    id.clone(),
                    SvgFilterExtra::Turbulence(parse_turbulence_attrs(&attrs)),
                );
            }
        } else if let Some(at) = stripped.find("<feDisplacementMap") {
            let rest = &stripped[at + "<feDisplacementMap".len()..];
            if let Some(gt) = find_tag_gt(rest) {
                let attrs = parse_attrs(&rest[..gt]);
                out.insert(
                    id.clone(),
                    SvgFilterExtra::Displacement(parse_displacement_attrs(&attrs)),
                );
            }
        } else if let Some(at) = stripped.find("<feOffset") {
            let rest = &stripped[at + "<feOffset".len()..];
            let Some(gt) = find_tag_gt(rest) else {
                continue;
            };
            let attrs = parse_attrs(&rest[..gt]);
            let dx = attrs.get("dx").and_then(|s| parse_finite(s)).unwrap_or(0.0);
            let dy = attrs.get("dy").and_then(|s| parse_finite(s)).unwrap_or(0.0);
            out.insert(id.clone(), SvgFilterExtra::Offset(dx, dy));
        }
    }
    out
}

/// Resolve an element's `filter` flood paint, if any.
pub(super) fn resolve_flood_ref(
    attrs: &HashMap<String, String>,
    extras: &HashMap<String, SvgFilterExtra>,
) -> Option<crate::svg::SvgFlood> {
    let id = fragment_id(attrs.get("filter")?)?;
    match extras.get(id) {
        Some(SvgFilterExtra::Flood(f)) => Some(f.clone()),
        _ => None,
    }
}

/// Resolve an element's `filter` offset, if any.
pub(super) fn resolve_offset_ref(
    attrs: &HashMap<String, String>,
    extras: &HashMap<String, SvgFilterExtra>,
) -> Option<(f32, f32)> {
    let id = fragment_id(attrs.get("filter")?)?;
    match extras.get(id) {
        Some(SvgFilterExtra::Offset(dx, dy)) => Some((*dx, *dy)),
        _ => None,
    }
}

/// Parse the feFuncR/G/B/A children of a single `feComponentTransfer`
/// (F-040). Missing funcs are identity (the spec default); table/
/// discrete with an empty or malformed value list degrade that channel
/// to identity (usvg parity). Numeric params fall back to the spec
/// defaults (linear: slope 1/intercept 0; gamma: 1/1/0).
fn parse_component_transfer(inner: &str) -> [crate::svg::paints::TransferFn; 4] {
    use crate::svg::paints::TransferFn;
    let num_list = |v: &str| -> Option<Vec<f32>> {
        let parsed: Vec<Option<f32>> = v
            .split(|c: char| c == ',' || c.is_whitespace())
            .filter(|t| !t.is_empty())
            .map(parse_finite)
            .collect();
        parsed.into_iter().collect()
    };
    let func = |tag: &str| -> TransferFn {
        let Some(at) = inner.find(tag) else {
            return TransferFn::Identity;
        };
        let rest = &inner[at + tag.len()..];
        let Some(gt) = find_tag_gt(rest) else {
            return TransferFn::Identity;
        };
        let attrs = parse_attrs(&rest[..gt]);
        let num = |name: &str, default: f32| {
            attrs
                .get(name)
                .and_then(|s| parse_finite(s))
                .unwrap_or(default)
        };
        match attrs.get("type").map(|t| t.trim()).unwrap_or("identity") {
            "linear" => TransferFn::Linear {
                slope: num("slope", 1.0),
                intercept: num("intercept", 0.0),
            },
            "gamma" => TransferFn::Gamma {
                amplitude: num("amplitude", 1.0),
                exponent: num("exponent", 1.0),
                offset: num("offset", 0.0),
            },
            "table" | "discrete" => {
                let is_table = attrs.get("type").map(|t| t.trim()) == Some("table");
                match attrs.get("tableValues").and_then(|v| num_list(v)) {
                    Some(values) if !values.is_empty() => {
                        if is_table {
                            TransferFn::Table(values)
                        } else {
                            TransferFn::Discrete(values)
                        }
                    }
                    _ => TransferFn::Identity,
                }
            }
            _ => TransferFn::Identity,
        }
    };
    [
        func("<feFuncR"),
        func("<feFuncG"),
        func("<feFuncB"),
        func("<feFuncA"),
    ]
}

/// Resolve an element's `filter` turbulence, if any (F-060).
pub(super) fn resolve_turbulence_ref(
    attrs: &HashMap<String, String>,
    extras: &HashMap<String, SvgFilterExtra>,
) -> Option<crate::scene::Turbulence> {
    let id = fragment_id(attrs.get("filter")?)?;
    match extras.get(id) {
        Some(SvgFilterExtra::Turbulence(t)) => Some(*t),
        _ => None,
    }
}

/// Resolve an element's `filter` displacement, if any (F-060).
pub(super) fn resolve_displacement_ref(
    attrs: &HashMap<String, String>,
    extras: &HashMap<String, SvgFilterExtra>,
) -> Option<crate::scene::Displacement> {
    let id = fragment_id(attrs.get("filter")?)?;
    match extras.get(id) {
        Some(SvgFilterExtra::Displacement(d)) => Some(*d),
        _ => None,
    }
}

/// Resolve an element's `filter` morphology, if any (F-054).
pub(super) fn resolve_morphology_ref(
    attrs: &HashMap<String, String>,
    extras: &HashMap<String, SvgFilterExtra>,
) -> Option<crate::scene::Morphology> {
    let id = fragment_id(attrs.get("filter")?)?;
    match extras.get(id) {
        Some(SvgFilterExtra::Morphology(m)) => Some(*m),
        _ => None,
    }
}

/// Resolve an element's `filter` convolve kernel, if any (F-055).
pub(super) fn resolve_convolve_ref(
    attrs: &HashMap<String, String>,
    extras: &HashMap<String, SvgFilterExtra>,
) -> Option<crate::scene::Convolve> {
    let id = fragment_id(attrs.get("filter")?)?;
    match extras.get(id) {
        Some(SvgFilterExtra::Convolve(c)) => Some(*c),
        _ => None,
    }
}

/// Resolve `<filter>` definitions holding exactly one `feGaussianBlur`
/// (F-035): returns the stdDeviation sigma first value. Filters mixing
/// primitives do not resolve (same subset rule as color matrices).
pub(crate) fn collect_gaussian_blurs(uses: &HashMap<String, UseDef>) -> HashMap<String, f32> {
    let mut out: HashMap<String, f32> = HashMap::new();
    for (id, def) in uses {
        // B6#8/B6#23: stripped count (excluding primitive children);
        // paired stdDeviation uses the max sigma and 0 is a legal
        // no-op sigma.
        let stripped = strip_comments_cdata(&def.inner);
        if def.tag != "filter" || count_filter_primitives(&stripped) != 1 {
            continue;
        }
        let Some(at) = stripped.find("<feGaussianBlur") else {
            continue;
        };
        let rest = &stripped[at + "<feGaussianBlur".len()..];
        let Some(gt) = find_tag_gt(rest) else {
            continue;
        };
        let attrs = parse_attrs(&rest[..gt]);
        let Some(sd) = attrs.get("stdDeviation") else {
            continue;
        };
        let sigmas: Option<Vec<f32>> = sd
            .split(|c: char| c == ',' || c.is_whitespace())
            .filter(|t| !t.is_empty())
            .map(parse_finite)
            .collect();
        if let Some(sigmas) = sigmas.filter(|v| !v.is_empty() && v.iter().all(|x| *x >= 0.0)) {
            out.insert(id.clone(), sigmas.into_iter().fold(0.0f32, f32::max));
        }
    }
    out
}

/// Resolve an element's `filter` blur sigma, if any.
pub(super) fn resolve_blur_ref(
    attrs: &HashMap<String, String>,
    blurs: &HashMap<String, f32>,
) -> Option<f32> {
    let id = fragment_id(attrs.get("filter")?)?;
    blurs.get(id).copied()
}

/// Resolve `<filter>` definitions holding exactly one `feColorMatrix`
/// (F-027, the first filter slice): matrix values are baked into shape
/// paints at parse time. Filters with any other primitive (or a malformed
/// matrix) do not resolve -- the shape paints unfiltered, like a missing
/// gradient. This bake path ignores filter regions; the chain path
/// honors them (F-116).
pub(crate) fn collect_color_matrices(uses: &HashMap<String, UseDef>) -> HashMap<String, [f32; 20]> {
    let mut out: HashMap<String, [f32; 20]> = HashMap::new();
    for (id, def) in uses {
        if def.tag != "filter" {
            continue;
        }
        // Exactly one filter primitive, and it must be feColorMatrix.
        // B6#8: comments/CDATA stripped; primitive child tags excluded.
        let stripped = strip_comments_cdata(&def.inner);
        if count_filter_primitives(&stripped) != 1 {
            continue;
        }
        let Some(at) = stripped.find("<feColorMatrix") else {
            continue;
        };
        let rest = &stripped[at + "<feColorMatrix".len()..];
        let Some(gt) = find_tag_gt(rest) else {
            continue;
        };
        let attrs = parse_attrs(&rest[..gt]);
        let Some(values) = attrs.get("values") else {
            continue;
        };
        let parsed: Vec<Option<f32>> = values
            .split(|c: char| c == ',' || c.is_whitespace())
            .filter(|t| !t.is_empty())
            .map(parse_finite)
            .collect();
        let nums: Option<Vec<f32>> = parsed.into_iter().collect();
        if let Some(nums) = nums.filter(|n| n.len() == 20) {
            let mut m = [0.0f32; 20];
            m.copy_from_slice(&nums);
            out.insert(id.clone(), m);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn filter_def(inner: &str) -> UseDef {
        UseDef {
            tag: "filter".to_string(),
            attrs: HashMap::new(),
            markup: String::new(),
            inner: inner.to_string(),
        }
    }

    #[test]
    fn test_filter_primitive_count_excludes_child_tags_and_markup() {
        // B6#8: lighting children and other primitive children are not
        // filter primitives; comments/CDATA never contribute.
        for body in [
            r##"<feDiffuseLighting diffuseColor="#fff"><feDistantLight azimuth="45" elevation="60"/></feDiffuseLighting>"##,
            r##"<feSpecularLighting specularConstant="0.5"><fePointLight x="1" y="2" z="3"/></feSpecularLighting>"##,
            r##"<feSpecularLighting><feSpotLight x="1" y="2" z="3"/></feSpecularLighting>"##,
            r##"<feGaussianBlur stdDeviation="2"/><!-- <feColorMatrix values="0"/><fePointLight/> -->"##,
            r##"<feColorMatrix type="saturate" values="0"/><![CDATA[<feDistantLight/><feFuncR/>]]>"##,
            r##"<feComponentTransfer><feFuncR type="linear" slope="1"/><feFuncG/></feComponentTransfer>"##,
            r##"<feMerge><feMergeNode in="SourceGraphic"/><feMergeNode in="SourceGraphic"/></feMerge>"##,
        ] {
            let stripped = strip_comments_cdata(body);
            assert_eq!(count_filter_primitives(&stripped), 1, "body: {body}");
        }
        assert_eq!(
            count_filter_primitives("<feGaussianBlur/><feColorMatrix/>"),
            2
        );
        assert_eq!(count_filter_primitives(""), 0);
    }

    #[test]
    fn test_single_primitive_collectors_with_lighting_and_markup() {
        let mut uses = HashMap::new();
        uses.insert(
            "blur".to_string(),
            filter_def(
                r##"<feGaussianBlur stdDeviation="2 4"/><!-- <feColorMatrix values="0"/> --><![CDATA[<fePointLight/>]]>"##,
            ),
        );
        uses.insert(
            "matrix".to_string(),
            filter_def(
                r##"<feColorMatrix type="matrix" values="1 0 0 0 0 0 1 0 0 0 0 0 1 0 0 0 0 0 1 0"/><![CDATA[<feSpotLight/>]]><!-- <feGaussianBlur/> -->"##,
            ),
        );
        uses.insert(
            "light".to_string(),
            filter_def(
                r##"<feDiffuseLighting diffuseColor="#ffffff"><feDistantLight azimuth="45" elevation="60"/></feDiffuseLighting>"##,
            ),
        );
        uses.insert(
            "flood".to_string(),
            filter_def(
                r##"<feFlood flood-color="#00ff00"/><!-- <feFlood flood-color="#ff0000"/> -->"##,
            ),
        );

        let blurs = collect_gaussian_blurs(&uses);
        assert_eq!(blurs.get("blur"), Some(&4.0));
        assert!(!blurs.contains_key("light"));

        let matrices = collect_color_matrices(&uses);
        let m = matrices.get("matrix").expect("single feColorMatrix");
        assert_eq!(m[0], 1.0);
        assert_eq!(m[6], 1.0);

        let extras = collect_filter_extras(&uses, (100.0, 100.0));
        assert!(matches!(
            extras.get("flood"),
            Some(SvgFilterExtra::Flood(_))
        ));
        assert!(!extras.contains_key("light"));
    }
}

// Filter-chain/element parsing lives in `filters.rs` (WP-19 split).
