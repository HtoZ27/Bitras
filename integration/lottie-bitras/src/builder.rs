//! `Builder` layer-processing methods (masks, visibility,
//! effects, per-kind layer compilation), split from
//! `lib.rs` (WP-19 pure move).

use super::helpers::*;
use super::*;

impl Builder {
    /// F-260 (eval D-43): static masks become the layer root's
    /// static `mask_path`. Expressible in one NonZero path:
    /// additive masks union; a subtractive mask appends a
    /// reversed-winding contour (a hole); inverted masks (and a
    /// lone subtractive mask) use the composition rect as the
    /// complement base. Intersect/difference, animated,
    /// feathered and partial-opacity masks, and inverted masks
    /// after other masks, are reported and skipped.
    fn apply_layer_masks(
        &mut self,
        layer: &Value,
        name: &str,
        root: NodeId,
    ) -> Result<(), CompileError> {
        let Some(masks) = layer.get("masksProperties").and_then(Value::as_array) else {
            return Ok(());
        };
        if masks.is_empty() {
            return Ok(());
        }
        fn append(base: &mut Option<Path>, p: Path) {
            match base {
                None => *base = Some(p),
                Some(acc) => acc.commands.extend(p.commands),
            }
        }
        let mut combined: Option<Path> = None;
        // F-275: intersect levels (applied after the combined
        // add/subtract/invert path); ops after an intersect revoke
        // the whole stack (see end match).
        let mut intersect_levels: Vec<Path> = Vec::new();
        let mut combo_bad = false;
        let mut animated_frames: Option<Vec<Keyframe>> = None;
        for m in masks {
            let mode = m.get("mode").and_then(Value::as_str).unwrap_or("a");
            let inv = m.get("inv").and_then(Value::as_bool).unwrap_or(false);
            let animated = m
                .get("pt")
                .and_then(|pt| pt.get("a"))
                .and_then(num)
                .is_some_and(|a| a != 0.0);
            let feathered = m
                .get("f")
                .and_then(static_nums)
                .is_some_and(|v| v.iter().any(|x| *x > 0.0));
            let partial_opacity = m
                .get("o")
                .and_then(static_nums)
                .and_then(|v| v.first().copied())
                .is_some_and(|o| o < 100.0);
            if feathered || partial_opacity {
                self.report.unsupported_once(format!(
                    "layer '{name}': feathered or partial-opacity masks unsupported (static full-opacity masks only)"
                ));
                continue;
            }
            let Some(pt) = m.get("pt") else {
                self.report.unsupported_once(format!(
                    "layer '{name}': masks unsupported (malformed mask entry, skipped)"
                ));
                continue;
            };
            if animated {
                // F-263: animated subtractive/inverted masks are
                // complement-transformed per keyframe (composition
                // rect + reversed contour), so a lone animated
                // subtractive or inverted mask compiles to the same
                // MaskPath track shape as additive. Animated
                // subtractive+inverted keeps only the inside (plain).
                // F-276: a lone difference mask is additive (or
                // its complement when inverted), so animated
                // difference shares the additive paths below.
                let complement = matches!((mode, inv), ("s", false) | ("a", true) | ("d", true));
                match (mode, inv) {
                    ("a", false)
                    | ("s", false)
                    | ("a", true)
                    | ("s", true)
                    | ("d", false)
                    | ("d", true) => {
                        let label = format!("layer '{name}' mask");
                        let parsed = parse_anim(
                            pt,
                            &self.ctx,
                            true,
                            &|v| shape_path(v).map(AnimValue::Path),
                            &label,
                            &mut self.report,
                        )?;
                        match parsed.frames {
                            Some(frames) => {
                                if animated_frames.is_some() {
                                    self.report.unsupported_once(format!(
                                        "layer '{name}': multiple animated masks unsupported (first animated mask only)"
                                    ));
                                } else {
                                    animated_frames = Some(if complement {
                                        frames
                                            .into_iter()
                                            .map(|kf| {
                                                let value = match kf.value {
                                                    AnimValue::Path(mp) => {
                                                        let mut c =
                                                            Self::rect_path(self.ctx.w, self.ctx.h);
                                                        c.commands.extend(
                                                            Self::reverse_path(&mp).commands,
                                                        );
                                                        AnimValue::Path(c)
                                                    }
                                                    other => other,
                                                };
                                                Keyframe { value, ..kf }
                                            })
                                            .collect()
                                    } else {
                                        frames
                                    });
                                }
                            }
                            None => {
                                if let AnimValue::Path(p) = parsed.base {
                                    if complement {
                                        let mut c = Self::rect_path(self.ctx.w, self.ctx.h);
                                        c.commands.extend(Self::reverse_path(&p).commands);
                                        append(&mut combined, c);
                                    } else {
                                        append(&mut combined, p);
                                    }
                                }
                            }
                        }
                    }
                    _ => {
                        self.report.unsupported_once(format!(
                            "layer '{name}': animated intersect/difference masks unsupported (animated additive/subtractive/inverted only)"
                        ));
                    }
                }
                continue;
            }
            let Some(shape_val) = pt.get("k") else {
                self.report.unsupported_once(format!(
                    "layer '{name}': masks unsupported (malformed mask entry, skipped)"
                ));
                continue;
            };
            let Some(p) = shape_path(shape_val) else {
                self.report
                    .unsupported_once(format!("layer '{name}': mask path malformed, skipped"));
                continue;
            };
            match (mode, inv) {
                ("a", false) | ("s", false) | ("a", true) => {
                    if !intersect_levels.is_empty() {
                        combo_bad = true;
                        self.report.unsupported_once(format!(
                            "layer '{name}': mask ops after intersect unsupported (intersects must come last; mask stack skipped)"
                        ));
                        continue;
                    }
                    match (mode, inv) {
                        ("a", false) => append(&mut combined, p),
                        ("s", false) => match &mut combined {
                            Some(acc) => acc.commands.extend(Self::reverse_path(&p).commands),
                            None => {
                                let mut c = Self::rect_path(self.ctx.w, self.ctx.h);
                                c.commands.extend(Self::reverse_path(&p).commands);
                                combined = Some(c);
                            }
                        },
                        _ => {
                            // F-275: inverted-additive appends its
                            // complement rect+hole to any existing
                            // combined path (NonZero union reading).
                            let mut c = Self::rect_path(self.ctx.w, self.ctx.h);
                            c.commands.extend(Self::reverse_path(&p).commands);
                            append(&mut combined, c);
                        }
                    }
                }
                ("d", false) => {
                    // F-276: a lone difference mask is additive;
                    // combined with other masks it stays reported.
                    if combined.is_none() && intersect_levels.is_empty() {
                        append(&mut combined, p);
                    } else {
                        self.report.unsupported_once(format!(
                            "layer '{name}': difference masks combined with other masks unsupported (lone difference only)"
                        ));
                    }
                }
                ("d", true) => {
                    if combined.is_none() && intersect_levels.is_empty() {
                        let mut c = Self::rect_path(self.ctx.w, self.ctx.h);
                        c.commands.extend(Self::reverse_path(&p).commands);
                        append(&mut combined, c);
                    } else {
                        self.report.unsupported_once(format!(
                            "layer '{name}': difference masks combined with other masks unsupported (lone difference only)"
                        ));
                    }
                }
                ("s", true) | ("i", false) => {
                    intersect_levels.push(p);
                }
                ("i", true) => {
                    let mut c = Self::rect_path(self.ctx.w, self.ctx.h);
                    c.commands.extend(Self::reverse_path(&p).commands);
                    intersect_levels.push(c);
                }
                _ => {
                    self.report
                        .unsupported_once(format!("layer '{name}': unknown mask mode unsupported"));
                }
            }
        }
        if combo_bad {
            return Ok(());
        }
        match (combined, animated_frames) {
            (Some(path), None) => {
                let node = self.node_mut(root);
                node.mask_path = Some(path);
                node.mask_clips = intersect_levels;
            }
            (None, Some(frames)) if intersect_levels.is_empty() => {
                self.tracks
                    .push(Track::new(root, Property::MaskPath, frames));
            }
            (None, Some(_)) => {
                self.node_mut(root).mask_clips = intersect_levels;
                self.report.unsupported_once(format!(
                    "layer '{name}': animated masks combined with intersect masks unsupported (intersect masks applied)"
                ));
            }
            (Some(path), Some(_)) => {
                let node = self.node_mut(root);
                node.mask_path = Some(path);
                node.mask_clips = intersect_levels;
                self.report.unsupported_once(format!(
                    "layer '{name}': animated masks combined with static masks unsupported (static applied)"
                ));
            }
            (None, None) => {
                self.node_mut(root).mask_clips = intersect_levels;
            }
        }
        Ok(())
    }

    /// F-259 (eval D-43): layer visibility windows (`ip`/`op`)
    /// become a hold-stepped `Visible` track on the layer root when
    /// they differ from the composition window (previously reported
    /// unsupported and shown for the full composition). Endpoints
    /// clamp to the composition range; an empty window never shows.
    fn layer_visibility_track(&mut self, layer: &Value, root: NodeId) {
        let lip = layer.get("ip").and_then(num).unwrap_or(self.ctx.ip);
        let lop = layer.get("op").and_then(num).unwrap_or(self.ctx.op);
        if (lip - self.ctx.ip).abs() <= 1e-9 && (lop - self.ctx.op).abs() <= 1e-9 {
            return;
        }
        let t_start = self.ctx.time(self.ctx.ip).0;
        let t_end = self.ctx.time(self.ctx.op).0;
        let ws = self.ctx.time(lip).0.clamp(t_start, t_end);
        let we = self.ctx.time(lop).0.clamp(t_start, t_end);
        let kf = |t: f64, v: f32| Keyframe {
            time: Time::from_seconds(t),
            value: AnimValue::Number(v),
            interpolation: Interpolation::Hold,
        };
        let frames = if we <= ws {
            vec![kf(t_start, 0.0)]
        } else {
            let mut frames = Vec::new();
            if ws > t_start {
                frames.push(kf(t_start, 0.0));
            }
            frames.push(kf(ws, 1.0));
            if we < t_end {
                frames.push(kf(we, 0.0));
            }
            frames
        };
        self.tracks
            .push(Track::new(root, Property::Visible, frames));
    }

    /// F-261 (eval D-43): layer time remapping (`tm`, seconds)
    /// bakes the layer subtree's tracks at composition-frame steps:
    /// each baked keyframe samples the original track at the
    /// remapped source time, so any warp direction (including
    /// reverse playback) works without evaluator changes. Linear
    /// interpolation between frame samples approximates the
    /// original easing (reported). Remaps on precomposition
    /// layers themselves (outer tm seconds vs inner offset
    /// timeline) stay reported; layers inside a precomp scope
    /// bake with the scope offset added back (F-264).
    fn bake_time_remap(
        &mut self,
        layer: &Value,
        name: &str,
        root: NodeId,
    ) -> Result<(), CompileError> {
        let Some(tm) = layer.get("tm") else {
            return Ok(());
        };
        if layer.get("ty").and_then(Value::as_i64) == Some(0) {
            self.report.unsupported_once(format!(
                "layer '{name}': time remapping on precomposition layers unsupported"
            ));
            return Ok(());
        }
        if self.expr_only_report(tm, &format!("layer '{name}'")) {
            return Ok(());
        }
        let label = format!("layer '{name}'");
        let parsed = parse_anim(
            tm,
            &self.ctx,
            false,
            &|v| scalar_of(v).map(|n| AnimValue::Number(n as f32)),
            &label,
            &mut self.report,
        )?;
        let steps = (self.ctx.op - self.ctx.ip).round();
        if steps > 100_000.0 {
            self.report.unsupported_once(format!(
                "layer '{name}': time remapping over {steps:.0} frames unsupported (bake cap)"
            ));
            return Ok(());
        }
        let steps = steps.max(0.0) as usize;
        let (sampler, is_static): (Box<dyn Fn(Time) -> f64>, bool) = match parsed.frames {
            Some(frames) => {
                let track = Track::new(root, Property::Opacity, frames);
                (
                    Box::new(move |t| match track.sample(t) {
                        Some(AnimValue::Number(v)) => f64::from(v),
                        _ => 0.0,
                    }),
                    false,
                )
            }
            None => {
                let base = match parsed.base {
                    AnimValue::Number(v) => f64::from(v),
                    _ => 0.0,
                };
                (Box::new(move |_| base), true)
            }
        };
        // Subtree node set (the layer root's descendants).
        let mut subtree: Vec<u32> = vec![root.0];
        let mut i = 0;
        while i < subtree.len() {
            let cur = subtree[i];
            i += 1;
            for n in &self.nodes {
                if n.parent == Some(NodeId(cur)) && !subtree.contains(&n.id.0) {
                    subtree.push(n.id.0);
                }
            }
        }
        let t_start = self.ctx.time(self.ctx.ip);
        let mut baked_any = false;
        for track in &mut self.tracks {
            // Visibility tracks live on the composition timeline,
            // not the layer source timeline: never warp them.
            if track.property == Property::Visible
                || !subtree.contains(&track.node.0)
                || track.keyframes.is_empty()
            {
                continue;
            }
            baked_any = true;
            let orig = Track::new(track.node, track.property, track.keyframes.clone());
            let scope_offset = self.ctx.offset;
            let sample_at = |t: Time, orig: &Track| -> AnimValue {
                let src = Time::from_seconds(sampler(t) + scope_offset);
                if orig.property == Property::Path {
                    let mut cmds = Vec::new();
                    orig.sample_path_into(src, &mut cmds);
                    AnimValue::Path(Path::new(cmds))
                } else {
                    orig.sample(src)
                        .unwrap_or_else(|| orig.keyframes[0].value.clone())
                }
            };
            if is_static {
                track.keyframes = vec![Keyframe {
                    time: t_start,
                    value: sample_at(t_start, &orig),
                    interpolation: Interpolation::Linear,
                }];
                continue;
            }
            let mut frames = Vec::with_capacity(steps + 1);
            for s in 0..=steps {
                let t = self.ctx.time(self.ctx.ip + s as f64);
                frames.push(Keyframe {
                    time: t,
                    value: sample_at(t, &orig),
                    interpolation: Interpolation::Linear,
                });
            }
            track.keyframes = frames;
        }
        if baked_any {
            self.report.approx_once(format!(
                "layer '{name}': time remapping baked at composition-frame steps (approximated)"
            ));
        }
        Ok(())
    }

    /// F-266 (eval D-43): Gaussian Blur layer effects
    /// (`ADBE Gaussian Blur 2`) become a `Blur` track (or the root
    /// node's base blur when static). Directional blur (bd != 0)
    /// and repeated blur effects are reported; repeat-edge is
    /// approximated with clamp sampling (reported).
    fn layer_blur_effect(
        &mut self,
        layer: &Value,
        name: &str,
        root: NodeId,
    ) -> Result<(), CompileError> {
        let Some(efs) = layer.get("ef").and_then(Value::as_array) else {
            return Ok(());
        };
        let mut handled = false;
        for eff in efs {
            if eff.get("mn").and_then(Value::as_str) != Some("ADBE Gaussian Blur 2") {
                continue;
            }
            if handled {
                self.report.unsupported_once(format!(
                    "layer '{name}': multiple Gaussian Blur effects unsupported (first only)"
                ));
                continue;
            }
            handled = true;
            let Some(props) = eff.get("ef").and_then(Value::as_array) else {
                continue;
            };
            let prop_val = |nm: &str| -> Option<&Value> {
                props
                    .iter()
                    .find(|pr| pr.get("nm").and_then(Value::as_str) == Some(nm))
            };
            let static_scalar = |nm: &str| -> Option<f64> {
                prop_val(nm)
                    .and_then(|pr| pr.get("v"))
                    .and_then(|v| v.get("k").or(Some(v)))
                    .and_then(scalar_of)
            };
            let bd_animated = prop_val("Blur Dimensions")
                .and_then(|pr| pr.get("v"))
                .and_then(|v| v.get("a"))
                .and_then(num)
                .is_some_and(|a| a != 0.0);
            if bd_animated || static_scalar("Blur Dimensions").is_some_and(|bd| bd != 0.0) {
                self.report.unsupported_once(format!(
                    "layer '{name}': directional Gaussian Blur unsupported (both-dimensions only)"
                ));
                continue;
            }
            if static_scalar("Repeat Edge Pixels") == Some(1.0) {
                self.report.approx_once(format!(
                    "layer '{name}': Gaussian Blur repeat-edge approximated (clamp sampling)"
                ));
            }
            let Some(blur_prop) = prop_val("Blurriness") else {
                continue;
            };
            if self.expr_only_report(blur_prop, &format!("layer '{name}'")) {
                continue;
            }
            let label = format!("layer '{name}' blur");
            let parsed = parse_anim(
                blur_prop.get("v").unwrap_or(blur_prop),
                &self.ctx,
                false,
                &|v| scalar_of(v).map(|n| AnimValue::Number(n.max(0.0) as f32)),
                &label,
                &mut self.report,
            )?;
            match parsed.frames {
                Some(frames) => {
                    self.tracks.push(Track::new(root, Property::Blur, frames));
                }
                None => {
                    if let AnimValue::Number(v) = parsed.base {
                        self.node_mut(root).blur = v;
                    }
                }
            }
        }
        Ok(())
    }

    fn note_layer_limits(&mut self, layer: &Value, name: &str) {
        if layer.get("ef").and_then(Value::as_array).is_some_and(|a| {
            a.iter()
                .any(|e| e.get("mn").and_then(Value::as_str) != Some("ADBE Gaussian Blur 2"))
        }) {
            self.report
                .unsupported_once(format!("layer '{name}': layer effects unsupported"));
        }
        if layer.get("tt").is_some() || layer.get("td").is_some() {
            self.report
                .unsupported_once(format!("layer '{name}': matte unsupported"));
        }
    }

    /// Resolve parent links whose child is in `scope` against `map`;
    /// links outside the scope stay pending for an outer scope.
    pub(super) fn resolve_parent_links(
        &mut self,
        map: &[(i64, NodeId)],
        fallback: Option<NodeId>,
        scope: &[u32],
    ) {
        let links = std::mem::take(&mut self.parent_links);
        let mut pending = Vec::new();
        for (child, parent_ind) in links {
            if !scope.contains(&child) {
                pending.push((child, parent_ind));
                continue;
            }
            match map.iter().find(|(ind, _)| *ind == parent_ind) {
                Some((_, parent_node)) => {
                    self.nodes[child as usize].parent = Some(*parent_node);
                }
                None => match fallback {
                    Some(fb) => {
                        self.nodes[child as usize].parent = Some(fb);
                    }
                    None => {
                        self.report.unsupported_once(format!(
                            "parent ind {parent_ind} not converted; node {child} left at root"
                        ));
                    }
                },
            }
        }
        self.parent_links = pending;
    }

    fn finish_simple_layer(
        &mut self,
        node: NodeId,
        layer: &Value,
        name: &str,
        ind: i64,
    ) -> Result<Option<(i64, NodeId)>, CompileError> {
        if let Some(ks) = layer.get("ks") {
            self.apply_transform(node, ks, name)?;
        }
        if let Some(parent_ind) = layer.get("parent").and_then(Value::as_i64) {
            self.parent_links.push((node.0, parent_ind));
        }
        self.report
            .converted
            .push(format!("layer '{name}' converted"));
        Ok(Some((ind, node)))
    }

    fn process_text_layer(
        &mut self,
        layer: &Value,
        name: &str,
        ind: i64,
    ) -> Result<Option<(i64, NodeId)>, CompileError> {
        let Some(t) = layer.get("t") else {
            self.report.unsupported_once(format!(
                "layer '{name}': text layer without text properties"
            ));
            return Ok(None);
        };
        let karr = t
            .get("d")
            .and_then(|d| d.get("k"))
            .and_then(Value::as_array);
        let first = karr.and_then(|a| a.first()).and_then(|kf| kf.get("s"));
        let Some(doc) = first else {
            self.report
                .unsupported_once(format!("layer '{name}': empty text document"));
            return Ok(None);
        };
        if karr.is_some_and(|a| a.len() > 1) {
            self.report.approx_once(format!(
                "layer '{name}': animated text flattened to first keyframe"
            ));
        }
        let content = doc
            .get("t")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let size = doc.get("s").and_then(num).unwrap_or(0.0);
        if size <= 0.0 {
            self.report
                .unsupported_once(format!("layer '{name}': text with invalid size skipped"));
            return Ok(None);
        }
        let color = doc
            .get("fc")
            .and_then(color_of)
            .unwrap_or(Color::rgba(0.0, 0.0, 0.0, 1.0));
        let family = doc
            .get("f")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let font = if family.is_empty() {
            None
        } else {
            Some(FontRef {
                family,
                weight: 400,
                style: 0,
            })
        };
        let node = self.new_node(NodeKind::Text {
            content,
            rect: bitras_animation::Rect::new(0.0, 0.0, self.ctx.w as f32, self.ctx.h as f32),
            font,
            font_size: size as f32,
            color,
        });
        self.finish_simple_layer(node, layer, name, ind)
    }

    fn process_image_layer(
        &mut self,
        layer: &Value,
        name: &str,
        ind: i64,
    ) -> Result<Option<(i64, NodeId)>, CompileError> {
        let Some(ref_id) = layer
            .get("refId")
            .and_then(Value::as_str)
            .map(str::to_string)
        else {
            self.report
                .unsupported_once(format!("layer '{name}': image layer without refId"));
            return Ok(None);
        };
        let Some(pos) = self
            .assets
            .iter()
            .position(|a| a.get("id").and_then(Value::as_str) == Some(ref_id.as_str()))
        else {
            self.report
                .unsupported_once(format!("layer '{name}': image asset '{ref_id}' not found"));
            return Ok(None);
        };
        let asset = self.assets[pos].clone();
        let w = asset.get("w").and_then(num).unwrap_or(self.ctx.w);
        let h = asset.get("h").and_then(num).unwrap_or(self.ctx.h);
        // AssetId mapping: numeric asset id when parseable, else the
        // 1-based position in the composition assets array. The host
        // resolves AssetId to pixels (asset "p" data is not embedded).
        let asset_id = ref_id.parse::<u32>().unwrap_or(pos as u32 + 1);
        let node = self.new_node(NodeKind::Image {
            asset_id: AssetId(asset_id),
            rect: bitras_animation::Rect::new(0.0, 0.0, w as f32, h as f32),
        });
        self.finish_simple_layer(node, layer, name, ind)
    }

    fn process_precomp_layer(
        &mut self,
        layer: &Value,
        name: &str,
        ind: i64,
    ) -> Result<Option<(i64, NodeId)>, CompileError> {
        let Some(ref_id) = layer
            .get("refId")
            .and_then(Value::as_str)
            .map(str::to_string)
        else {
            self.report
                .unsupported_once(format!("layer '{name}': precomp layer without refId"));
            return Ok(None);
        };
        if self.precomp_stack.contains(&ref_id) {
            self.report.unsupported_once(format!(
                "layer '{name}': precomp cycle at '{ref_id}' skipped"
            ));
            return Ok(None);
        }
        let Some(asset) = self
            .assets
            .iter()
            .find(|a| a.get("id").and_then(Value::as_str) == Some(ref_id.as_str()))
            .cloned()
        else {
            self.report.unsupported_once(format!(
                "layer '{name}': precomp asset '{ref_id}' not found"
            ));
            return Ok(None);
        };
        let Some(asset_layers) = asset.get("layers").and_then(Value::as_array).cloned() else {
            self.report.unsupported_once(format!(
                "layer '{name}': precomp asset '{ref_id}' has no layers"
            ));
            return Ok(None);
        };
        if layer.get("lp").and_then(num) == Some(1.0) {
            self.report.approx_once(format!(
                "layer '{name}': precomp loop flattened to a single pass"
            ));
        }
        if layer.get("sr").and_then(num).is_some_and(|s| s != 1.0) {
            self.report
                .approx_once(format!("layer '{name}': precomp stretch ignored"));
        }
        let group = self.new_node(NodeKind::Group);
        if let Some(ks) = layer.get("ks") {
            self.apply_transform(group, ks, name)?;
        }
        if let Some(parent_ind) = layer.get("parent").and_then(Value::as_i64) {
            self.parent_links.push((group.0, parent_ind));
        }
        // Recurse with the asset's own timeline shifted by the
        // instance start time (`st`, in composition frames).
        let saved = self.ctx;
        let st_frames = layer.get("st").and_then(num).unwrap_or(0.0);
        self.ctx.ip = asset.get("ip").and_then(num).unwrap_or(0.0);
        self.ctx.op = asset.get("op").and_then(num).unwrap_or(saved.op);
        self.ctx.offset = saved.offset + st_frames / saved.fps;
        self.precomp_stack.push(ref_id);
        let mut local_map: Vec<(i64, NodeId)> = Vec::new();
        let mut result: Result<(), CompileError> = Ok(());
        for sub in asset_layers.iter().rev() {
            match self.process_layer(sub) {
                Ok(Some(pair)) => local_map.push(pair),
                Ok(None) => {}
                Err(e) => {
                    result = Err(e);
                    break;
                }
            }
        }
        self.precomp_stack.pop();
        self.ctx = saved;
        result?;
        let scope: Vec<u32> = local_map.iter().map(|(_, n)| n.0).collect();
        self.resolve_parent_links(&local_map, Some(group), &scope);
        for (_, node) in &local_map {
            if self.nodes[node.0 as usize].parent.is_none() {
                self.nodes[node.0 as usize].parent = Some(group);
            }
        }
        self.report
            .converted
            .push(format!("layer '{name}' (precomp) converted"));
        Ok(Some((ind, group)))
    }

    fn process_solid_layer(
        &mut self,
        layer: &Value,
        name: &str,
        ind: i64,
    ) -> Result<Option<(i64, NodeId)>, CompileError> {
        let w = layer.get("sw").and_then(num).unwrap_or(self.ctx.w) as f32;
        let h = layer.get("sh").and_then(num).unwrap_or(self.ctx.h) as f32;
        if w <= 0.0 || h <= 0.0 {
            self.report.unsupported_once(format!(
                "layer '{name}': solid layer with invalid size skipped"
            ));
            return Ok(None);
        }
        let parsed = match layer
            .get("sc")
            .filter(|sc| !self.expr_only_report(sc, name))
        {
            Some(sc) => Some(parse_anim(
                sc,
                &self.ctx,
                false,
                &|v| color_of(v).map(AnimValue::Color),
                name,
                &mut self.report,
            )?),
            None => None,
        };
        let fill = parsed.as_ref().and_then(|p| match p.base {
            AnimValue::Color(c) => Some(c),
            _ => None,
        });
        let pt = |x: f32, y: f32| Point::new(x, y);
        let node = self.new_node(NodeKind::Shape {
            path: Path::new(vec![
                PathCommand::MoveTo(pt(0.0, 0.0)),
                PathCommand::LineTo(pt(w, 0.0)),
                PathCommand::LineTo(pt(w, h)),
                PathCommand::LineTo(pt(0.0, h)),
                PathCommand::Close,
            ]),
            fill,
            stroke: None,
        });
        if let Some(frames) = parsed.and_then(|p| p.frames) {
            self.tracks
                .push(Track::new(node, Property::FillColor, frames));
        }
        self.finish_simple_layer(node, layer, name, ind)
    }

    pub(super) fn process_layer(
        &mut self,
        layer: &Value,
    ) -> Result<Option<(i64, NodeId)>, CompileError> {
        let out = self.process_layer_inner(layer)?;
        // F-234: attach the layer's static additive mask (if any) to
        // its root node; the bridge bakes it into the core clip path.
        if let Some((_, root)) = out {
            let name = layer.get("nm").and_then(Value::as_str).unwrap_or("layer");
            self.apply_layer_masks(layer, name, root)?;
            self.layer_visibility_track(layer, root);
            self.layer_blur_effect(layer, name, root)?;
            self.bake_time_remap(layer, name, root)?;
        }
        Ok(out)
    }

    fn process_layer_inner(
        &mut self,
        layer: &Value,
    ) -> Result<Option<(i64, NodeId)>, CompileError> {
        let name = layer
            .get("nm")
            .and_then(Value::as_str)
            .unwrap_or("layer")
            .to_string();
        let ty = layer.get("ty").and_then(Value::as_i64).unwrap_or(-1);
        let ind = layer.get("ind").and_then(Value::as_i64).unwrap_or(-1);
        self.note_layer_limits(layer, &name);
        match ty {
            5 => return self.process_text_layer(layer, &name, ind),
            2 => return self.process_image_layer(layer, &name, ind),
            0 => return self.process_precomp_layer(layer, &name, ind),
            1 => return self.process_solid_layer(layer, &name, ind),
            4 => {}
            other => {
                self.report
                    .unsupported_once(format!("layer '{name}': type {other} skipped"));
                return Ok(None);
            }
        }
        let Some(shapes) = layer.get("shapes").and_then(Value::as_array) else {
            self.report
                .unsupported_once(format!("layer '{name}': no shapes array"));
            return Ok(None);
        };
        let group = self.new_node(NodeKind::Group);
        if let Some(ks) = layer.get("ks") {
            self.apply_transform(group, ks, &name)?;
        }
        let shapes = shapes.clone();
        self.process_shapes(&shapes, group, &name)?;
        if let Some(parent_ind) = layer.get("parent").and_then(Value::as_i64) {
            self.parent_links.push((group.0, parent_ind));
        }
        self.report
            .converted
            .push(format!("layer '{name}' converted"));
        Ok(Some((ind, group)))
    }
}
