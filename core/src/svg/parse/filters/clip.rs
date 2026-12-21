//! Clip-path and CSS selector/style resolution (split
//! from `filters.rs`, WP-19 pure move).

use super::*;

/// Resolve a shape's `fill="url(#id)"` pattern reference, if any.
pub(super) fn resolve_pattern_ref(
    attrs: &HashMap<String, String>,
    patterns: &HashMap<String, crate::svg::SvgPattern>,
) -> Option<crate::svg::SvgPattern> {
    let id = fragment_id(attrs.get("fill")?)?;
    patterns.get(id).cloned()
}

/// B6#13: resolve `stroke="url(#id)"` against the pattern index.
pub(super) fn resolve_stroke_pattern_ref(
    attrs: &HashMap<String, String>,
    patterns: &HashMap<String, crate::svg::SvgPattern>,
) -> Option<crate::svg::SvgPattern> {
    let id = fragment_id(attrs.get("stroke")?)?;
    patterns.get(id).cloned()
}

/// Resolve `<clipPath>` definitions (F-022) from the use index: each
/// clipPath's child shapes are re-parsed and their paths unioned into one
/// `SvgClip` (child transforms applied; `<text>` children contribute no
/// clip geometry -- documented subset). Empty or
/// unparseable clip paths are dropped, so referencing them clips nothing
/// (an unknown `url(#id)` behaves the same way, like a missing gradient).
#[allow(clippy::too_many_arguments)]
pub(crate) fn collect_clip_defs(
    gradients: &HashMap<String, Gradient>,
    uses: &HashMap<String, UseDef>,
    clips: &HashMap<String, crate::svg::SvgClip>,
    markers: &HashMap<String, MarkerDef>,
    patterns: &HashMap<String, crate::svg::SvgPattern>,
    filters: &HashMap<String, [f32; 20]>,
    masks: &HashMap<String, crate::svg::SvgMask>,
    blurs: &HashMap<String, f32>,
    extras: &HashMap<String, SvgFilterExtra>,
    styles: &[StyleRule],
    chains: &HashMap<String, crate::svg::parse::filter_prims::ParsedFilterGraph>,
) -> Result<HashMap<String, crate::svg::SvgClip>, crate::svg::SvgError> {
    let mut out: HashMap<String, crate::svg::SvgClip> = HashMap::new();
    for (id, def) in uses {
        if def.tag != "clipPath" {
            continue;
        }
        let mut els = Vec::new();
        let mut count = 0usize;
        let mut chain: Vec<String> = Vec::new();
        let mut use_budget = MAX_USE_INSTANTIATIONS;
        // B6#6/B6#14: clip content inherits from the <clipPath>
        // element, resolves refs, and its own transform folds in.
        parse_elements(
            &def.inner,
            &mut els,
            gradients,
            0,
            &mut count,
            Inherited::root().child("clipPath", &def.attrs),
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
        let mut path = crate::geometry::Path2D::new();
        let base_tf = def
            .attrs
            .get("transform")
            .and_then(|s| crate::svg::SvgTransform::parse(s))
            .unwrap_or_default();
        collect_clip_paths(&els, base_tf, &mut path);
        if !path.commands.is_empty() {
            out.insert(
                id.clone(),
                crate::svg::SvgClip {
                    path,
                    object_bounding_box: def
                        .attrs
                        .get("clipPathUnits")
                        .is_some_and(|u| u.trim() == "objectBoundingBox"),
                },
            );
        }
    }
    Ok(out)
}

/// Accumulate clip-child geometry into one union path, folding each
/// child's own transform (and group ancestors') into its points.
fn collect_clip_paths(
    els: &[SvgElement],
    local: crate::svg::SvgTransform,
    out: &mut crate::geometry::Path2D,
) {
    for el in els {
        match el {
            SvgElement::Shape(s) => {
                let tf = local.then(s.transform.unwrap_or_default());
                out.commands.extend(tf.apply_path(&s.path).commands);
            }
            SvgElement::Group(g) => {
                let inner = local.then(g.transform.unwrap_or_default());
                collect_clip_paths(&g.children, inner, out);
            }
            SvgElement::Image(_) => {}
            #[cfg(feature = "svg-text")]
            SvgElement::Text(_) => {}
            #[cfg(not(feature = "svg-text"))]
            _ => {}
        }
    }
}

/// Resolve an element's own `clip-path="url(#id)"` against the clip index.
/// `clip-path` is not inherited, so only the element's own attribute counts.
pub(super) fn resolve_clip_ref(
    attrs: &HashMap<String, String>,
    clips: &HashMap<String, crate::svg::SvgClip>,
) -> Option<crate::svg::SvgClip> {
    let id = fragment_id(attrs.get("clip-path")?)?;
    clips.get(id).cloned()
}

/// Placement of a `<use>` shadow tree (F-021): the fragment to parse and
/// the transform mapping its coordinates into the use element's space.
/// `<symbol>`/`<svg>` targets parse their inner content under a
/// viewBox fit into the use width/height (defaulting to the viewBox's own
/// size); every other target parses its full markup under `translate(x,
/// y)` only, per spec (width/height apply to svg/symbol alone).
pub(super) fn use_placement<'a>(
    attrs: &HashMap<String, String>,
    def: &'a UseDef,
    x: f32,
    y: f32,
) -> (&'a str, crate::svg::SvgTransform) {
    let base = crate::svg::SvgTransform::translate(x, y);
    if def.tag == "symbol" || def.tag == "svg" {
        let vb = def.attrs.get("viewBox").and_then(|s| {
            let parts: Vec<f32> = s.split_whitespace().filter_map(parse_finite).collect();
            (parts.len() == 4).then_some((parts[0], parts[1], parts[2], parts[3]))
        });
        if let Some((min_x, min_y, vb_w, vb_h)) = vb {
            // B6#21: <use> width/height win, then the target's own
            // width/height attributes, then the viewBox size.
            let w = attrs
                .get("width")
                .and_then(|s| parse_length(s))
                .or_else(|| def.attrs.get("width").and_then(|s| parse_length(s)))
                .unwrap_or(vb_w);
            let h = attrs
                .get("height")
                .and_then(|s| parse_length(s))
                .or_else(|| def.attrs.get("height").and_then(|s| parse_length(s)))
                .unwrap_or(vb_h);
            let par = def
                .attrs
                .get("preserveAspectRatio")
                .map(|s| crate::svg::PreserveAspectRatio::parse(s))
                .unwrap_or_default();
            if let Some(fit) = par.fit(&Rect::new(0.0, 0.0, w, h), vb_w, vb_h) {
                let fit_tf = crate::svg::SvgTransform::translate(fit.offset_x, fit.offset_y)
                    .then(crate::svg::SvgTransform::scale(fit.scale_x, fit.scale_y))
                    .then(crate::svg::SvgTransform::translate(-min_x, -min_y));
                return (&def.inner, base.then(fit_tf));
            }
        }
        return (&def.inner, base);
    }
    (&def.markup, base)
}

/// One `<style>` rule (F-057, audit #52 CSS subset; F-130
/// combinators; F-145 full selectors behind `svg-selectors`):
/// a selector of compound simple selectors joined by
/// descendant/child combinators. Specificity uses CSS packing
/// (10 bits each: ids | classes+pseudos | types), matching the
/// selectors crate so both engines sort comparably.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct StyleRule {
    /// Full-crate parsed selector (feature `svg-selectors`).
    #[cfg(feature = "svg-selectors")]
    pub(crate) full: Option<selectors::parser::SelectorList<crate::svg::selectors::SelImpl>>,
    /// Compound selectors, left to right.
    pub(crate) parts: Vec<SimpleSel>,
    /// Combinators between parts: `true` = child (`>`),
    /// `false` = descendant (whitespace). Length = parts - 1.
    pub(crate) combinators: Vec<bool>,
    pub(crate) specificity: u32,
    pub(crate) order: usize,
    /// (property, value, !important)
    pub(crate) decls: Vec<(String, String, bool)>,
}

/// One compound simple selector: optional tag, optional id,
/// required classes (all must match).
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct SimpleSel {
    pub(crate) tag: Option<String>,
    pub(crate) id: Option<String>,
    pub(crate) classes: Vec<String>,
}

/// Parse one compound selector (`tag`, `#id`, `.class`, `*`, or a
/// compound like `rect.hot#main`); `None` on unsupported shapes
/// (pseudo-classes, attributes, sibling combinators).
fn parse_compound(s: &str) -> Option<SimpleSel> {
    let mut tag = None;
    let mut id = None;
    let mut classes = Vec::new();
    let mut rest = s;
    if let Some(stripped) = rest.strip_prefix('*') {
        rest = stripped;
    } else {
        let end = rest.find(['#', '.']).unwrap_or(rest.len());
        if end > 0 {
            let name = &rest[..end];
            if !name
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
            {
                return None;
            }
            tag = Some(name.to_ascii_lowercase());
            rest = &rest[end..];
        }
    }
    while !rest.is_empty() {
        let (is_id, name) = if let Some(r) = rest.strip_prefix('#') {
            (true, r)
        } else if let Some(r) = rest.strip_prefix('.') {
            (false, r)
        } else {
            return None;
        };
        let end = name.find(['#', '.']).unwrap_or(name.len());
        let ident = &name[..end];
        if ident.is_empty()
            || !ident
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
        {
            return None;
        }
        if is_id {
            if id.is_some() {
                return None;
            }
            id = Some(ident.to_string());
        } else {
            classes.push(ident.to_string());
        }
        rest = &name[end..];
    }
    if tag.is_none() && id.is_none() && classes.is_empty() && s != "*" {
        return None;
    }
    Some(SimpleSel { tag, id, classes })
}

/// Parse a full selector into parts + combinators + specificity
/// (F-130). Descendant (`A B`) and child (`A > B`) combinators;
/// sibling/pseudo/attribute selectors are unsupported.
fn parse_selector(sel: &str) -> Option<(Vec<SimpleSel>, Vec<bool>, u32)> {
    let mut parts: Vec<SimpleSel> = Vec::new();
    let mut combinators: Vec<bool> = Vec::new();
    let mut pending_child = false;
    let mut pending_space = false;
    let mut cur = String::new();
    let flush = |cur: &mut String,
                 parts: &mut Vec<SimpleSel>,
                 combinators: &mut Vec<bool>,
                 pending_child: &mut bool|
     -> Option<()> {
        if !cur.is_empty() {
            if !parts.is_empty() {
                combinators.push(*pending_child);
            }
            parts.push(parse_compound(cur)?);
            cur.clear();
            *pending_child = false;
        }
        Some(())
    };
    for ch in sel.chars() {
        match ch {
            '>' => {
                flush(&mut cur, &mut parts, &mut combinators, &mut pending_child)?;
                pending_child = true;
                pending_space = false;
            }
            c if c.is_whitespace() => {
                if !cur.is_empty() {
                    flush(&mut cur, &mut parts, &mut combinators, &mut pending_child)?;
                    pending_space = true;
                }
            }
            _ => {
                cur.push(ch);
                pending_space = false;
            }
        }
    }
    flush(&mut cur, &mut parts, &mut combinators, &mut pending_child)?;
    let _ = pending_space;
    if parts.is_empty() || combinators.len() + 1 != parts.len() {
        return None;
    }
    // CSS specificity packing matching the selectors crate
    // (10 bits each: ids | classes | types), so legacy and
    // full-parsed rules sort comparably in one cascade.
    let ids = parts.iter().filter(|p| p.id.is_some()).count() as u32;
    let classes: u32 = parts.iter().map(|p| p.classes.len() as u32).sum();
    let types = parts.iter().filter(|p| p.tag.is_some()).count() as u32;
    let specificity = (ids.min(1023) << 20) | (classes.min(1023) << 10) | types.min(1023);
    Some((parts, combinators, specificity))
}

/// Parse a CSS declaration block (`prop: value; ...`, optional
/// `!important` suffixes) (F-057).
pub(crate) fn parse_declarations(block: &str) -> Vec<(String, String, bool)> {
    let mut out = Vec::new();
    for part in block.split(';') {
        let Some((prop, value)) = part.split_once(':') else {
            continue;
        };
        let prop = prop.trim().to_ascii_lowercase();
        let mut value = value.trim().to_string();
        if prop.is_empty() || value.is_empty() {
            continue;
        }
        // B6#22: CSS allows whitespace between '!' and 'important'.
        let mut important = false;
        if value.to_ascii_lowercase().ends_with("important") {
            let mut v = value[..value.len() - "important".len()]
                .trim_end()
                .to_string();
            if let Some(stripped) = v.strip_suffix('!') {
                v = stripped.trim_end().to_string();
            }
            value = v;
            important = true;
        }
        out.push((prop, value, important));
    }
    out
}

/// Collect `<style>` rules from a document (F-057): scans every
/// `<style>...</style>` block, strips `/* */` comments, and parses
/// `selector { decls }` rules (comma-separated selector lists
/// become one rule per selector, sharing source order).
pub(crate) fn collect_style_rules(xml_src: &str) -> Vec<StyleRule> {
    let mut rules = Vec::new();
    let mut order = 0usize;
    // B6#12: never harvest <style> text inside comments/CDATA.
    let stripped = crate::svg::parse::filter_prims::strip_comments_cdata(xml_src);
    let mut rest: &str = &stripped;
    while let Some(at) = rest.find("<style") {
        let after = &rest[at + "<style".len()..];
        let Some(gt) = find_tag_gt(after) else { break };
        let body = &after[gt + 1..];
        let Some(end) = body.find("</style>") else {
            break;
        };
        let css = &body[..end];
        // CDATA wrappers around style content are markup, not CSS.
        let css_owned;
        let css = if css.contains("<![CDATA[") {
            css_owned = css.replace("<![CDATA[", "").replace("]]>", "");
            &css_owned
        } else {
            css
        };
        // Strip /* */ comments.
        let mut cleaned = String::with_capacity(css.len());
        let mut chars = css.chars().peekable();
        while let Some(c) = chars.next() {
            if c == '/' && chars.peek() == Some(&'*') {
                chars.next();
                let mut prev = '*';
                for cc in chars.by_ref() {
                    if prev == '*' && cc == '/' {
                        break;
                    }
                    prev = cc;
                }
                cleaned.push(' ');
            } else {
                cleaned.push(c);
            }
        }
        for chunk in cleaned.split('}') {
            let Some((selectors, decls)) = chunk.split_once('{') else {
                continue;
            };
            let decls = parse_declarations(decls);
            if decls.is_empty() {
                continue;
            }
            #[cfg(feature = "svg-selectors")]
            let handled_full =
                if let Some(list) = crate::svg::selectors::parse_selector_list(selectors) {
                    let specificity = crate::svg::selectors::list_specificity(&list);
                    rules.push(StyleRule {
                        parts: Vec::new(),
                        combinators: Vec::new(),
                        full: Some(list),
                        specificity,
                        order,
                        decls: decls.clone(),
                    });
                    true
                } else {
                    false
                };
            #[cfg(not(feature = "svg-selectors"))]
            let handled_full = false;
            if !handled_full {
                for sel in selectors.split(',') {
                    let sel = sel.trim();
                    if sel.is_empty() {
                        continue;
                    }
                    let Some((parts, combinators, specificity)) = parse_selector(sel) else {
                        continue; // unsupported selector shape in this subset
                    };
                    rules.push(StyleRule {
                        parts,
                        combinators,
                        #[cfg(feature = "svg-selectors")]
                        full: None,
                        specificity,
                        order,
                        decls: decls.clone(),
                    });
                }
            }
            #[cfg(feature = "svg-selectors")]
            let _ = &selectors;
            order += 1;
        }
        rest = &body[end + "</style>".len()..];
    }
    rules
}

/// Apply matching `<style>` rules and the inline `style` attribute
/// to an element's attribute map (F-057), in cascade order:
/// presentation attributes (already in the map) < matched rules by
/// (specificity, source order) < inline style < !important rules <
/// !important inline style.
/// Does a compound selector match one element identity?
fn simple_matches(sel: &SimpleSel, tag: &str, id: &str, classes: &[String]) -> bool {
    if let Some(t) = &sel.tag {
        if t != tag {
            return false;
        }
    }
    if let Some(i) = &sel.id {
        if i.is_empty() || i.as_str() != id {
            return false;
        }
    }
    sel.classes.iter().all(|c| classes.iter().any(|x| x == c))
}

/// Right-to-left combinator match (F-130): `ancestors` is
/// outermost-first and excludes the element itself.
fn match_parts(
    parts: &[SimpleSel],
    combinators: &[bool],
    pi: usize,
    ancestors: &[crate::svg::paints::AncestorInfo],
    cur: (&str, &str, &[String]),
) -> bool {
    if !simple_matches(&parts[pi], cur.0, cur.1, cur.2) {
        return false;
    }
    if pi == 0 {
        return true;
    }
    let parent_idx = ancestors.len().checked_sub(1);
    if combinators[pi - 1] {
        // Child: immediate parent must continue the match.
        match parent_idx {
            Some(p) => {
                let a = &ancestors[p];
                match_parts(
                    parts,
                    combinators,
                    pi - 1,
                    &ancestors[..p],
                    (&a.tag, &a.id, &a.classes),
                )
            }
            None => false,
        }
    } else {
        // Descendant: some ancestor continues the match.
        (0..ancestors.len()).rev().any(|j| {
            let a = &ancestors[j];
            match_parts(
                parts,
                combinators,
                pi - 1,
                &ancestors[..j],
                (&a.tag, &a.id, &a.classes),
            )
        })
    }
}

pub(crate) fn apply_css(
    attrs: &mut HashMap<String, String>,
    tag: &str,
    rules: &[StyleRule],
    ancestors: &[crate::svg::paints::AncestorInfo],
    self_info: &crate::svg::paints::AncestorInfo,
) {
    let _ = self_info; // legacy matcher uses ancestors only (F-145 selectors path uses it)
    let id = attrs.get("id").cloned().unwrap_or_default();
    let classes: Vec<String> = attrs
        .get("class")
        .map(|c| c.split_whitespace().map(|s| s.to_string()).collect())
        .unwrap_or_default();
    let tag_lc = tag.to_ascii_lowercase();
    let mut matching: Vec<&StyleRule> = rules
        .iter()
        .filter(|r| {
            #[cfg(feature = "svg-selectors")]
            if let Some(full) = &r.full {
                return crate::svg::selectors::matches(full, self_info, ancestors);
            }
            match_parts(
                &r.parts,
                &r.combinators,
                r.parts.len() - 1,
                ancestors,
                (&tag_lc, &id, &classes),
            )
        })
        .collect();
    matching.sort_by_key(|r| (r.specificity, r.order));
    let inline = attrs
        .get("style")
        .map(|s| parse_declarations(s))
        .unwrap_or_default();
    for r in &matching {
        for (prop, value, important) in &r.decls {
            if !important {
                attrs.insert(prop.clone(), value.clone());
            }
        }
    }
    for (prop, value, important) in &inline {
        if !important {
            attrs.insert(prop.clone(), value.clone());
        }
    }
    for r in &matching {
        for (prop, value, important) in &r.decls {
            if *important {
                attrs.insert(prop.clone(), value.clone());
            }
        }
    }
    for (prop, value, important) in &inline {
        if *important {
            attrs.insert(prop.clone(), value.clone());
        }
    }
}
