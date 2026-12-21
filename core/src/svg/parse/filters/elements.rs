//! SVG element tree and text-run parsing (split from
//! `filters.rs`, WP-19 pure move).

use super::*;

#[allow(clippy::too_many_arguments)] // walker state: source, sink, caps, inheritance, use index + styles
pub(crate) fn parse_elements(
    xml: &str,
    elements: &mut Vec<SvgElement>,
    _defs: &HashMap<String, Gradient>,
    depth: usize,
    count: &mut usize,
    inh: Inherited,
    uses: &HashMap<String, UseDef>,
    chain: &mut Vec<String>,
    clips: &HashMap<String, crate::svg::SvgClip>,
    markers: &HashMap<String, MarkerDef>,
    patterns: &HashMap<String, crate::svg::SvgPattern>,
    filters: &HashMap<String, [f32; 20]>,
    masks: &HashMap<String, crate::svg::SvgMask>,
    blurs: &HashMap<String, f32>,
    extras: &HashMap<String, SvgFilterExtra>,
    styles: &[StyleRule],
    chains: &HashMap<String, ParsedFilterGraph>,
    use_budget: &mut usize,
) -> Result<(), crate::svg::SvgError> {
    // F-222 (eval D-16): over-deep nesting flattens into the parent
    // (see the <g> arm) instead of failing the whole document; the
    // clamp keeps recursion stack-bounded on the parse worker.
    let depth = depth.min(MAX_GROUP_DEPTH);
    // Simple tag-by-tag parser
    let mut pos = 0;
    // Element-sibling tracking for structural selectors (F-145):
    // index + previous-sibling snapshot within this parent context.
    let mut sibling_index: usize = 0;
    let mut siblings_so_far: Vec<crate::svg::paints::AncestorInfo> = Vec::new();
    let bytes = xml.as_bytes();

    while pos < bytes.len() {
        let tag_start = match xml[pos..].find('<') {
            Some(i) => pos + i,
            None => break,
        };

        // Skip comments and processing instructions wholesale so
        // '<' inside them is never mistaken for markup (B6#1/#8).
        if xml[tag_start..].starts_with("<!--") {
            match xml[tag_start + 4..].find("-->") {
                Some(e) => {
                    pos = tag_start + 4 + e + 3;
                    continue;
                }
                None => break,
            }
        }
        if xml[tag_start..].starts_with("<?") {
            match xml[tag_start + 2..].find("?>") {
                Some(e) => {
                    pos = tag_start + 2 + e + 2;
                    continue;
                }
                None => break,
            }
        }

        // CDATA sections between elements carry no markup; their
        // text content is consumed by the text-run parser when it
        // appears inside <text>. Skip the whole section here so a
        // '<' or '>' inside it cannot be mistaken for a tag.
        if xml[tag_start..].starts_with("<![CDATA[") {
            match xml[tag_start + 9..].find("]]>") {
                Some(end) => pos = tag_start + 9 + end + 3,
                None => break,
            }
            continue;
        }

        let after_lt = tag_start + 1;
        if after_lt >= bytes.len() {
            break;
        }

        if xml[after_lt..].starts_with('/') {
            pos = after_lt + 1;
            continue;
        }

        let tag_end = match find_tag_gt(&xml[after_lt..]) {
            Some(i) => after_lt + i,
            None => break,
        };

        let tag_content = &xml[after_lt..tag_end];
        let tag_name_end = tag_content
            .find(|c: char| c.is_whitespace())
            .unwrap_or(tag_content.len());
        let tag_name = &tag_content[..tag_name_end];

        let attrs_str = &tag_content[tag_name_end..];
        let mut attrs = parse_attrs(attrs_str);
        let self_info = crate::svg::paints::AncestorInfo {
            tag: tag_name.to_ascii_lowercase(),
            id: attrs.get("id").cloned().unwrap_or_default(),
            classes: attrs
                .get("class")
                .map(|c| c.split_whitespace().map(String::from).collect())
                .unwrap_or_default(),
            // Attrs snapshot is only read by CSS matching; with no
            // style rules, skip the per-element HashMap clone.
            attrs: if styles.is_empty() {
                std::collections::HashMap::new()
            } else {
                attrs.clone()
            },
            sibling_index,
            prev_siblings: if styles.is_empty() {
                std::rc::Rc::new(Vec::new())
            } else {
                std::rc::Rc::new(siblings_so_far.clone())
            },
        };
        // F-057: <style> rules + inline style merge over presentation
        // attributes before inheritance is computed. Skipped fast
        // path: no rules and no inline style to merge.
        if !styles.is_empty() || attrs.contains_key("style") {
            apply_css(&mut attrs, tag_name, styles, &inh.ancestors, &self_info);
        }
        // The document-root <svg> is this loop's context element,
        // not a sibling of its children: don't count it.
        let is_doc_root_svg = tag_name == "svg" && sibling_index == 0 && siblings_so_far.is_empty();
        if !is_doc_root_svg {
            sibling_index += 1;
        }
        if !styles.is_empty() && !is_doc_root_svg {
            siblings_so_far.push(crate::svg::paints::AncestorInfo {
                prev_siblings: std::rc::Rc::new(Vec::new()),
                ..self_info.clone()
            });
        }
        // Child context: own presentation attributes override for this
        // element and its subtree. Leaf painters read `child_inh` only.
        // `Inherited` is not `Copy` (dash arrays own a Vec), so the loop
        // binding must not consume the parent context.
        let mut elem_inh = inh.clone();
        elem_inh.cur_sibling_index = sibling_index.saturating_sub(1);
        elem_inh.cur_prev_siblings = self_info.prev_siblings.clone();
        let child_inh = elem_inh.child(tag_name, &attrs);

        match tag_name {
            "rect" => {
                if let Some(mut shape) = parse_svg_rect(&attrs, _defs, child_inh.clone()) {
                    shape.clip = resolve_clip_ref(&attrs, clips);
                    if let Some(pat) = resolve_pattern_ref(&attrs, patterns) {
                        shape.fill = None;
                        shape.fill_gradient = None;
                        shape.fill_pattern = Some(pat);
                    }
                    if let Some(pat) = resolve_stroke_pattern_ref(&attrs, patterns) {
                        shape.stroke_pattern = Some(pat);
                    }
                    apply_filter(&mut shape, &attrs, filters, extras, chains);
                    if let Some(m) = resolve_mask_ref(&attrs, masks) {
                        shape.mask = Some(m);
                    }
                    shape.blur = resolve_blur_ref(&attrs, blurs);
                    shape.flood = resolve_flood_ref(&attrs, extras);
                    shape.filter_offset = resolve_offset_ref(&attrs, extras);
                    shape.morphology = resolve_morphology_ref(&attrs, extras);
                    shape.convolve = resolve_convolve_ref(&attrs, extras);
                    shape.turbulence = resolve_turbulence_ref(&attrs, extras);
                    shape.displacement = resolve_displacement_ref(&attrs, extras);
                    apply_chain_to_shape(&mut shape, &attrs, chains);
                    *count += 1;
                    if *count > MAX_SVG_ELEMENTS {
                        if *count == MAX_SVG_ELEMENTS + 1 {
                            crate::bitras_warn!("[bitras/svg] element count exceeds {MAX_SVG_ELEMENTS}; remaining elements skipped");
                        }
                        pos = tag_end + 1;
                        continue;
                    }
                    elements.push(SvgElement::Shape(shape.clone()));
                    append_marker_instances(
                        elements, &shape, &attrs, &child_inh, markers, uses, _defs, clips,
                        patterns, filters, masks, blurs, extras, styles, chains, depth, count,
                    )?;
                }
            }
            "circle" => {
                if let Some(mut shape) = parse_svg_circle(&attrs, _defs, child_inh.clone()) {
                    shape.clip = resolve_clip_ref(&attrs, clips);
                    if let Some(pat) = resolve_pattern_ref(&attrs, patterns) {
                        shape.fill = None;
                        shape.fill_gradient = None;
                        shape.fill_pattern = Some(pat);
                    }
                    if let Some(pat) = resolve_stroke_pattern_ref(&attrs, patterns) {
                        shape.stroke_pattern = Some(pat);
                    }
                    apply_filter(&mut shape, &attrs, filters, extras, chains);
                    if let Some(m) = resolve_mask_ref(&attrs, masks) {
                        shape.mask = Some(m);
                    }
                    shape.blur = resolve_blur_ref(&attrs, blurs);
                    shape.flood = resolve_flood_ref(&attrs, extras);
                    shape.filter_offset = resolve_offset_ref(&attrs, extras);
                    shape.morphology = resolve_morphology_ref(&attrs, extras);
                    shape.convolve = resolve_convolve_ref(&attrs, extras);
                    shape.turbulence = resolve_turbulence_ref(&attrs, extras);
                    shape.displacement = resolve_displacement_ref(&attrs, extras);
                    apply_chain_to_shape(&mut shape, &attrs, chains);
                    *count += 1;
                    if *count > MAX_SVG_ELEMENTS {
                        if *count == MAX_SVG_ELEMENTS + 1 {
                            crate::bitras_warn!("[bitras/svg] element count exceeds {MAX_SVG_ELEMENTS}; remaining elements skipped");
                        }
                        pos = tag_end + 1;
                        continue;
                    }
                    elements.push(SvgElement::Shape(shape.clone()));
                    append_marker_instances(
                        elements, &shape, &attrs, &child_inh, markers, uses, _defs, clips,
                        patterns, filters, masks, blurs, extras, styles, chains, depth, count,
                    )?;
                }
            }
            "ellipse" => {
                if let Some(mut shape) = parse_svg_ellipse(&attrs, _defs, child_inh.clone()) {
                    shape.clip = resolve_clip_ref(&attrs, clips);
                    if let Some(pat) = resolve_pattern_ref(&attrs, patterns) {
                        shape.fill = None;
                        shape.fill_gradient = None;
                        shape.fill_pattern = Some(pat);
                    }
                    if let Some(pat) = resolve_stroke_pattern_ref(&attrs, patterns) {
                        shape.stroke_pattern = Some(pat);
                    }
                    apply_filter(&mut shape, &attrs, filters, extras, chains);
                    if let Some(m) = resolve_mask_ref(&attrs, masks) {
                        shape.mask = Some(m);
                    }
                    shape.blur = resolve_blur_ref(&attrs, blurs);
                    shape.flood = resolve_flood_ref(&attrs, extras);
                    shape.filter_offset = resolve_offset_ref(&attrs, extras);
                    shape.morphology = resolve_morphology_ref(&attrs, extras);
                    shape.convolve = resolve_convolve_ref(&attrs, extras);
                    shape.turbulence = resolve_turbulence_ref(&attrs, extras);
                    shape.displacement = resolve_displacement_ref(&attrs, extras);
                    apply_chain_to_shape(&mut shape, &attrs, chains);
                    *count += 1;
                    if *count > MAX_SVG_ELEMENTS {
                        if *count == MAX_SVG_ELEMENTS + 1 {
                            crate::bitras_warn!("[bitras/svg] element count exceeds {MAX_SVG_ELEMENTS}; remaining elements skipped");
                        }
                        pos = tag_end + 1;
                        continue;
                    }
                    elements.push(SvgElement::Shape(shape.clone()));
                    append_marker_instances(
                        elements, &shape, &attrs, &child_inh, markers, uses, _defs, clips,
                        patterns, filters, masks, blurs, extras, styles, chains, depth, count,
                    )?;
                }
            }
            "line" => {
                if let Some(mut shape) = parse_svg_line(&attrs, _defs, child_inh.clone()) {
                    shape.clip = resolve_clip_ref(&attrs, clips);
                    if let Some(pat) = resolve_pattern_ref(&attrs, patterns) {
                        shape.fill = None;
                        shape.fill_gradient = None;
                        shape.fill_pattern = Some(pat);
                    }
                    if let Some(pat) = resolve_stroke_pattern_ref(&attrs, patterns) {
                        shape.stroke_pattern = Some(pat);
                    }
                    apply_filter(&mut shape, &attrs, filters, extras, chains);
                    if let Some(m) = resolve_mask_ref(&attrs, masks) {
                        shape.mask = Some(m);
                    }
                    shape.blur = resolve_blur_ref(&attrs, blurs);
                    shape.flood = resolve_flood_ref(&attrs, extras);
                    shape.filter_offset = resolve_offset_ref(&attrs, extras);
                    shape.morphology = resolve_morphology_ref(&attrs, extras);
                    shape.convolve = resolve_convolve_ref(&attrs, extras);
                    shape.turbulence = resolve_turbulence_ref(&attrs, extras);
                    shape.displacement = resolve_displacement_ref(&attrs, extras);
                    apply_chain_to_shape(&mut shape, &attrs, chains);
                    *count += 1;
                    if *count > MAX_SVG_ELEMENTS {
                        if *count == MAX_SVG_ELEMENTS + 1 {
                            crate::bitras_warn!("[bitras/svg] element count exceeds {MAX_SVG_ELEMENTS}; remaining elements skipped");
                        }
                        pos = tag_end + 1;
                        continue;
                    }
                    elements.push(SvgElement::Shape(shape.clone()));
                    append_marker_instances(
                        elements, &shape, &attrs, &child_inh, markers, uses, _defs, clips,
                        patterns, filters, masks, blurs, extras, styles, chains, depth, count,
                    )?;
                }
            }
            "path" => {
                if let Some(mut shape) = parse_svg_path(&attrs, _defs, child_inh.clone())? {
                    shape.clip = resolve_clip_ref(&attrs, clips);
                    if let Some(pat) = resolve_pattern_ref(&attrs, patterns) {
                        shape.fill = None;
                        shape.fill_gradient = None;
                        shape.fill_pattern = Some(pat);
                    }
                    if let Some(pat) = resolve_stroke_pattern_ref(&attrs, patterns) {
                        shape.stroke_pattern = Some(pat);
                    }
                    apply_filter(&mut shape, &attrs, filters, extras, chains);
                    if let Some(m) = resolve_mask_ref(&attrs, masks) {
                        shape.mask = Some(m);
                    }
                    shape.blur = resolve_blur_ref(&attrs, blurs);
                    shape.flood = resolve_flood_ref(&attrs, extras);
                    shape.filter_offset = resolve_offset_ref(&attrs, extras);
                    shape.morphology = resolve_morphology_ref(&attrs, extras);
                    shape.convolve = resolve_convolve_ref(&attrs, extras);
                    shape.turbulence = resolve_turbulence_ref(&attrs, extras);
                    shape.displacement = resolve_displacement_ref(&attrs, extras);
                    apply_chain_to_shape(&mut shape, &attrs, chains);
                    *count += 1;
                    if *count > MAX_SVG_ELEMENTS {
                        if *count == MAX_SVG_ELEMENTS + 1 {
                            crate::bitras_warn!("[bitras/svg] element count exceeds {MAX_SVG_ELEMENTS}; remaining elements skipped");
                        }
                        pos = tag_end + 1;
                        continue;
                    }
                    elements.push(SvgElement::Shape(shape.clone()));
                    append_marker_instances(
                        elements, &shape, &attrs, &child_inh, markers, uses, _defs, clips,
                        patterns, filters, masks, blurs, extras, styles, chains, depth, count,
                    )?;
                }
            }
            "polygon" | "polyline" => {
                if let Some(mut shape) =
                    parse_svg_polygon(&attrs, _defs, child_inh.clone(), tag_name == "polygon")
                {
                    shape.clip = resolve_clip_ref(&attrs, clips);
                    if let Some(pat) = resolve_pattern_ref(&attrs, patterns) {
                        shape.fill = None;
                        shape.fill_gradient = None;
                        shape.fill_pattern = Some(pat);
                    }
                    if let Some(pat) = resolve_stroke_pattern_ref(&attrs, patterns) {
                        shape.stroke_pattern = Some(pat);
                    }
                    apply_filter(&mut shape, &attrs, filters, extras, chains);
                    if let Some(m) = resolve_mask_ref(&attrs, masks) {
                        shape.mask = Some(m);
                    }
                    shape.blur = resolve_blur_ref(&attrs, blurs);
                    shape.flood = resolve_flood_ref(&attrs, extras);
                    shape.filter_offset = resolve_offset_ref(&attrs, extras);
                    shape.morphology = resolve_morphology_ref(&attrs, extras);
                    shape.convolve = resolve_convolve_ref(&attrs, extras);
                    shape.turbulence = resolve_turbulence_ref(&attrs, extras);
                    shape.displacement = resolve_displacement_ref(&attrs, extras);
                    apply_chain_to_shape(&mut shape, &attrs, chains);
                    *count += 1;
                    if *count > MAX_SVG_ELEMENTS {
                        if *count == MAX_SVG_ELEMENTS + 1 {
                            crate::bitras_warn!("[bitras/svg] element count exceeds {MAX_SVG_ELEMENTS}; remaining elements skipped");
                        }
                        pos = tag_end + 1;
                        continue;
                    }
                    elements.push(SvgElement::Shape(shape.clone()));
                    append_marker_instances(
                        elements, &shape, &attrs, &child_inh, markers, uses, _defs, clips,
                        patterns, filters, masks, blurs, extras, styles, chains, depth, count,
                    )?;
                }
            }
            "g" => {
                // B6#1: locate the matching </g> with the shared
                // quote/comment/CDATA-aware scanner (self-closing
                // <g/> is an empty group, not a scan to EOF).
                let self_closing = tag_content.trim_end().ends_with('/');
                let group_start = tag_end + 1;
                let (group_end, past_close) = if self_closing {
                    (group_start, group_start)
                } else {
                    match find_close_past(xml, group_start, "g") {
                        Some((close_start, past)) => (close_start, past),
                        None => (bytes.len(), bytes.len()),
                    }
                };
                let inner_xml = &xml[group_start..group_end];
                if depth + 1 >= MAX_GROUP_DEPTH {
                    // F-222 (eval D-16): flatten over-deep groups into
                    // the parent instead of failing the document; the
                    // group's own paint/transform drops.
                    if depth + 1 == MAX_GROUP_DEPTH {
                        crate::bitras_warn!("[bitras/svg] group nesting exceeds {MAX_GROUP_DEPTH}; deeper groups flattened into their parent");
                    }
                    parse_elements(
                        inner_xml,
                        elements,
                        _defs,
                        MAX_GROUP_DEPTH,
                        count,
                        child_inh,
                        uses,
                        chain,
                        clips,
                        markers,
                        patterns,
                        filters,
                        masks,
                        blurs,
                        extras,
                        styles,
                        chains,
                        use_budget,
                    )?;
                    pos = past_close;
                    continue;
                }
                let mut children = Vec::new();
                parse_elements(
                    inner_xml,
                    &mut children,
                    _defs,
                    depth + 1,
                    count,
                    child_inh,
                    uses,
                    chain,
                    clips,
                    markers,
                    patterns,
                    filters,
                    masks,
                    blurs,
                    extras,
                    styles,
                    chains,
                    use_budget,
                )?;
                let group = SvgGroup {
                    children,
                    opacity: attrs.get("opacity").and_then(|s| parse_finite(s)),
                    transform: attrs
                        .get("transform")
                        .and_then(|s| crate::svg::SvgTransform::parse(s)),
                    clip: resolve_clip_ref(&attrs, clips),
                    mask: resolve_mask_ref(&attrs, masks),
                    blur: resolve_blur_ref(&attrs, blurs).or_else(|| chain_blur(&attrs, chains)),
                    flood: resolve_flood_ref(&attrs, extras),
                    filter_offset: resolve_offset_ref(&attrs, extras)
                        .or_else(|| chain_offset(&attrs, chains)),
                    morphology: resolve_morphology_ref(&attrs, extras)
                        .or_else(|| chain_morphology(&attrs, chains)),
                    convolve: resolve_convolve_ref(&attrs, extras)
                        .or_else(|| chain_convolve(&attrs, chains)),
                    turbulence: resolve_turbulence_ref(&attrs, extras)
                        .or_else(|| chain_turbulence(&attrs, chains)),
                    displacement: resolve_displacement_ref(&attrs, extras)
                        .or_else(|| chain_displacement(&attrs, chains)),
                    filter_chain: None,
                    mix_blend: attrs
                        .get("mix-blend-mode")
                        .map(|v| crate::svg::paints::parse_blend_mode(v))
                        .unwrap_or_default(),
                };
                let mut group = group;
                apply_chain_to_group(&mut group, &attrs, chains);
                *count += 1;
                if *count > MAX_SVG_ELEMENTS {
                    if *count == MAX_SVG_ELEMENTS + 1 {
                        crate::bitras_warn!("[bitras/svg] element count exceeds {MAX_SVG_ELEMENTS}; remaining elements skipped");
                    }
                    pos = tag_end + 1;
                    continue;
                }
                elements.push(SvgElement::Group(group));
                pos = past_close;
                continue;
            }
            // `<defs>` content never renders directly (it exists for
            // `<use>`/gradient references); `<symbol>` likewise renders
            // only through `<use>`. Both subtrees are skipped wholesale --
            // the use index was pre-collected from the same source.
            "defs" | "symbol" | "marker" => {
                let self_closing = tag_content.trim_end().ends_with('/');
                if !self_closing {
                    if let Some((_, past)) = find_close_past(xml, tag_end + 1, tag_name) {
                        pos = past;
                        continue;
                    }
                }
            }
            // `<use>`: clone the referenced shadow tree under the use
            // element's inheritance + placement (F-021). Cycles are cut by
            // `chain` (ids currently being expanded); depth/count caps in
            // the recursion bound exponential blow-up.
            "use" => {
                let self_closing = tag_content.trim_end().ends_with('/');
                let href_id = attrs
                    .get("href")
                    .or_else(|| attrs.get("xlink:href"))
                    .and_then(|h| h.trim().strip_prefix('#'))
                    .map(|s| percent_decode(s.trim()))
                    .filter(|s| !s.is_empty() && s.len() <= 128);
                let mut use_expanded = false;
                if let Some(id) = href_id.as_deref() {
                    if !chain.iter().any(|c| c == id) {
                        if let Some(def) = uses.get(id) {
                            use_expanded = true;
                            // B6#19: use x/y accept CSS lengths.
                            let x = attrs
                                .get("x")
                                .and_then(|s| crate::svg::paints::parse_length(s))
                                .unwrap_or(0.0);
                            let y = attrs
                                .get("y")
                                .and_then(|s| crate::svg::paints::parse_length(s))
                                .unwrap_or(0.0);
                            let (frag, placement) = use_placement(&attrs, def, x, y);
                            let use_tf = attrs
                                .get("transform")
                                .and_then(|s| crate::svg::SvgTransform::parse(s))
                                .unwrap_or_default();
                            let tf = use_tf.then(placement);
                            chain.push(id.to_string());
                            let mut children = Vec::new();
                            let count_before = *count;
                            let budget_before = *use_budget;
                            // F-222: once the budget is exhausted, skip
                            // the expansion entirely -- parsing it would
                            // cost the exponential work the budget exists
                            // to bound (the charge check below only runs
                            // after the work would already be spent).
                            if *use_budget > 0 {
                                // B6#21: <symbol>/<svg> presentation
                                // attributes on the target itself inherit
                                // into its content (shadow-tree ancestors).
                                let inner_inh = if def.tag == "symbol" || def.tag == "svg" {
                                    child_inh.child(&def.tag, &def.attrs)
                                } else {
                                    child_inh.clone()
                                };
                                parse_elements(
                                    frag,
                                    &mut children,
                                    _defs,
                                    depth + 1,
                                    count,
                                    inner_inh,
                                    uses,
                                    chain,
                                    clips,
                                    markers,
                                    patterns,
                                    filters,
                                    masks,
                                    blurs,
                                    extras,
                                    styles,
                                    chains,
                                    use_budget,
                                )?;
                            }
                            chain.pop();
                            // Charge this instantiation against the
                            // budget, excluding what nested <use>
                            // expansions already charged themselves
                            // (each instantiated element counts once).
                            let inner_charged = budget_before.saturating_sub(*use_budget);
                            let spent = (*count)
                                .saturating_sub(count_before)
                                .saturating_sub(inner_charged);
                            if spent > *use_budget {
                                // F-222 (eval D-16): skip this instantiation
                                // instead of failing the document.
                                if *use_budget > 0 {
                                    crate::bitras_warn!("[bitras/svg] <use> expansion exceeds limit ({MAX_USE_INSTANTIATIONS}); remaining instantiations skipped");
                                }
                                *use_budget = 0;
                                children.clear();
                            } else {
                                *use_budget -= spent;
                                if *use_budget == 0 && spent > 0 {
                                    crate::bitras_warn!("[bitras/svg] <use> expansion budget exhausted ({MAX_USE_INSTANTIATIONS}); remaining instantiations skipped");
                                }
                            }
                            *count += 1;
                            if *count > MAX_SVG_ELEMENTS {
                                if *count == MAX_SVG_ELEMENTS + 1 {
                                    crate::bitras_warn!("[bitras/svg] element count exceeds {MAX_SVG_ELEMENTS}; remaining elements skipped");
                                }
                                pos = tag_end + 1;
                                continue;
                            }
                            elements.push(SvgElement::Group(SvgGroup {
                                children,
                                opacity: attrs.get("opacity").and_then(|s| parse_finite(s)),
                                transform: (!tf.is_identity()).then_some(tf),
                                clip: resolve_clip_ref(&attrs, clips),
                                mask: resolve_mask_ref(&attrs, masks),
                                blur: resolve_blur_ref(&attrs, blurs)
                                    .or_else(|| chain_blur(&attrs, chains)),
                                flood: resolve_flood_ref(&attrs, extras),
                                filter_offset: resolve_offset_ref(&attrs, extras)
                                    .or_else(|| chain_offset(&attrs, chains)),
                                morphology: resolve_morphology_ref(&attrs, extras)
                                    .or_else(|| chain_morphology(&attrs, chains)),
                                convolve: resolve_convolve_ref(&attrs, extras)
                                    .or_else(|| chain_convolve(&attrs, chains)),
                                turbulence: resolve_turbulence_ref(&attrs, extras)
                                    .or_else(|| chain_turbulence(&attrs, chains)),
                                displacement: resolve_displacement_ref(&attrs, extras)
                                    .or_else(|| chain_displacement(&attrs, chains)),
                                filter_chain: None,
                                mix_blend: attrs
                                    .get("mix-blend-mode")
                                    .map(|v| crate::svg::paints::parse_blend_mode(v))
                                    .unwrap_or_default(),
                            }));
                        }
                    }
                }
                // B6#18: fallback content inside <use>...</use> renders
                // when the reference is invalid/cyclic/missing; a
                // resolved reference skips it.
                if !self_closing {
                    if let Some((close_start, past)) = find_close_past(xml, tag_end + 1, "use") {
                        if !use_expanded {
                            let fallback = &xml[tag_end + 1..close_start];
                            let mut fb_chain: Vec<String> = Vec::new();
                            let mut fb_budget = *use_budget;
                            parse_elements(
                                fallback,
                                elements,
                                _defs,
                                depth + 1,
                                count,
                                child_inh,
                                uses,
                                &mut fb_chain,
                                clips,
                                markers,
                                patterns,
                                filters,
                                masks,
                                blurs,
                                extras,
                                styles,
                                chains,
                                &mut fb_budget,
                            )?;
                        }
                        pos = past;
                        continue;
                    }
                }
            }
            "image" => {
                if let Some(img) = parse_svg_image(&attrs) {
                    *count += 1;
                    if *count > MAX_SVG_ELEMENTS {
                        if *count == MAX_SVG_ELEMENTS + 1 {
                            crate::bitras_warn!("[bitras/svg] element count exceeds {MAX_SVG_ELEMENTS}; remaining elements skipped");
                        }
                        pos = tag_end + 1;
                        continue;
                    }
                    elements.push(SvgElement::Image(img));
                }
            }
            #[cfg(feature = "svg-text")]
            "text" => {
                let self_closing = tag_content.trim_end().ends_with('/');
                if self_closing {
                    pos = tag_end + 1;
                    continue;
                }
                let inner_start = tag_end + 1;
                let close = match xml[inner_start..].find("</text>") {
                    Some(i) => inner_start + i,
                    None => {
                        pos = tag_end + 1;
                        continue;
                    }
                };
                for text in parse_svg_text_runs(&attrs, &xml[inner_start..close], child_inh, uses)?
                {
                    *count += 1;
                    if *count > MAX_SVG_ELEMENTS {
                        if *count == MAX_SVG_ELEMENTS + 1 {
                            crate::bitras_warn!("[bitras/svg] element count exceeds {MAX_SVG_ELEMENTS}; remaining elements skipped");
                        }
                        continue;
                    }
                    elements.push(SvgElement::Text(text));
                }
                pos = close + "</text>".len();
                continue;
            }
            _ => {} // Skip unknown tags
        }

        pos = tag_end + 1;
    }
    Ok(())
}

/// Parse an `<image>` element (F-023). Only base64 `data:` URIs are
/// accepted: the parser never fetches external resources, and core is
/// zero-dependency, so the container bytes stay encoded until the
/// embedding app decodes them ([`crate::svg::SvgDocument::resolve_images`]).
/// Width/height default to 0 (the element then paints nothing, like a
/// missing intrinsic size in this subset); x/y default to 0 per spec.
fn parse_svg_image(attrs: &HashMap<String, String>) -> Option<crate::svg::SvgImage> {
    let href = attrs.get("href").or_else(|| attrs.get("xlink:href"))?;
    let rest = href.trim().strip_prefix("data:")?;
    let (meta, payload) = rest.split_once(',')?;
    if !meta
        .split(';')
        .any(|p| p.trim().eq_ignore_ascii_case("base64"))
    {
        return None; // percent-encoded data URIs are out of subset
    }
    let mime = meta.split(';').next().unwrap_or("").trim().to_string();
    let bytes = crate::svg::paints::decode_base64(payload)?;
    if bytes.is_empty() {
        return None;
    }
    let x = match attrs.get("x") {
        None => 0.0,
        Some(s) => parse_finite(s)?,
    };
    let y = match attrs.get("y") {
        None => 0.0,
        Some(s) => parse_finite(s)?,
    };
    let width = attrs
        .get("width")
        .and_then(|s| parse_length(s))
        .unwrap_or(0.0);
    let height = attrs
        .get("height")
        .and_then(|s| parse_length(s))
        .unwrap_or(0.0);
    // B6#20: negative intrinsic dims are invalid (element dropped).
    if width < 0.0 || height < 0.0 {
        return None;
    }
    Some(crate::svg::SvgImage {
        rect: Rect::new(x, y, width, height),
        transform: attrs
            .get("transform")
            .and_then(|s| crate::svg::SvgTransform::parse(s)),
        opacity: attrs
            .get("opacity")
            .and_then(|s| parse_finite(s))
            .map(|v| v.clamp(0.0, 1.0))
            .unwrap_or(1.0),
        preserve_aspect: attrs
            .get("preserveAspectRatio")
            .map(|s| crate::svg::PreserveAspectRatio::parse(s))
            .unwrap_or_default(),
        source: crate::svg::SvgImageSource::Encoded {
            mime,
            bytes: std::sync::Arc::from(bytes.into_boxed_slice()),
        },
    })
}

/// Per-`<tspan>` style frame (F-026): the text element is frame 0 and
/// each nested tspan derives a child frame (inheritance + font-size /
/// family / transform overrides).
#[cfg(feature = "svg-text")]
#[derive(Clone)]
struct TextFrame {
    inh: Inherited,
    font_size: f32,
    family: Option<String>,
    font_weight: u16,
    text_anchor: crate::svg::SvgTextAnchor,
    preserve_space: bool,
    transform: Option<crate::svg::SvgTransform>,
}

/// R-037: parse `font-weight` (normal/bold/bolder/lighter/numeric).
#[cfg(feature = "svg-text")]
fn parse_font_weight(s: &str, parent: u16) -> u16 {
    let t = s.trim().to_ascii_lowercase();
    match t.as_str() {
        "normal" => 400,
        "bold" | "bolder" => 700,
        "lighter" => 300,
        _ => t
            .parse::<f32>()
            .map(|v| v.round().clamp(1.0, 1000.0) as u16)
            .unwrap_or(parent),
    }
}

/// R-037: parse `text-anchor` (invalid values inherit).
#[cfg(feature = "svg-text")]
fn parse_text_anchor(s: &str, parent: crate::svg::SvgTextAnchor) -> crate::svg::SvgTextAnchor {
    use crate::svg::SvgTextAnchor;
    match s.trim().to_ascii_lowercase().as_str() {
        "start" => SvgTextAnchor::Start,
        "middle" => SvgTextAnchor::Middle,
        "end" => SvgTextAnchor::End,
        _ => parent,
    }
}

#[cfg(feature = "svg-text")]
fn text_frame(
    attrs: &std::collections::HashMap<String, String>,
    parent_inh: &Inherited,
    parent_font_size: f32,
    parent_family: &Option<String>,
    parent_weight: u16,
    parent_anchor: crate::svg::SvgTextAnchor,
    parent_preserve: bool,
) -> TextFrame {
    TextFrame {
        inh: parent_inh.child("text", attrs),
        // B6#10: font-size accepts CSS lengths (pt/mm/px), em/% scale
        // the parent size, rem the root 16px; invalid/<=0 inherit.
        font_size: attrs
            .get("font-size")
            .and_then(|s| crate::svg::paints::parse_font_size(s, parent_font_size))
            .unwrap_or_else(|| crate::svg::paints::sanitize_font_size(parent_font_size)),
        font_weight: attrs
            .get("font-weight")
            .map(|s| parse_font_weight(s, parent_weight))
            .unwrap_or(parent_weight),
        text_anchor: attrs
            .get("text-anchor")
            .map(|s| parse_text_anchor(s, parent_anchor))
            .unwrap_or(parent_anchor),
        preserve_space: attrs
            .get("xml:space")
            .map(|s| s.trim().eq_ignore_ascii_case("preserve"))
            .unwrap_or(parent_preserve),
        family: attrs
            .get("font-family")
            .map(|s| s.trim().trim_matches(|c| c == '"' || c == '\'').to_string())
            .filter(|s| !s.is_empty())
            .or_else(|| parent_family.clone()),
        transform: attrs
            .get("transform")
            .and_then(|s| crate::svg::SvgTransform::parse(s)),
    }
}

/// Decode XML entities including numeric character references
/// (F-150 audit: `&#65;`/`&#x42;` previously survived literally).
/// Single left-to-right pass, so `&amp;lt;` decodes to `&lt;`
/// (not `<`). Invalid references degrade to U+FFFD; unknown
/// named entities pass through literally.
pub(crate) fn decode_xml_entities(raw: &str) -> String {
    if !raw.contains('&') {
        return raw.to_string();
    }
    let mut out = String::with_capacity(raw.len());
    let mut chars = raw.chars().peekable();
    while let Some(c) = chars.next() {
        if c != '&' {
            out.push(c);
            continue;
        }
        let mut probe = chars.clone();
        let mut ent = String::new();
        let mut closed = false;
        for cc in probe.by_ref() {
            if cc == ';' {
                closed = true;
                break;
            }
            if cc == '&' || ent.len() > 12 {
                break;
            }
            ent.push(cc);
        }
        if !closed {
            out.push('&');
            continue;
        }
        for _ in 0..ent.chars().count() + 1 {
            chars.next();
        }
        match ent.as_str() {
            "lt" => out.push('<'),
            "gt" => out.push('>'),
            "quot" => out.push('"'),
            "apos" => out.push('\''),
            "amp" => out.push('&'),
            // D-15 remainder: &nbsp; survived literally. HTML has
            // hundreds of named references; SVG/XML defines only the
            // five above + numeric, but &nbsp; is ubiquitous in
            // authored SVG text, so it decodes like numeric &#160;.
            "nbsp" => out.push('\u{00A0}'),
            _ => {
                let parsed =
                    if let Some(hex) = ent.strip_prefix("#x").or_else(|| ent.strip_prefix("#X")) {
                        u32::from_str_radix(hex, 16).ok()
                    } else if let Some(dec) = ent.strip_prefix('#') {
                        dec.parse::<u32>().ok()
                    } else {
                        None
                    };
                match parsed.and_then(char::from_u32) {
                    Some(ch) if ch != '\0' => out.push(ch),
                    Some(_) => out.push('\u{FFFD}'),
                    None => {
                        out.push('&');
                        out.push_str(&ent);
                        out.push(';');
                    }
                }
            }
        }
    }
    out
}

#[cfg(feature = "svg-text")]
#[allow(dead_code)]
pub(crate) fn decode_text_content(raw: &str) -> String {
    decode_text_content_preserve(raw, false)
}

/// B6#11: `xml:space="preserve"` keeps whitespace/newlines verbatim;
/// otherwise newlines collapse to spaces and the run is trimmed.
#[cfg(feature = "svg-text")]
pub(crate) fn decode_text_content_preserve(raw: &str, preserve: bool) -> String {
    if preserve {
        decode_xml_entities(raw)
    } else {
        decode_xml_entities(&raw.replace(['\n', '\r'], " "))
            .trim()
            .to_string()
    }
}

/// CDATA content is literal XML text. Escape `&` before it joins the
/// accumulated text buffer so the `decode_xml_entities` pass in
/// `push_text_run` leaves it untouched (D-3: `<![CDATA[&amp;]]>` must
/// render `&amp;`, not `&`).
#[cfg(feature = "svg-text")]
pub(crate) fn cdata_literal(raw: &str) -> String {
    raw.replace('&', "&amp;")
}

#[cfg(feature = "svg-text")]
fn push_text_run(
    runs: &mut Vec<SvgText>,
    frame: &TextFrame,
    x: f32,
    y: f32,
    raw: &str,
    text_path: Option<crate::svg::SvgTextPath>,
) -> Result<(), crate::svg::SvgError> {
    let content = decode_text_content_preserve(raw, frame.preserve_space);
    let content = if content.chars().count() > MAX_SVG_TEXT_LEN {
        // F-222 (eval D-16): truncate instead of failing the document.
        crate::bitras_warn!("[bitras/svg] text run exceeds {MAX_SVG_TEXT_LEN} chars; truncated");
        content.chars().take(MAX_SVG_TEXT_LEN).collect::<String>()
    } else {
        content
    };
    if content.is_empty() {
        return Ok(());
    }
    runs.push(SvgText {
        x,
        y,
        font_size: crate::svg::paints::sanitize_font_size(frame.font_size),
        font_weight: frame.font_weight,
        text_anchor: frame.text_anchor,
        fill: frame
            .inh
            .fill
            .unwrap_or(Some(Color::rgba(0.0, 0.0, 0.0, 1.0))),
        fill_opacity: frame.inh.fill_opacity,
        family: frame.family.clone(),
        content,
        transform: frame.transform,
        text_path,
    });
    Ok(())
}

/// Resolve a `<textPath>` reference (F-131): the referenced
/// `<path>` definition (by id) with its own transform applied,
/// plus `startOffset` resolved to px (percentages against the
/// flattened path length). `side="right"` reverses the layout
/// direction (F-223, eval D-18): glyphs are measured back from
/// the path end and rotated 180 degrees by the backends.
#[cfg(feature = "svg-text")]
fn resolve_text_path(
    uses: &HashMap<String, UseDef>,
    attrs: &HashMap<String, String>,
) -> Option<crate::svg::SvgTextPath> {
    let href = attrs.get("href").or_else(|| attrs.get("xlink:href"))?;
    let id = href.trim().strip_prefix('#')?.trim();
    if id.is_empty() || id.len() > 128 {
        return None;
    }
    let def = uses.get(id)?;
    if def.tag != "path" {
        return None;
    }
    let d = def.attrs.get("d")?;
    let mut path = crate::svg::path_data::parse_path_data(d).ok()??;
    if let Some(tf) = def
        .attrs
        .get("transform")
        .and_then(|s| crate::svg::SvgTransform::parse(s))
    {
        path = tf.apply_path(&path);
    }
    let path_length: f32 = crate::tessellate::path_length(&path);
    // `startOffset` defaults to 0 per spec.
    let raw = attrs.get("startOffset").map(|s| s.as_str()).unwrap_or("0");
    let start_offset = if let Some(pct) = raw.trim().strip_suffix('%') {
        // (percent of flattened path length)
        parse_finite(pct)? / 100.0 * path_length
    } else {
        parse_length(raw)?
    };
    let right_side = attrs.get("side").is_some_and(|s| s.trim() == "right");
    Some(crate::svg::SvgTextPath {
        path,
        start_offset,
        right_side,
    })
}

/// Parse a `<text>` element into one run per text chunk (F-026): the
/// element's own text is the first run; each `<tspan>` with absolute
/// `x`/`y` (or a `dy` shift) starts a new run there with its own
/// inherited style. `dx`-only tspans flow into the current run -- their
/// advance needs font metrics this zero-dependency parser does not have.
#[cfg(feature = "svg-text")]
fn parse_svg_text_runs(
    attrs: &std::collections::HashMap<String, String>,
    inner: &str,
    inh: Inherited,
    uses: &HashMap<String, UseDef>,
) -> Result<Vec<SvgText>, crate::svg::SvgError> {
    fn first_number(s: &str) -> Option<f32> {
        s.split(|c: char| c == ',' || c.is_whitespace())
            .find(|t| !t.is_empty())
            .and_then(parse_finite)
    }
    // B6#10: units and relative font sizes (em/%/pt/rem) accepted;
    // invalid or non-positive values fall back to the 16px default
    // instead of dropping the text.
    let base_font_size = attrs
        .get("font-size")
        .and_then(|s| crate::svg::paints::parse_font_size(s, 16.0))
        .unwrap_or(16.0);
    let base_family = attrs
        .get("font-family")
        .map(|s| s.trim().trim_matches(|c| c == '"' || c == '\'').to_string())
        .filter(|s| !s.is_empty());
    // Frame stack: the base frame plus one entry per open <tspan>.
    // Positioned tspans push a Real frame (new run + own style); flowing
    // tspans (no x/y/dy) push a transparent marker so nesting stays
    // balanced while their content joins the current run.
    #[allow(clippy::large_enum_variant)]
    enum Kind {
        Real(TextFrame),
        Flow,
    }
    fn last_real(stack: &[Kind]) -> &TextFrame {
        stack
            .iter()
            .rev()
            .find_map(|k| match k {
                Kind::Real(f) => Some(f),
                Kind::Flow => None,
            })
            .expect("base frame is always real")
    }
    let base_weight = attrs
        .get("font-weight")
        .map(|s| parse_font_weight(s, 400))
        .unwrap_or(400);
    let base_anchor = attrs
        .get("text-anchor")
        .map(|s| parse_text_anchor(s, crate::svg::SvgTextAnchor::Start))
        .unwrap_or_default();
    let base_preserve = attrs
        .get("xml:space")
        .is_some_and(|s| s.trim().eq_ignore_ascii_case("preserve"));
    let mut stack: Vec<Kind> = vec![Kind::Real(TextFrame {
        inh,
        font_size: base_font_size,
        family: base_family,
        font_weight: base_weight,
        text_anchor: base_anchor,
        preserve_space: base_preserve,
        transform: attrs
            .get("transform")
            .and_then(|s| crate::svg::SvgTransform::parse(s)),
    })];
    // F-131: active <textPath> for the current chunk (if any).
    let mut active_path: Option<crate::svg::SvgTextPath> = None;
    let mut cur_x = attrs.get("x").and_then(|s| first_number(s)).unwrap_or(0.0);
    let mut cur_y = attrs.get("y").and_then(|s| first_number(s)).unwrap_or(0.0);
    // B6#5: parent text positions saved per positioned <tspan> so
    // </tspan> resumes the parent run instead of leaking the child's.
    let mut saved_pos: Vec<(f32, f32)> = Vec::new();
    let mut runs: Vec<SvgText> = Vec::new();
    let mut buf = String::with_capacity(inner.len().min(MAX_SVG_TEXT_LEN));
    let mut rest = inner;
    while let Some(lt) = rest.find('<') {
        buf.push_str(&rest[..lt]);
        let after = &rest[lt..];
        // CDATA: content is literal text (no entity/markup parsing).
        if let Some(cdata) = after.strip_prefix("<![CDATA[") {
            match cdata.find("]]>") {
                Some(end) => {
                    buf.push_str(&cdata_literal(&cdata[..end]));
                    rest = &cdata[end + 3..];
                    continue;
                }
                None => {
                    rest = "";
                    break;
                }
            }
        }
        let Some(gt) = find_tag_gt(after) else { break };
        let tag = &after[1..gt];
        let closing = tag.starts_with('/');
        let body = if closing { &tag[1..] } else { tag };
        let name_end = body
            .find(|c: char| c.is_whitespace() || c == '/')
            .unwrap_or(body.len());
        let name = &body[..name_end];
        let self_closing = !closing && tag.trim_end().ends_with('/');
        if name == "textPath" && !closing && !self_closing {
            // F-131: flush preceding straight text, then enter the path.
            push_text_run(&mut runs, last_real(&stack), cur_x, cur_y, &buf, None)?;
            buf.clear();
            let tattrs = parse_attrs(&body[name_end..]);
            active_path = resolve_text_path(uses, &tattrs);
        } else if name == "textPath" && closing {
            if let Some(tp) = active_path.take() {
                let frame = last_real(&stack).clone();
                push_text_run(&mut runs, &frame, cur_x, cur_y, &buf, Some(tp))?;
                buf.clear();
            }
        } else if name == "tspan" && !closing && !self_closing {
            let tattrs = parse_attrs(&body[name_end..]);
            let flows = !tattrs.contains_key("x")
                && !tattrs.contains_key("y")
                && !tattrs.contains_key("dy");
            if flows {
                stack.push(Kind::Flow);
            } else {
                push_text_run(
                    &mut runs,
                    last_real(&stack),
                    cur_x,
                    cur_y,
                    &buf,
                    active_path.clone(),
                )?;
                buf.clear();
                saved_pos.push((cur_x, cur_y));
                if let Some(x) = tattrs.get("x").and_then(|s| first_number(s)) {
                    cur_x = x;
                }
                if let Some(y) = tattrs.get("y").and_then(|s| first_number(s)) {
                    cur_y = y;
                }
                if let Some(dy) = tattrs.get("dy").and_then(|s| first_number(s)) {
                    cur_y += dy;
                }
                let parent = last_real(&stack);
                let child = text_frame(
                    &tattrs,
                    &parent.inh,
                    parent.font_size,
                    &parent.family,
                    parent.font_weight,
                    parent.text_anchor,
                    parent.preserve_space,
                );
                stack.push(Kind::Real(child));
            }
        } else if name == "tspan" && closing && stack.len() > 1 {
            if let Kind::Real(frame) = stack.pop().expect("tspan frame") {
                push_text_run(&mut runs, &frame, cur_x, cur_y, &buf, active_path.clone())?;
                buf.clear();
                if let Some((sx, sy)) = saved_pos.pop() {
                    cur_x = sx;
                    cur_y = sy;
                }
            }
        }
        rest = &after[gt + 1..];
    }
    buf.push_str(rest);
    push_text_run(
        &mut runs,
        last_real(&stack),
        cur_x,
        cur_y,
        &buf,
        active_path.clone(),
    )?;
    Ok(runs)
}

/// B6#19: percent-decode a fragment id (`#my%20id` -> `my id`);
/// invalid escapes pass through literally.
fn percent_decode(s: &str) -> String {
    if !s.contains('%') {
        return s.to_string();
    }
    let bytes = s.as_bytes();
    let mut out: Vec<u8> = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let Ok(v) = u8::from_str_radix(&s[i + 1..i + 3], 16) {
                out.push(v);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

pub(crate) fn parse_attrs(s: &str) -> std::collections::HashMap<String, String> {
    let mut attrs = std::collections::HashMap::new();
    let mut remaining = s.trim();

    while !remaining.is_empty() {
        remaining = remaining.trim_start();
        if remaining.is_empty() || remaining.starts_with('/') {
            break;
        }
        // Attribute name up to whitespace, '=', or '/'.
        let name_end = remaining
            .find(|c: char| c.is_whitespace() || c == '=' || c == '/')
            .unwrap_or(remaining.len());
        if name_end == 0 {
            // Stray '=' or separator: skip one char and recover.
            remaining = &remaining[1..];
            continue;
        }
        let key = remaining[..name_end].trim().to_string();
        remaining = remaining[name_end..].trim_start();
        // B6#24: a valueless/unquoted-malformed attribute is skipped,
        // not fatal to the attributes that follow it.
        if !remaining.starts_with('=') {
            continue;
        }
        remaining = remaining[1..].trim_start();
        if remaining.is_empty() {
            break;
        }
        let quote = remaining.as_bytes()[0];
        if quote == b'"' || quote == b'\'' {
            let body = &remaining[1..];
            let end_quote = body.find(quote as char).unwrap_or(body.len());
            attrs.insert(key, decode_xml_entities(&body[..end_quote]));
            remaining = if end_quote < body.len() {
                &body[end_quote + 1..]
            } else {
                ""
            };
        } else {
            let vend = remaining
                .find(|c: char| c.is_whitespace() || c == '/')
                .unwrap_or(remaining.len());
            attrs.insert(key, decode_xml_entities(&remaining[..vend]));
            remaining = &remaining[vend..];
        }
    }
    attrs
}
