//! Offline Lottie (subset) -> `bitras-animation` compiler.
//!
//! This crate is a compiler, not a runtime: it parses Lottie JSON
//! into the animation IR once, and consumers ship/evaluate the
//! resulting [`ValidatedAnimation`] through the pure evaluator.
//! It never enters the per-frame path (plan sec.19.3).
//!
//! Support tiers are explicit, and gaps the compiler detects are
//! recorded in the returned [`Report`] instead of truncating geometry:
//!
//! - **L0:** shape layers with parenting; transforms (p/a/r/s/o plus
//!   sk/sa) static or keyframed (degrees->radians, percent->fraction);
//!   hold keyframes; temporal Bezier easing when in/out tangents
//!   agree across dimensions (otherwise linear + report entry);
//!   solid fill/stroke, static or keyframed.
//! - **L1:** shape paths, static or morphing between keyframes of
//!   identical vertex count and closedness (tangents elevated to
//!   cubics, so topology is preserved by construction); gradient
//!   fills (`gf`, linear/radial) static or keyframe-aligned; static
//!   rect/ellipse/star shapes (`rc`/`el`/`sr`) synthesized as paths
//!   (animated variants compile as path tracks; star roundness is
//!   approximated and reported); trim paths baked on a static base
//!   path (`m=1` parallel mode reported as sequential); precomps
//!   with `st` offsets; static text and image layers; solid-color
//!   layers.
//! - **L2:** morphs whose vertex count or closedness changes.
//!   Compilation fails with
//!   [`CompileError::UnsupportedMorph`] naming the layer/path;
//!   [`CompileOptions::lenient_morph`] resamples instead and reports
//!   every normalization (velato's silent min-vertex truncation is
//!   deliberately not adopted).
//!
//! Detected but unsupported: combined difference masks and
//! feathered masks (static and animated additive/subtractive/
//! inverted masks, trailing intersect masks, lone difference
//! masks, and Gaussian Blur layer effects compile,
//! F-234/F-260/F-262/F-263/F-275/F-276/F-266), mattes,
//! layer effects, expressions without baked values, separate-dimension
//! properties, dash arrays, unsupported gradient types, trim on an
//! animated base path
//! (ignored), animated text (first keyframe used), precomp loop/
//! stretch, missing assets and precomp cycles. Each
//! is listed in [`Report::unsupported`] or
//! [`Report::approximated`].
//!
//! # Example
//!
//! Compile a one-layer composition (see
//! `examples/minimal_compile.rs` for the annotated form):
//!
//! ```
//! use bitras_animation::Time;
//! use bitras_animation_lottie::compile_lottie;
//!
//! let json = r##"{"v":"5.7.4","fr":30,"ip":0,"op":30,"w":200,"h":200,"layers":[{"ind":1,"ty":4,"nm":"Sq","ks":{"o":{"a":0,"k":[100]},"r":{"a":0,"k":[0]},"p":{"a":1,"k":[{"t":0,"s":[0,0]},{"t":30,"s":[90,0]}]},"a":{"a":0,"k":[0,0]},"s":{"a":0,"k":[100,100]}},"shapes":[{"ty":"gr","it":[{"ty":"sh","ks":{"a":0,"k":{"v":[[0,0],[10,0],[10,10],[0,10]],"i":[[0,0],[0,0],[0,0],[0,0]],"o":[[0,0],[0,0],[0,0],[0,0]],"c":true}}},{"ty":"fl","c":{"a":0,"k":[1,0,0,1]},"o":{"a":0,"k":[100]}},{"ty":"tr","p":{"a":0,"k":[50,50]},"a":{"a":0,"k":[5,5]},"s":{"a":0,"k":[100,100]},"r":{"a":0,"k":[0]},"o":{"a":0,"k":[100]}}]}]}]}"##;
//! let out = compile_lottie(json).unwrap();
//! assert_eq!(out.validated.duration(), Time::from_seconds(1.0));
//! assert!(out.report.unsupported.is_empty());
//! ```

use bitras_animation::{
    paths_compatible, AnimValue, Animation, AssetId, Color, FontRef, Gradient, GradientStop,
    Interpolation, Keyframe, NodeId, NodeKind, Path, PathCommand, Point, Property, Scene,
    SceneNode, StrokeStyle, Time, Track, ValidatedAnimation, Vec2,
};
use serde_json::{json, Value};
use std::fmt;

/// What the compiler dropped, approximated, or converted.
// Layer-processing methods live in `builder.rs` (WP-19 split).
mod helpers;
mod parse_anim;

use parse_anim::{easing_for, parse_anim, ParsedAnim};

use helpers::{
    color_of, ellipse_shape_obj, ellipse_shape_value, flatten_path, num, nums, parse_gradient_fill,
    pick_sample, prop_samples, rect_shape_obj, rect_shape_value, scalar_of, shape_meta, shape_path,
    star_shape_obj, star_shape_value, static_nums, trim_frames, trim_resample, vec2_of, warn_if_3d,
    Ctx,
};
mod builder;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Report {
    pub converted: Vec<String>,
    pub approximated: Vec<String>,
    pub unsupported: Vec<String>,
}

impl Report {
    fn approx_once(&mut self, msg: String) {
        push_once(&mut self.approximated, msg);
    }
    fn unsupported_once(&mut self, msg: String) {
        push_once(&mut self.unsupported, msg);
    }
}

/// Expression-driven property with no baked keyframes
/// (`{"x": "..."}` only): values cannot be known statically.
fn expr_only(prop: &Value) -> bool {
    prop.is_object() && prop.get("x").is_some() && prop.get("k").is_none()
}

fn push_once(list: &mut Vec<String>, msg: String) {
    if !list.contains(&msg) {
        list.push(msg);
    }
}

/// Successful compilation: validated IR plus the diagnostic report.
pub struct CompileOutput {
    pub validated: ValidatedAnimation,
    pub report: Report,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CompileError {
    InvalidJson(String),
    MissingField(&'static str),
    InvalidNumber(&'static str),
    InvalidValue(String),
    InvalidKeyframes(String),
    NoLayers,
    UnsupportedMorph(String),
    Validation(String),
}

impl fmt::Display for CompileError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            CompileError::InvalidJson(e) => write!(f, "invalid Lottie JSON: {e}"),
            CompileError::MissingField(k) => write!(f, "missing required field '{k}'"),
            CompileError::InvalidNumber(k) => write!(f, "invalid numeric field '{k}'"),
            CompileError::InvalidValue(what) => write!(f, "invalid value for {what}"),
            CompileError::InvalidKeyframes(what) => write!(f, "invalid keyframes for {what}"),
            CompileError::NoLayers => write!(f, "composition has no layers"),
            CompileError::UnsupportedMorph(what) => {
                write!(
                    f,
                    "unsupported morph (vertex count/closedness change) in {what}"
                )
            }
            CompileError::Validation(e) => write!(f, "IR validation failed: {e}"),
        }
    }
}

impl std::error::Error for CompileError {}

struct Builder {
    nodes: Vec<SceneNode>,
    tracks: Vec<Track>,
    report: Report,
    ctx: Ctx,
    parent_links: Vec<(u32, i64)>, // (new node id, lottie parent ind)
    assets: Vec<Value>,
    precomp_stack: Vec<String>,
}

impl Builder {
    fn new_node(&mut self, kind: NodeKind) -> NodeId {
        let id = NodeId(self.nodes.len() as u32);
        self.nodes.push(SceneNode::new(id, kind));
        id
    }

    fn node_mut(&mut self, id: NodeId) -> &mut SceneNode {
        // Ids are allocated sequentially in push order, so the vec
        // index equals the dense id by construction.
        &mut self.nodes[id.0 as usize]
    }

    /// True when the property is expression-driven without baked
    /// values; reports it so callers skip the property (keeping
    /// the base value) instead of failing the whole compile.
    fn expr_only_report(&mut self, prop: &Value, label: &str) -> bool {
        if expr_only(prop) {
            self.report.unsupported_once(format!(
                "{label}: expression-driven property unsupported (skipped, base value kept)"
            ));
            true
        } else {
            false
        }
    }

    fn apply_parsed(
        &mut self,
        node: NodeId,
        property: Property,
        parsed: ParsedAnim,
        set_base: &dyn Fn(&mut SceneNode, AnimValue),
    ) {
        set_base(self.node_mut(node), parsed.base.clone());
        if let Some(frames) = parsed.frames {
            self.tracks.push(Track::new(node, property, frames));
        }
    }

    /// Apply a Lottie transform object (keys p/a/r/s/o, each an
    /// animated property) to a node's base transform/opacity.
    fn apply_transform(
        &mut self,
        node: NodeId,
        ks: &Value,
        label: &str,
    ) -> Result<(), CompileError> {
        for sep in ["px", "py", "rx", "ry", "rz"] {
            if ks.get(sep).is_some() {
                let converted = format!("{label}: separate-dimension property '{sep}' unsupported");
                self.report.unsupported_once(converted);
            }
        }
        if let Some(k) = ks.get("p").filter(|k| !self.expr_only_report(k, label)) {
            warn_if_3d(k, label, &mut self.report);
            let parsed = parse_anim(
                k,
                &self.ctx,
                false,
                &|v| vec2_of(v, 1.0).map(AnimValue::Vec2),
                label,
                &mut self.report,
            )?;
            self.apply_parsed(node, Property::Position, parsed, &|n, v| {
                if let AnimValue::Vec2(p) = v {
                    n.transform.position = p;
                }
            });
        }
        if let Some(k) = ks.get("a").filter(|k| !self.expr_only_report(k, label)) {
            warn_if_3d(k, label, &mut self.report);
            let parsed = parse_anim(
                k,
                &self.ctx,
                false,
                &|v| vec2_of(v, 1.0).map(AnimValue::Vec2),
                label,
                &mut self.report,
            )?;
            self.apply_parsed(node, Property::Anchor, parsed, &|n, v| {
                if let AnimValue::Vec2(p) = v {
                    n.transform.anchor = p;
                }
            });
        }
        if let Some(k) = ks.get("s").filter(|k| !self.expr_only_report(k, label)) {
            warn_if_3d(k, label, &mut self.report);
            let parsed = parse_anim(
                k,
                &self.ctx,
                false,
                &|v| vec2_of(v, 0.01).map(AnimValue::Vec2),
                label,
                &mut self.report,
            )?;
            self.apply_parsed(node, Property::Scale, parsed, &|n, v| {
                if let AnimValue::Vec2(p) = v {
                    n.transform.scale = p;
                }
            });
        }
        if let Some(k) = ks.get("r").filter(|k| !self.expr_only_report(k, label)) {
            let parsed = parse_anim(
                k,
                &self.ctx,
                false,
                &|v| {
                    let deg = scalar_of(v)?;
                    Some(AnimValue::Number(
                        (deg * std::f64::consts::PI / 180.0) as f32,
                    ))
                },
                label,
                &mut self.report,
            )?;
            self.apply_parsed(node, Property::Rotation, parsed, &|n, v| {
                if let AnimValue::Number(x) = v {
                    n.transform.rotation = x;
                }
            });
        }
        if let Some(k) = ks.get("sk").filter(|k| !self.expr_only_report(k, label)) {
            let parsed = parse_anim(
                k,
                &self.ctx,
                false,
                &|v| {
                    let deg = scalar_of(v)?;
                    Some(AnimValue::Number(
                        (deg * std::f64::consts::PI / 180.0) as f32,
                    ))
                },
                label,
                &mut self.report,
            )?;
            self.apply_parsed(node, Property::Skew, parsed, &|n, v| {
                if let AnimValue::Number(x) = v {
                    n.transform.skew = x;
                }
            });
        }
        if let Some(k) = ks.get("sa").filter(|k| !self.expr_only_report(k, label)) {
            let parsed = parse_anim(
                k,
                &self.ctx,
                false,
                &|v| {
                    let deg = scalar_of(v)?;
                    Some(AnimValue::Number(
                        (deg * std::f64::consts::PI / 180.0) as f32,
                    ))
                },
                label,
                &mut self.report,
            )?;
            self.apply_parsed(node, Property::SkewAxis, parsed, &|n, v| {
                if let AnimValue::Number(x) = v {
                    n.transform.skew_axis = x;
                }
            });
        }
        if let Some(k) = ks.get("o").filter(|k| !self.expr_only_report(k, label)) {
            let parsed = parse_anim(
                k,
                &self.ctx,
                false,
                &|v| {
                    let pct = scalar_of(v)?;
                    Some(AnimValue::Number((pct / 100.0).clamp(0.0, 1.0) as f32))
                },
                label,
                &mut self.report,
            )?;
            self.apply_parsed(node, Property::Opacity, parsed, &|n, v| {
                if let AnimValue::Number(x) = v {
                    n.opacity = x;
                }
            });
        }
        Ok(())
    }

    /// Static opacity factor of a paint item (`fl`/`st` `"o"`).
    /// Keyframed paint opacity is reported unsupported.
    fn paint_opacity(&mut self, item: &Value, label: &str) -> f32 {
        let Some(o) = item.get("o") else {
            return 1.0;
        };
        if expr_only(o) {
            self.report.unsupported_once(format!(
                "{label}: expression-driven paint opacity unsupported (treated as opaque)"
            ));
            return 1.0;
        }
        let inner = o.get("k").unwrap_or(o);
        if matches!(inner.as_array(), Some(a) if a.first().is_some_and(Value::is_object)) {
            self.report.unsupported_once(format!(
                "{label}: animated paint opacity unsupported (treated as opaque)"
            ));
            return 1.0;
        }
        nums(inner)
            .and_then(|a| a.first().copied())
            .map_or(1.0, |pct| (pct / 100.0).clamp(0.0, 1.0) as f32)
    }

    fn process_shapes(
        &mut self,
        items: &[Value],
        parent: NodeId,
        label: &str,
    ) -> Result<(), CompileError> {
        for item in items {
            let ty = item.get("ty").and_then(Value::as_str).unwrap_or("");
            match ty {
                "gr" => {
                    let group = self.new_node(NodeKind::Group);
                    self.node_mut(group).parent = Some(parent);
                    let glabel = format!(
                        "{label}/{}",
                        item.get("nm").and_then(Value::as_str).unwrap_or("group")
                    );
                    if let Some(tr) = item
                        .get("it")
                        .and_then(Value::as_array)
                        .iter()
                        .flat_map(|a| a.iter())
                        .find(|i| i.get("ty").and_then(Value::as_str) == Some("tr"))
                    {
                        self.apply_transform(group, tr, &glabel)?;
                    }
                    let children: Vec<Value> = item
                        .get("it")
                        .and_then(Value::as_array)
                        .cloned()
                        .unwrap_or_default();
                    self.process_shapes(&children, group, &glabel)?;
                }
                "sh" => {
                    self.process_shape(item, items, parent, label)?;
                }
                "rc" | "el" | "sr" => {
                    if ty == "sr" {
                        let roundness_nonzero = ["os", "is"].iter().any(|key| {
                            item.get(*key).is_some_and(|p| {
                                static_nums(p)
                                    .is_none_or(|a| a.first().copied().unwrap_or(0.0) != 0.0)
                            })
                        });
                        if roundness_nonzero {
                            self.report.approx_once(format!(
                                "{label}: polystar roundness ignored (sharp corners)"
                            ));
                        }
                    }
                    // Static rect/ellipse shapes synthesize an
                    // equivalent `sh` item and reuse that path.
                    // Animated size/center is reported unsupported.
                    let shape_obj = match ty {
                        "rc" => rect_shape_value(item),
                        "sr" => star_shape_value(item),
                        _ => ellipse_shape_value(item),
                    };
                    match shape_obj {
                        Some(shape_obj) => {
                            let fake = json!({
                                "ty": "sh",
                                "nm": item.get("nm").cloned().unwrap_or(Value::Null),
                                "ks": {"a": 0, "k": shape_obj},
                            });
                            self.process_shape(&fake, items, parent, label)?;
                        }
                        None => {
                            self.process_animated_generated(item, ty, items, parent, label)?;
                        }
                    }
                }
                "fl" | "st" | "tr" | "gf" | "gs" | "tm" => {
                    // Consumed by the sibling shape/group handling.
                }
                other => {
                    self.report
                        .unsupported_once(format!("{label}: shape item '{other}' skipped"));
                }
            }
        }
        Ok(())
    }

    /// Animated `rc`/`el`/`sr`: sample the numeric sub-properties
    /// (aligned like gradient fills), synthesize one shape object
    /// per sample, and delegate to the regular `sh` pipeline via a
    /// fake keyframed shape item. Easing is linearized (reported).
    fn process_animated_generated(
        &mut self,
        item: &Value,
        ty: &str,
        siblings: &[Value],
        parent: NodeId,
        label: &str,
    ) -> Result<(), CompileError> {
        type Samples = Vec<(Time, Vec<f64>, Interpolation)>;
        let mut samples_of = |key: &str| -> Result<Option<Samples>, CompileError> {
            match item.get(key) {
                Some(prop) => Ok(Some(prop_samples(
                    prop,
                    &self.ctx,
                    label,
                    &mut self.report,
                )?)),
                None => Ok(None),
            }
        };
        let p_samples = samples_of("p")?;
        let p_samples = p_samples.ok_or_else(|| CompileError::InvalidValue(label.to_string()))?;
        let is_sr = ty == "sr";
        let s_samples = if is_sr { None } else { samples_of("s")? };
        if !is_sr && s_samples.is_none() {
            return Err(CompileError::InvalidValue(label.to_string()));
        }
        let mut scalar_samples =
            |key: &str| -> Result<Option<Samples>, CompileError> { samples_of(key) };
        let (or_samples, ir_samples, r_samples) = if is_sr {
            (
                scalar_samples("or")?,
                scalar_samples("ir")?,
                scalar_samples("r")?,
            )
        } else if ty == "rc" {
            (None, None, scalar_samples("r")?)
        } else {
            (None, None, None)
        };
        // Star point count must be static (topology).
        let (points, is_star) = if is_sr {
            let pt = item
                .get("pt")
                .and_then(static_nums)
                .and_then(|a| a.first().copied())
                .ok_or_else(|| CompileError::UnsupportedMorph(label.to_string()))?;
            let inner_required = item
                .get("sy")
                .and_then(|v| static_nums(v).and_then(|a| a.first().copied()))
                .unwrap_or(2.0);
            (pt.round() as usize, inner_required == 1.0)
        } else {
            (0, false)
        };
        if is_sr && is_star && ir_samples.is_none() {
            return Err(CompileError::InvalidValue(label.to_string()));
        }
        let mut lists: Vec<&Samples> = vec![&p_samples];
        if let Some(s) = &s_samples {
            lists.push(s);
        }
        if let Some(s) = &or_samples {
            lists.push(s);
        }
        if let Some(s) = &ir_samples {
            lists.push(s);
        }
        if let Some(s) = &r_samples {
            lists.push(s);
        }
        let n = lists.iter().map(|l| l.len()).max().unwrap_or(0);
        if n <= 1 || lists.iter().any(|l| l.len() != 1 && l.len() != n) {
            // n==1 means fully static, which the static synth
            // already handled (or invalid); refuse rather than guess.
            return Err(CompileError::InvalidValue(label.to_string()));
        }
        let base_list = lists
            .iter()
            .find(|l| l.len() == n)
            .expect("one list has length n");
        if lists
            .iter()
            .filter(|l| l.len() == n)
            .any(|l| l.iter().zip(base_list.iter()).any(|(a, b)| a.0 != b.0))
        {
            return Err(CompileError::InvalidKeyframes(label.to_string()));
        }
        if lists
            .iter()
            .flat_map(|l| l.iter())
            .any(|s| s.2 != Interpolation::Linear)
        {
            self.report
                .approx_once(format!("{label}: animated {ty} easing linearized"));
        }
        let pair = |list: &Samples, idx: usize| -> Result<(f64, f64), CompileError> {
            let v = &pick_sample(list, idx).1;
            if v.len() < 2 {
                return Err(CompileError::InvalidValue(label.to_string()));
            }
            Ok((v[0], v[1]))
        };
        let scalar = |list: &Option<Samples>, idx: usize, default: f64| -> f64 {
            match list {
                Some(l) => pick_sample(l, idx).1.first().copied().unwrap_or(default),
                None => default,
            }
        };
        let mut kfs: Vec<Value> = Vec::with_capacity(n);
        for idx in 0..n {
            let (cx, cy) = pair(&p_samples, idx)?;
            let obj = match ty {
                "rc" => {
                    let s = s_samples.as_ref().expect("checked");
                    let (w, h) = pair(s, idx)?;
                    rect_shape_obj(cx, cy, w, h, scalar(&r_samples, idx, 0.0))
                }
                "sr" => {
                    let outer = scalar(&or_samples, idx, 0.0);
                    let inner = if is_star {
                        Some(scalar(&ir_samples, idx, 0.0))
                    } else {
                        None
                    };
                    star_shape_obj(
                        cx,
                        cy,
                        outer,
                        inner,
                        points,
                        scalar(&r_samples, idx, 0.0),
                        is_star,
                    )
                    .ok_or_else(|| CompileError::InvalidValue(label.to_string()))?
                }
                _ => {
                    let s = s_samples.as_ref().expect("checked");
                    let (w, h) = pair(s, idx)?;
                    ellipse_shape_obj(cx, cy, w, h)
                }
            };
            let time = pick_sample(base_list, idx).0;
            let frame = (time.0 - self.ctx.offset) * self.ctx.fps + self.ctx.ip;
            kfs.push(json!({"t": frame, "s": [obj]}));
        }
        let fake = json!({
            "ty": "sh",
            "nm": item.get("nm").cloned().unwrap_or(Value::Null),
            "ks": {"a": 1, "k": kfs},
        });
        self.process_shape(&fake, siblings, parent, label)
    }

    fn process_shape(
        &mut self,
        item: &Value,
        siblings: &[Value],
        parent: NodeId,
        layer_label: &str,
    ) -> Result<(), CompileError> {
        let name = item.get("nm").and_then(Value::as_str).unwrap_or("shape");
        let label = format!("{layer_label}/{name}");
        let find = |want: &str| {
            siblings
                .iter()
                .find(|i| i.get("ty").and_then(Value::as_str) == Some(want))
        };
        let ks = item
            .get("ks")
            .ok_or_else(|| CompileError::InvalidValue(label.clone()))?;
        if self.expr_only_report(ks, &label) {
            return Ok(());
        }
        let mut parsed = parse_anim(
            ks,
            &self.ctx,
            true,
            &|v| shape_path(v).map(AnimValue::Path),
            &label,
            &mut self.report,
        )?;
        let mut base_path = match &parsed.base {
            AnimValue::Path(p) => p.clone(),
            _ => unreachable!("path converter"),
        };
        if let Some(tm) = find("tm") {
            if parsed.frames.is_some() {
                self.report.unsupported_once(format!(
                    "{label}: trim paths on animated paths unsupported (trim ignored)"
                ));
            } else if let Some(frames) =
                trim_frames(&base_path, tm, &self.ctx, &label, &mut self.report)?
            {
                if let AnimValue::Path(p) = &frames[0].value {
                    base_path = p.clone();
                }
                parsed.frames = Some(frames);
            }
        }
        let mut fill: Option<Color> = None;
        let mut fill_frames: Option<Vec<Keyframe>> = None;
        if let Some(fl) = find("fl") {
            if let Some(ck) = fl.get("c").filter(|k| !self.expr_only_report(k, &label)) {
                let alpha = self.paint_opacity(fl, &label);
                let cp = parse_anim(
                    ck,
                    &self.ctx,
                    false,
                    &|v| color_of(v).map(AnimValue::Color),
                    &label,
                    &mut self.report,
                )?;
                let scale_alpha = |c: Color| Color::rgba(c.r, c.g, c.b, c.a * alpha);
                fill = match cp.base {
                    AnimValue::Color(c) => Some(scale_alpha(c)),
                    _ => None,
                };
                fill_frames = cp.frames.map(|frames| {
                    frames
                        .into_iter()
                        .map(|f| {
                            let value = match f.value {
                                AnimValue::Color(c) => AnimValue::Color(scale_alpha(c)),
                                other => other,
                            };
                            Keyframe::with_interpolation(f.time, value, f.interpolation)
                        })
                        .collect()
                });
            }
        }
        let mut stroke: Option<StrokeStyle> = None;
        let mut stroke_color_frames: Option<Vec<Keyframe>> = None;
        let mut stroke_width_frames: Option<Vec<Keyframe>> = None;
        if let Some(st) = find("st") {
            if st.get("d").is_some() {
                self.report
                    .unsupported_once(format!("{label}: stroke dash unsupported"));
            }
            let alpha = self.paint_opacity(st, &label);
            let mut color = Color::rgba(0.0, 0.0, 0.0, 1.0);
            if let Some(ck) = st.get("c").filter(|k| !self.expr_only_report(k, &label)) {
                let cp = parse_anim(
                    ck,
                    &self.ctx,
                    false,
                    &|v| color_of(v).map(AnimValue::Color),
                    &label,
                    &mut self.report,
                )?;
                if let AnimValue::Color(c) = cp.base {
                    color = Color::rgba(c.r, c.g, c.b, c.a * alpha);
                }
                stroke_color_frames = cp.frames.map(|frames| {
                    frames
                        .into_iter()
                        .map(|f| {
                            let value = match f.value {
                                AnimValue::Color(c) => {
                                    AnimValue::Color(Color::rgba(c.r, c.g, c.b, c.a * alpha))
                                }
                                other => other,
                            };
                            Keyframe::with_interpolation(f.time, value, f.interpolation)
                        })
                        .collect()
                });
            }
            let mut width = 0.0_f32;
            if let Some(wk) = st.get("w").filter(|k| !self.expr_only_report(k, &label)) {
                let wp = parse_anim(
                    wk,
                    &self.ctx,
                    false,
                    &|v| scalar_of(v).map(|w| AnimValue::Number(w as f32)),
                    &label,
                    &mut self.report,
                )?;
                if let AnimValue::Number(w) = wp.base {
                    width = w;
                }
                stroke_width_frames = wp.frames;
            }
            stroke = Some(StrokeStyle {
                color,
                width,
                dash: None,
                gradient: None,
            });
        }
        let mut gradient_frames: Option<Vec<Keyframe>> = None;
        if let Some(gf) = find("gf") {
            let alpha = self.paint_opacity(gf, &label);
            gradient_frames = parse_gradient_fill(gf, &self.ctx, alpha, &label, &mut self.report)?;
            if gradient_frames.is_some() && fill.is_some() {
                self.report.approx_once(format!(
                    "{label}: both solid and gradient fill present; gradient wins"
                ));
            }
        }
        // F-232 (eval D-43/D-17): gradient stroke (`gs`) parses like
        // the gradient fill and rides StrokeGradient tracks (the
        // bridge maps it onto PathStroke::gradient since F-221).
        let mut stroke_gradient_frames: Option<Vec<Keyframe>> = None;
        if let Some(gs) = find("gs") {
            let alpha = self.paint_opacity(gs, &label);
            if let Some(frames) =
                parse_gradient_fill(gs, &self.ctx, alpha, &label, &mut self.report)?
            {
                let base_gradient = match frames.first().map(|f| &f.value) {
                    Some(AnimValue::Gradient(g)) => Some(g.clone()),
                    _ => None,
                };
                if stroke.is_none() {
                    // No solid stroke item: the gradient stroke's own
                    // width drives a synthesized stroke (fallback
                    // color = first stop, black when none).
                    let mut width = 0.0_f32;
                    if let Some(wk) = gs.get("w").filter(|k| !self.expr_only_report(k, &label)) {
                        let wp = parse_anim(
                            wk,
                            &self.ctx,
                            false,
                            &|v| scalar_of(v).map(|w| AnimValue::Number(w as f32)),
                            &label,
                            &mut self.report,
                        )?;
                        if let AnimValue::Number(w) = wp.base {
                            width = w;
                        }
                    }
                    let color = base_gradient
                        .as_ref()
                        .and_then(|g| g.stops().first().map(|s| s.color))
                        .unwrap_or(Color::rgba(0.0, 0.0, 0.0, 1.0));
                    stroke = Some(StrokeStyle {
                        color,
                        width,
                        dash: None,
                        gradient: base_gradient.clone(),
                    });
                } else if let Some(st) = stroke.as_mut() {
                    st.gradient = base_gradient.clone();
                }
                stroke_gradient_frames = Some(frames);
            }
        }
        let shape = self.new_node(NodeKind::Shape {
            path: base_path,
            fill,
            stroke,
        });
        self.node_mut(shape).parent = Some(parent);
        if let Some(frames) = parsed.frames {
            self.tracks.push(Track::new(shape, Property::Path, frames));
        }
        if let Some(frames) = fill_frames {
            self.tracks
                .push(Track::new(shape, Property::FillColor, frames));
        }
        if let Some(frames) = stroke_color_frames {
            self.tracks
                .push(Track::new(shape, Property::StrokeColor, frames));
        }
        if let Some(frames) = stroke_width_frames {
            self.tracks
                .push(Track::new(shape, Property::StrokeWidth, frames));
        }
        if let Some(frames) = gradient_frames {
            // Static gradients are single-frame tracks (v0.2 design).
            self.tracks
                .push(Track::new(shape, Property::FillGradient, frames));
        }
        if let Some(frames) = stroke_gradient_frames {
            self.tracks
                .push(Track::new(shape, Property::StrokeGradient, frames));
        }
        Ok(())
    }

    /// Reverse every contour's winding (subtractive/inverted
    /// masks under NonZero fill read reversed subpaths as holes).
    fn reverse_path(p: &Path) -> Path {
        fn seg_end(c: &PathCommand) -> Option<Point> {
            match c {
                PathCommand::MoveTo(pt) | PathCommand::LineTo(pt) => Some(*pt),
                PathCommand::CubicTo { end, .. } => Some(*end),
                PathCommand::Close => None,
            }
        }
        let mut out: Vec<PathCommand> = Vec::with_capacity(p.commands.len());
        let mut contour: Vec<PathCommand> = Vec::new();
        fn flush(contour: &mut Vec<PathCommand>, out: &mut Vec<PathCommand>) {
            if contour.is_empty() {
                return;
            }
            let closed = matches!(contour.last(), Some(PathCommand::Close));
            let segs = &contour[..contour.len() - usize::from(closed)];
            if let Some(PathCommand::MoveTo(start)) = segs.first() {
                let ends: Vec<Point> = segs[1..].iter().filter_map(seg_end).collect();
                if let Some(last_end) = ends.last().copied().or(Some(*start)) {
                    out.push(PathCommand::MoveTo(last_end));
                    for (idx, seg) in segs[1..].iter().enumerate().rev() {
                        let target = if idx == 0 { *start } else { ends[idx - 1] };
                        match seg {
                            PathCommand::LineTo(_) => out.push(PathCommand::LineTo(target)),
                            PathCommand::CubicTo {
                                control1, control2, ..
                            } => out.push(PathCommand::CubicTo {
                                control1: *control2,
                                control2: *control1,
                                end: target,
                            }),
                            _ => {}
                        }
                    }
                    if closed {
                        out.push(PathCommand::Close);
                    }
                }
            }
            contour.clear();
        }
        for cmd in p.commands.iter().cloned() {
            if matches!(cmd, PathCommand::MoveTo(_)) && !contour.is_empty() {
                flush(&mut contour, &mut out);
            }
            let is_close = matches!(cmd, PathCommand::Close);
            contour.push(cmd);
            if is_close {
                flush(&mut contour, &mut out);
            }
        }
        flush(&mut contour, &mut out);
        Path::new(out)
    }

    fn rect_path(w: f64, h: f64) -> Path {
        Path::new(vec![
            PathCommand::MoveTo(Point::new(0.0, 0.0)),
            PathCommand::LineTo(Point::new(w as f32, 0.0)),
            PathCommand::LineTo(Point::new(w as f32, h as f32)),
            PathCommand::LineTo(Point::new(0.0, h as f32)),
            PathCommand::Close,
        ])
    }
}

/// Compiler options (additive; defaults preserve strict behavior).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CompileOptions {
    /// When true, morphs whose vertex count or closedness
    /// changes between keyframes are normalized (resampled to a
    /// common point count / the first keyframe's closedness)
    /// instead of failing with `UnsupportedMorph` (velato-style
    /// leniency, but every normalization is reported). Default
    /// false (strict, pre-F-147 behavior).
    pub lenient_morph: bool,
}

/// Compile Lottie JSON text (supported subset, plan sec.19.3) into a
/// validated animation plus a diagnostic report. Strict morphs.
pub fn compile_lottie(json: &str) -> Result<CompileOutput, CompileError> {
    compile_lottie_with_options(json, CompileOptions::default())
}

/// Compile with explicit options.
pub fn compile_lottie_with_options(
    json: &str,
    options: CompileOptions,
) -> Result<CompileOutput, CompileError> {
    let root: Value =
        serde_json::from_str(json).map_err(|e| CompileError::InvalidJson(e.to_string()))?;
    let fps = root
        .get("fr")
        .and_then(num)
        .filter(|f| *f > 0.0)
        .ok_or(CompileError::InvalidNumber("fr"))?;
    let ip = root.get("ip").and_then(num).unwrap_or(0.0);
    let op = root
        .get("op")
        .and_then(num)
        .filter(|o| *o > ip)
        .ok_or(CompileError::InvalidNumber("op"))?;
    let layers = root
        .get("layers")
        .and_then(Value::as_array)
        .ok_or(CompileError::MissingField("layers"))?;
    if layers.is_empty() {
        return Err(CompileError::NoLayers);
    }
    let mut builder = Builder {
        nodes: Vec::new(),
        tracks: Vec::new(),
        report: Report::default(),
        ctx: Ctx {
            fps,
            ip,
            op,
            w: root.get("w").and_then(num).unwrap_or(0.0),
            h: root.get("h").and_then(num).unwrap_or(0.0),
            offset: 0.0,
            lenient_morph: options.lenient_morph,
        },
        parent_links: Vec::new(),
        assets: root
            .get("assets")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default(),
        precomp_stack: Vec::new(),
    };
    // Lottie lists layers top-first; IR draw order is bottom-first.
    let mut id_map: Vec<(i64, NodeId)> = Vec::new();
    for layer in layers.iter().rev() {
        if let Some((ind, node)) = builder.process_layer(layer)? {
            id_map.push((ind, node));
        }
    }
    let all_ids: Vec<u32> = (0..builder.nodes.len() as u32).collect();
    builder.resolve_parent_links(&id_map, None, &all_ids);
    let node_count = builder.nodes.len();
    let track_count = builder.tracks.len();
    builder.report.converted.push(format!(
        "composition: {node_count} nodes, {track_count} tracks, {:.3}s at {fps}fps",
        (op - ip) / fps
    ));
    let animation = Animation {
        duration: Time::from_seconds((op - ip) / fps),
        frame_rate: fps as f32,
        scene: Scene {
            nodes: builder.nodes,
        },
        tracks: builder.tracks,
    };
    let validated = ValidatedAnimation::try_from(animation)
        .map_err(|e| CompileError::Validation(format!("{e:?}")))?;
    Ok(CompileOutput {
        validated,
        report: builder.report,
    })
}
