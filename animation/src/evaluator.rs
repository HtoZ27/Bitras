//! Deterministic evaluation: `ValidatedAnimation + t -> states`.
//!
//! The evaluator owns preallocated storage sized once at
//! construction (states, parents, topological order, component
//! scratch, cloned tracks); [`Evaluator::evaluate`] performs no
//! allocation except cloning sampled gradient stops on
//! `FillGradient` tracks, and no validation. Determinism contract: the same
//! animation and time produce bit-identical states on the same
//! platform and binary, regardless of call history. (Across
//! platforms, pure-arithmetic trig keeps results identical too;
//! only residual libm-style variance was removed by construction
//! in `math`.)
//!
//! Semantics frozen in plan sec.16: input time is sanitized
//! (NaN -> 0, clamped to `[0, duration]`); animated values replace
//! base values outright (no accumulation; cross-animation mixing
//! is the [`Mixer`] in this module); sampled Opacity/Color are
//! clamped to `[0, 1]` and
//! StrokeWidth to >= 0 after easing, so overshoot shows in motion
//! but never escapes the domain; rotations interpolate raw in
//! radians with no wrap adjustment; `NodeState.opacity` is the
//! *effective* (ancestor-accumulated) opacity.

use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;
use core::fmt;

use crate::animation::{Property, Track, ValidatedAnimation};
use crate::math::{Color, Matrix2D, Rect, Transform};
use crate::scene::NodeId;
use crate::time::Time;
use crate::value::{paths_compatible, AnimValue, Gradient, PathCommand};

/// A slice of the evaluator-owned path buffer holding one node's
/// morphed geometry for this evaluation.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PathBufferRange {
    pub start: u32,
    pub len: u32,
}

/// Animated paint/geometry overrides for one node -- present only
/// when a track actually animates that property.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct NodeOverrides {
    pub fill: Option<Color>,
    pub stroke_color: Option<Color>,
    pub stroke_width: Option<f32>,
    /// Morphed geometry in `EvaluatedScene::path_buffer`.
    pub path: Option<PathBufferRange>,
    /// Animated mask geometry in `EvaluatedScene::path_buffer`
    /// (F-262, eval D-43).
    pub mask: Option<PathBufferRange>,
    pub fill_gradient: Option<Gradient>,
    /// Gradient stroke override (F-232).
    pub stroke_gradient: Option<Gradient>,
    pub clip: Option<Rect>,
}

/// Evaluated state of one node at the sampled time.
#[derive(Clone, Debug, PartialEq)]
pub struct NodeState {
    /// Local matrix (from evaluated transform components).
    pub local: Matrix2D,
    /// World matrix (ancestors composed, root-down).
    pub world: Matrix2D,
    /// Effective opacity: own (possibly animated) opacity times
    /// every ancestor's effective opacity.
    pub opacity: f32,
    /// Effective visibility: own (possibly animated) visibility AND
    /// every ancestor's effective visibility.
    pub visible: bool,
    /// Own blur radius in px (never accumulated; F-266).
    pub blur: f32,
    /// Paint overrides from tracks, if any.
    pub overrides: NodeOverrides,
}

impl Default for NodeState {
    fn default() -> Self {
        Self {
            local: Matrix2D::IDENTITY,
            world: Matrix2D::IDENTITY,
            opacity: 1.0,
            visible: true,
            blur: 0.0,
            overrides: NodeOverrides::default(),
        }
    }
}

/// The full evaluated scene at one moment. `states` is indexed
/// directly by `NodeId.0` (ids are dense in a validated scene).
#[derive(Clone, Debug, PartialEq)]
pub struct EvaluatedScene {
    /// The sanitized time that produced these states.
    pub time: Time,
    pub states: Vec<NodeState>,
    /// Morphed path commands for this evaluation, addressed by
    /// `NodeOverrides::path` ranges. Cleared and rewritten on every
    /// `evaluate` call (capacity retained after construction).
    pub path_buffer: Vec<PathCommand>,
}

/// Stateful sampler bound to one [`ValidatedAnimation`]'s data
/// (tracks cloned at construction; the animation itself is only
/// borrowed by the caller for building other evaluators).
pub struct Evaluator {
    evaluated: EvaluatedScene,
    parents: Vec<Option<usize>>,
    /// Topological order (ancestors strictly before descendants).
    order: Vec<u32>,
    base_components: Vec<Transform>,
    components: Vec<Transform>,
    base_opacity: Vec<f32>,
    own_opacity: Vec<f32>,
    base_visible: Vec<bool>,
    own_visible: Vec<bool>,
    base_blur: Vec<f32>,
    own_blur: Vec<f32>,
    tracks: Vec<Track>,
    duration: f64,
}

fn clamp01(x: f32) -> f32 {
    if x.is_nan() {
        0.0
    } else {
        x.clamp(0.0, 1.0)
    }
}

fn clamp_color(c: Color) -> Color {
    Color::rgba(clamp01(c.r), clamp01(c.g), clamp01(c.b), clamp01(c.a))
}

impl Evaluator {
    /// Preallocate every buffer once, from a validated animation.
    pub fn new(validated: &ValidatedAnimation) -> Self {
        let scene = validated.scene();
        let n = scene.len();
        let mut parents = alloc::vec![None; n];
        let mut base_components = alloc::vec![Transform::default(); n];
        let mut base_opacity = alloc::vec![1.0f32; n];
        let mut base_visible = alloc::vec![true; n];
        let mut base_blur = alloc::vec![0.0f32; n];
        for node in &scene.nodes {
            let id = node.id.0 as usize;
            parents[id] = node.parent.map(|p| p.0 as usize);
            base_components[id] = node.transform;
            base_opacity[id] = node.opacity;
            base_visible[id] = node.visible;
            base_blur[id] = node.blur.max(0.0);
        }
        // Iterative topological order: walk parent chains with an
        // explicit stack, appending root-first. Validated acyclic
        // and depth-bounded, so this always terminates.
        let mut visited = alloc::vec![false; n];
        let mut order: Vec<u32> = Vec::with_capacity(n);
        for start in 0..n as u32 {
            if visited[start as usize] {
                continue;
            }
            let mut path: Vec<u32> = Vec::new();
            let mut cur = start;
            loop {
                if visited[cur as usize] {
                    break;
                }
                path.push(cur);
                match parents[cur as usize] {
                    Some(p) => cur = p as u32,
                    None => break,
                }
            }
            while let Some(id) = path.pop() {
                visited[id as usize] = true;
                order.push(id);
            }
        }
        let path_capacity: usize = validated
            .tracks()
            .iter()
            .filter(|t| t.property == Property::Path)
            .map(|t| {
                t.keyframes
                    .iter()
                    .filter_map(|kf| match &kf.value {
                        AnimValue::Path(p) => Some(p.commands.len()),
                        _ => None,
                    })
                    .max()
                    .unwrap_or(0)
            })
            .sum();
        Self {
            evaluated: EvaluatedScene {
                time: Time::ZERO,
                states: alloc::vec![NodeState::default(); n],
                path_buffer: Vec::with_capacity(path_capacity),
            },
            parents,
            order,
            components: base_components.clone(),
            base_components,
            own_opacity: base_opacity.clone(),
            base_opacity,
            own_visible: base_visible.clone(),
            base_visible,
            own_blur: base_blur.clone(),
            base_blur,
            tracks: validated.tracks().to_vec(),
            duration: validated.duration().0,
        }
    }

    /// Sample the animation at `time`. No allocation, no
    /// validation (input time is sanitized, see module docs).
    pub fn evaluate(&mut self, time: Time) -> &EvaluatedScene {
        self.sample_locals(time);
        self.compose();
        &self.evaluated
    }

    /// Reset + track sampling only (locals and overrides), without
    /// hierarchy composition. The Mixer builds on this.
    pub(crate) fn sample_locals(&mut self, time: Time) {
        let d = self.duration;
        let t = if time.0.is_nan() {
            0.0
        } else if time.0 == f64::INFINITY {
            d
        } else if time.0 == f64::NEG_INFINITY {
            0.0
        } else {
            time.0.clamp(0.0, d)
        };
        self.evaluated.time = Time(t);
        self.components.copy_from_slice(&self.base_components);
        self.own_opacity.copy_from_slice(&self.base_opacity);
        self.own_visible.copy_from_slice(&self.base_visible);
        self.own_blur.copy_from_slice(&self.base_blur);
        for state in &mut self.evaluated.states {
            state.overrides = NodeOverrides::default();
        }
        self.evaluated.path_buffer.clear();

        let sample_time = Time(t);
        for track in &self.tracks {
            let id = track.node.0 as usize;
            if track.property == Property::Path || track.property == Property::MaskPath {
                let start = self.evaluated.path_buffer.len() as u32;
                if track.sample_path_into(sample_time, &mut self.evaluated.path_buffer) {
                    let len = self.evaluated.path_buffer.len() as u32 - start;
                    let range = PathBufferRange { start, len };
                    if track.property == Property::Path {
                        self.evaluated.states[id].overrides.path = Some(range);
                    } else {
                        self.evaluated.states[id].overrides.mask = Some(range);
                    }
                }
                continue;
            }
            let Some(value) = track.sample(sample_time) else {
                continue;
            };
            match (track.property, value) {
                (Property::Position, AnimValue::Vec2(v)) => self.components[id].position = v,
                (Property::Anchor, AnimValue::Vec2(v)) => self.components[id].anchor = v,
                (Property::Scale, AnimValue::Vec2(v)) => self.components[id].scale = v,
                (Property::Rotation, AnimValue::Number(v)) => self.components[id].rotation = v,
                (Property::Skew, AnimValue::Number(v)) => self.components[id].skew = v,
                (Property::SkewAxis, AnimValue::Number(v)) => self.components[id].skew_axis = v,
                (Property::Opacity, AnimValue::Number(v)) => self.own_opacity[id] = clamp01(v),
                (Property::Visible, AnimValue::Number(v)) => self.own_visible[id] = v > 0.5,
                (Property::Blur, AnimValue::Number(v)) => {
                    self.own_blur[id] = if v.is_nan() { 0.0 } else { v.max(0.0) }
                }
                (Property::FillColor, AnimValue::Color(c)) => {
                    self.evaluated.states[id].overrides.fill = Some(clamp_color(c))
                }
                (Property::StrokeColor, AnimValue::Color(c)) => {
                    self.evaluated.states[id].overrides.stroke_color = Some(clamp_color(c))
                }
                (Property::StrokeWidth, AnimValue::Number(v)) => {
                    self.evaluated.states[id].overrides.stroke_width =
                        Some(if v.is_nan() { 0.0 } else { v.max(0.0) });
                }
                (Property::FillGradient, AnimValue::Gradient(mut g)) => {
                    for stop in g.stops_mut() {
                        stop.color = clamp_color(stop.color);
                    }
                    self.evaluated.states[id].overrides.fill_gradient = Some(g);
                }
                (Property::StrokeGradient, AnimValue::Gradient(mut g)) => {
                    for stop in g.stops_mut() {
                        stop.color = clamp_color(stop.color);
                    }
                    self.evaluated.states[id].overrides.stroke_gradient = Some(g);
                }
                (Property::ClipRect, AnimValue::Rect(r)) => {
                    let nonneg = |x: f32| if x.is_nan() { 0.0 } else { x.max(0.0) };
                    self.evaluated.states[id].overrides.clip = Some(Rect {
                        width: nonneg(r.width),
                        height: nonneg(r.height),
                        ..r
                    });
                }
                _ => {}
            }
        }
    }

    /// Hierarchy composition of the currently sampled locals.
    pub(crate) fn compose(&mut self) {
        compose_states(
            &mut self.evaluated.states,
            &self.parents,
            &self.order,
            &self.components,
            &self.own_opacity,
            &self.own_visible,
            &self.own_blur,
        );
    }
}

/// Root-down composition shared by `Evaluator` and `Mixer`.
pub(crate) fn compose_states(
    states: &mut [NodeState],
    parents: &[Option<usize>],
    order: &[u32],
    components: &[Transform],
    own_opacity: &[f32],
    own_visible: &[bool],
    own_blur: &[f32],
) {
    for &id in order {
        let idx = id as usize;
        let local = components[idx].to_matrix();
        let (world, parent_opacity, parent_visible) = match parents[idx] {
            Some(p) => {
                let pw = states[p].world;
                let po = states[p].opacity;
                let pv = states[p].visible;
                (pw.compose(local), po, pv)
            }
            None => (local, 1.0, true),
        };
        let state = &mut states[idx];
        state.local = local;
        state.world = world;
        state.opacity = parent_opacity * own_opacity[idx];
        state.visible = parent_visible && own_visible[idx];
        state.blur = own_blur[idx];
    }
}

/// How source animations are combined (plan section 19.1 semantics,
/// implemented for end users in F-142; the earlier "no consumer,
/// defer" gate was corrected: this is a library, its consumers are
/// downstream users, not only in-repo applications).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MixMode {
    /// Normalized weighted average of per-source local values.
    Blend,
    /// First source's base plus the weighted sum of every source's
    /// delta from its own base (transform/opacity deltas; paint and
    /// geometry follow the first source). Weights are NOT normalized.
    Additive,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MixError {
    Empty,
    InvalidWeight,
    ZeroTotalWeight,
    /// Scenes differ in size, node order, parents, or kinds.
    SceneMismatch(String),
    /// Path geometries animated for a node are not mutually
    /// topologically compatible across sources.
    PathTopologyMismatch(NodeId),
    GradientTopologyMismatch(NodeId),
    /// A paint property is animated for a node by some sources but
    /// has no effective value (track or base) in another source.
    PropertyCoverageMismatch(NodeId, Property),
}

impl fmt::Display for MixError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            MixError::Empty => f.write_str("mixer needs at least one source"),
            MixError::InvalidWeight => f.write_str("mixer weights must be finite and >= 0"),
            MixError::ZeroTotalWeight => f.write_str("blend weights sum to zero"),
            MixError::SceneMismatch(what) => write!(f, "source scenes do not match: {what}"),
            MixError::PathTopologyMismatch(id) => {
                write!(
                    f,
                    "incompatible path topology across sources for node {}",
                    id.0
                )
            }
            MixError::GradientTopologyMismatch(id) => {
                write!(
                    f,
                    "incompatible gradient topology across sources for node {}",
                    id.0
                )
            }
            MixError::PropertyCoverageMismatch(id, prop) => write!(
                f,
                "property {prop:?} has no effective value in every source for node {}",
                id.0
            ),
        }
    }
}

struct SourceBases {
    fill: Vec<Option<Color>>,
    stroke_color: Vec<Option<Color>>,
    stroke_width: Vec<Option<f32>>,
    clip: Vec<Option<Rect>>,
    path: Vec<Option<crate::value::Path>>,
    mask: Vec<Option<crate::value::Path>>,
}

impl SourceBases {
    fn from_scene(scene: &crate::scene::Scene) -> Self {
        let n = scene.len();
        let mut bases = Self {
            fill: alloc::vec![None; n],
            stroke_color: alloc::vec![None; n],
            stroke_width: alloc::vec![None; n],
            clip: alloc::vec![None; n],
            path: alloc::vec![None; n],
            mask: alloc::vec![None; n],
        };
        for node in &scene.nodes {
            let i = node.id.0 as usize;
            bases.clip[i] = node.clip;
            bases.mask[i] = node.mask_path.clone();
            if let crate::scene::NodeKind::Shape { path, fill, stroke } = &node.kind {
                bases.fill[i] = *fill;
                bases.path[i] = Some(path.clone());
                if let Some(s) = stroke {
                    bases.stroke_color[i] = Some(s.color);
                    bases.stroke_width[i] = Some(s.width);
                }
            }
        }
        bases
    }
}

struct MixSource {
    evaluator: Evaluator,
    bases: SourceBases,
}

#[derive(Clone, Copy, Default)]
struct MixFlags {
    fill: bool,
    stroke_color: bool,
    stroke_width: bool,
    gradient: bool,
    stroke_gradient: bool,
    clip: bool,
    path: bool,
    mask: bool,
}

/// Blends several validated animations with identical scene structure
/// into one evaluated scene. Blending happens on LOCAL values
/// (transform components, own opacity, effective paint) before
/// hierarchy composition -- never on composed world matrices.
///
/// ```text
/// sample source locals -> mix locals -> compose world
/// ```
///
/// Semantics (frozen, plan sec.19.1):
/// - `Blend`: weights normalized to sum 1 (incremental weighted
///   average in source order). Rotations lerp raw, like the
///   evaluator's own track sampling.
/// - `Additive`: result = first source's base +
///   sum(w_i * (local_i - base_i)) over all sources for transform
///   components and own opacity (clamped to [0,1] at the end);
///   paint/geometry follow the first source. Weights unnormalized.
/// - Paint properties blend their EFFECTIVE values (override, else
///   that source's base). If some source has no effective value for
///   an animated paint property of a node, construction fails with
///   `PropertyCoverageMismatch` rather than guessing.
/// - Path morphs blend command-wise; all base/keyframe paths for a
///   morphed node must be mutually topologically compatible, and
///   all gradient keyframes mutually compatible, checked once at
///   construction (`PathTopologyMismatch` / `GradientTopologyMismatch`).
/// - Each source sanitizes time against its own duration; the
///   output scene time echoes the input clamped to the longest
///   source duration (NaN -> 0).
pub struct Mixer {
    mode: MixMode,
    sources: Vec<MixSource>,
    weights: Vec<f32>,
    first_validated: ValidatedAnimation,
    parents: Vec<Option<usize>>,
    order: Vec<u32>,
    evaluated: EvaluatedScene,
    components: Vec<Transform>,
    own_opacity: Vec<f32>,
    own_visible: Vec<bool>,
    own_blur: Vec<f32>,
    flags: Vec<MixFlags>,
    acc_paths: Vec<Vec<PathCommand>>,
    acc_masks: Vec<Vec<PathCommand>>,
    max_duration: f64,
}

fn kind_tag(kind: &crate::scene::NodeKind) -> u8 {
    match kind {
        crate::scene::NodeKind::Group => 0,
        crate::scene::NodeKind::Shape { .. } => 1,
        crate::scene::NodeKind::Image { .. } => 2,
        crate::scene::NodeKind::Text { .. } => 3,
    }
}

fn lerp_f32(a: f32, b: f32, t: f64) -> f32 {
    (f64::from(a) + (f64::from(b) - f64::from(a)) * t) as f32
}

fn lerp_vec2(a: crate::math::Vec2, b: crate::math::Vec2, t: f64) -> crate::math::Vec2 {
    crate::math::Vec2::new(lerp_f32(a.x, b.x, t), lerp_f32(a.y, b.y, t))
}

fn lerp_rect(a: Rect, b: Rect, t: f64) -> Rect {
    Rect {
        x: lerp_f32(a.x, b.x, t),
        y: lerp_f32(a.y, b.y, t),
        width: lerp_f32(a.width, b.width, t),
        height: lerp_f32(a.height, b.height, t),
    }
}

fn sanitize_time(time: Time, duration: f64) -> f64 {
    if time.0.is_nan() || time.0 == f64::NEG_INFINITY {
        0.0
    } else if time.0 == f64::INFINITY {
        duration
    } else {
        time.0.clamp(0.0, duration)
    }
}

fn eff_fill(src: &MixSource, i: usize) -> Option<Color> {
    src.evaluator.evaluated.states[i]
        .overrides
        .fill
        .or(src.bases.fill[i])
}

fn eff_stroke_color(src: &MixSource, i: usize) -> Option<Color> {
    src.evaluator.evaluated.states[i]
        .overrides
        .stroke_color
        .or(src.bases.stroke_color[i])
}

fn eff_stroke_width(src: &MixSource, i: usize) -> Option<f32> {
    src.evaluator.evaluated.states[i]
        .overrides
        .stroke_width
        .or(src.bases.stroke_width[i])
}

fn eff_clip(src: &MixSource, i: usize) -> Option<Rect> {
    src.evaluator.evaluated.states[i]
        .overrides
        .clip
        .or(src.bases.clip[i])
}

fn eff_path(src: &MixSource, i: usize) -> &[PathCommand] {
    if let Some(range) = src.evaluator.evaluated.states[i].overrides.path {
        let buf = &src.evaluator.evaluated.path_buffer;
        let start = range.start as usize;
        let end = start + range.len as usize;
        if end <= buf.len() {
            return &buf[start..end];
        }
        return &[];
    }
    match &src.bases.path[i] {
        Some(p) => &p.commands,
        None => &[],
    }
}

fn eff_mask(src: &MixSource, i: usize) -> &[PathCommand] {
    if let Some(range) = src.evaluator.evaluated.states[i].overrides.mask {
        let buf = &src.evaluator.evaluated.path_buffer;
        let start = range.start as usize;
        let end = start + range.len as usize;
        if end <= buf.len() {
            return &buf[start..end];
        }
        return &[];
    }
    match &src.bases.mask[i] {
        Some(p) => &p.commands,
        None => &[],
    }
}

impl Mixer {
    pub fn blend(sources: &[(&ValidatedAnimation, f32)]) -> Result<Self, MixError> {
        Self::new(sources, MixMode::Blend)
    }

    pub fn additive(sources: &[(&ValidatedAnimation, f32)]) -> Result<Self, MixError> {
        Self::new(sources, MixMode::Additive)
    }

    pub fn new(sources: &[(&ValidatedAnimation, f32)], mode: MixMode) -> Result<Self, MixError> {
        if sources.is_empty() {
            return Err(MixError::Empty);
        }
        for (_, w) in sources {
            if !w.is_finite() || *w < 0.0 {
                return Err(MixError::InvalidWeight);
            }
        }
        // Normalize via f64 relative to the largest weight so finite large
        // weights (e.g. [f32::MAX, f32::MAX]) do not sum to +inf and collapse
        // every weight to zero. Additive mode keeps raw weights below.
        let max_weight = sources.iter().map(|(_, w)| *w).fold(0.0_f32, f32::max);
        let total: f64 = sources
            .iter()
            .map(|(_, w)| f64::from(*w) / f64::from(max_weight))
            .sum();
        if mode == MixMode::Blend && (!total.is_finite() || total <= 0.0) {
            return Err(MixError::ZeroTotalWeight);
        }
        let first_scene = sources[0].0.scene();
        let n = first_scene.len();
        // Scene structure: same count, same (id, parent, kind) sequence.
        for (si, (validated, _)) in sources.iter().enumerate().skip(1) {
            let scene = validated.scene();
            if scene.len() != n {
                return Err(MixError::SceneMismatch(format!(
                    "source {si} has {} nodes, first has {n}",
                    scene.len()
                )));
            }
            for (a, b) in first_scene.nodes.iter().zip(&scene.nodes) {
                if a.id != b.id || a.parent != b.parent || kind_tag(&a.kind) != kind_tag(&b.kind) {
                    return Err(MixError::SceneMismatch(format!(
                        "source {si} node {} differs in id/parent/kind",
                        a.id.0
                    )));
                }
            }
        }
        // Per-node animated-paint coverage flags.
        let mut flags = alloc::vec![MixFlags::default(); n];
        for (validated, _) in sources {
            for track in validated.tracks() {
                let f = &mut flags[track.node.0 as usize];
                match track.property {
                    Property::FillColor => f.fill = true,
                    Property::StrokeColor => f.stroke_color = true,
                    Property::StrokeWidth => f.stroke_width = true,
                    Property::FillGradient => f.gradient = true,
                    Property::StrokeGradient => f.stroke_gradient = true,
                    Property::ClipRect => f.clip = true,
                    Property::Path => f.path = true,
                    Property::MaskPath => f.mask = true,
                    _ => {}
                }
            }
        }
        let bases_list: Vec<SourceBases> = sources
            .iter()
            .map(|(v, _)| SourceBases::from_scene(v.scene()))
            .collect();
        // Effective-value coverage for animated paint properties.
        let has_track = |validated: &ValidatedAnimation, node: usize, prop: Property| {
            validated
                .tracks()
                .iter()
                .any(|t| t.node.0 as usize == node && t.property == prop)
        };
        for (node, f_ref) in flags.iter().enumerate() {
            let id = NodeId(node as u32);
            let f = *f_ref;
            for (si, (validated, _)) in sources.iter().enumerate() {
                let b = &bases_list[si];
                let missing = |prop: Property| MixError::PropertyCoverageMismatch(id, prop);
                if f.fill
                    && !has_track(validated, node, Property::FillColor)
                    && b.fill[node].is_none()
                {
                    return Err(missing(Property::FillColor));
                }
                if f.stroke_color
                    && !has_track(validated, node, Property::StrokeColor)
                    && b.stroke_color[node].is_none()
                {
                    return Err(missing(Property::StrokeColor));
                }
                if f.stroke_width
                    && !has_track(validated, node, Property::StrokeWidth)
                    && b.stroke_width[node].is_none()
                {
                    return Err(missing(Property::StrokeWidth));
                }
                if f.clip
                    && !has_track(validated, node, Property::ClipRect)
                    && b.clip[node].is_none()
                {
                    return Err(missing(Property::ClipRect));
                }
                if f.gradient && !has_track(validated, node, Property::FillGradient) {
                    return Err(missing(Property::FillGradient));
                }
                if f.stroke_gradient && !has_track(validated, node, Property::StrokeGradient) {
                    return Err(missing(Property::StrokeGradient));
                }
            }
            // Cross-source mask topology (only where some source morphs).
            if f.mask {
                let mut masks: Vec<&crate::value::Path> = Vec::new();
                for (si, (validated, _)) in sources.iter().enumerate() {
                    if let Some(p) = &bases_list[si].mask[node] {
                        masks.push(p);
                    }
                    for track in validated.tracks() {
                        if track.node.0 as usize == node && track.property == Property::MaskPath {
                            for kf in &track.keyframes {
                                if let AnimValue::Path(p) = &kf.value {
                                    masks.push(p);
                                }
                            }
                        }
                    }
                }
                for a in &masks {
                    for b in &masks {
                        if !paths_compatible(a, b) {
                            return Err(MixError::PathTopologyMismatch(id));
                        }
                    }
                }
            }
            // Cross-source path topology (only where some source morphs).
            if f.path {
                let mut paths: Vec<&crate::value::Path> = Vec::new();
                for (si, (validated, _)) in sources.iter().enumerate() {
                    if let Some(p) = &bases_list[si].path[node] {
                        paths.push(p);
                    }
                    for track in validated.tracks() {
                        if track.node.0 as usize == node && track.property == Property::Path {
                            for kf in &track.keyframes {
                                if let AnimValue::Path(p) = &kf.value {
                                    paths.push(p);
                                }
                            }
                        }
                    }
                }
                for a in &paths {
                    for b in &paths {
                        if !paths_compatible(a, b) {
                            return Err(MixError::PathTopologyMismatch(id));
                        }
                    }
                }
            }
            for (flag, prop) in [
                (f.gradient, Property::FillGradient),
                (f.stroke_gradient, Property::StrokeGradient),
            ] {
                if !flag {
                    continue;
                }
                let mut grads: Vec<&Gradient> = Vec::new();
                for (validated, _) in sources {
                    for track in validated.tracks() {
                        if track.node.0 as usize == node && track.property == prop {
                            for kf in &track.keyframes {
                                if let AnimValue::Gradient(g) = &kf.value {
                                    grads.push(g);
                                }
                            }
                        }
                    }
                }
                for a in &grads {
                    for b in &grads {
                        if !a.topologically_compatible(b) {
                            return Err(MixError::GradientTopologyMismatch(id));
                        }
                    }
                }
            }
        }
        let mut mix_sources: Vec<MixSource> = Vec::with_capacity(sources.len());
        let mut max_duration = 0.0_f64;
        for (validated, _) in sources {
            max_duration = max_duration.max(validated.duration().0);
            mix_sources.push(MixSource {
                evaluator: Evaluator::new(validated),
                bases: SourceBases::from_scene(validated.scene()),
            });
        }
        let first_evaluator = &mix_sources[0].evaluator;
        Ok(Self {
            mode,
            weights: if mode == MixMode::Blend {
                sources
                    .iter()
                    .map(|(_, w)| (f64::from(*w) / f64::from(max_weight) / total) as f32)
                    .collect()
            } else {
                sources.iter().map(|(_, w)| *w).collect()
            },
            first_validated: sources[0].0.clone(),
            parents: first_evaluator.parents.clone(),
            order: first_evaluator.order.clone(),
            evaluated: EvaluatedScene {
                time: Time::ZERO,
                states: alloc::vec![NodeState::default(); n],
                path_buffer: Vec::new(),
            },
            components: alloc::vec![Transform::default(); n],
            own_opacity: alloc::vec![1.0; n],
            own_visible: alloc::vec![true; n],
            own_blur: alloc::vec![0.0; n],
            flags,
            acc_paths: alloc::vec![Vec::new(); n],
            acc_masks: alloc::vec![Vec::new(); n],
            max_duration,
            sources: mix_sources,
        })
    }

    /// The first source's validated animation -- the base scene to
    /// pass to adapters such as `build_scene` alongside the mixed
    /// evaluated scene.
    pub fn validated(&self) -> &ValidatedAnimation {
        &self.first_validated
    }

    pub fn mode(&self) -> MixMode {
        self.mode
    }

    fn init_overrides_from(&mut self, src_idx: usize) {
        // Split borrow: take the source's sampled data first.
        let flags = self.flags.clone();
        let mut fills = Vec::with_capacity(flags.len());
        let mut scolors = Vec::with_capacity(flags.len());
        let mut swidths = Vec::with_capacity(flags.len());
        let mut clips = Vec::with_capacity(flags.len());
        let mut grads = Vec::with_capacity(flags.len());
        let mut sgrads = Vec::with_capacity(flags.len());
        {
            let src = &self.sources[src_idx];
            for (i, fl) in flags.iter().enumerate() {
                fills.push(fl.fill.then(|| eff_fill(src, i)).flatten());
                scolors.push(fl.stroke_color.then(|| eff_stroke_color(src, i)).flatten());
                swidths.push(fl.stroke_width.then(|| eff_stroke_width(src, i)).flatten());
                clips.push(fl.clip.then(|| eff_clip(src, i)).flatten());
                grads.push(if fl.gradient {
                    src.evaluator.evaluated.states[i]
                        .overrides
                        .fill_gradient
                        .clone()
                } else {
                    None
                });
                sgrads.push(if fl.stroke_gradient {
                    src.evaluator.evaluated.states[i]
                        .overrides
                        .stroke_gradient
                        .clone()
                } else {
                    None
                });
                if fl.path {
                    let cmds = eff_path(src, i);
                    self.acc_paths[i].clear();
                    self.acc_paths[i].extend_from_slice(cmds);
                }
                if fl.mask {
                    let cmds = eff_mask(src, i);
                    self.acc_masks[i].clear();
                    self.acc_masks[i].extend_from_slice(cmds);
                }
            }
        }
        for i in 0..flags.len() {
            let ov = &mut self.evaluated.states[i].overrides;
            ov.fill = fills[i];
            ov.stroke_color = scolors[i];
            ov.stroke_width = swidths[i];
            ov.clip = clips[i];
            ov.fill_gradient = grads[i].clone();
            ov.stroke_gradient = sgrads[i].clone();
        }
    }

    fn finish_paths(&mut self) {
        self.evaluated.path_buffer.clear();
        for i in 0..self.flags.len() {
            if self.flags[i].path {
                let start = self.evaluated.path_buffer.len() as u32;
                self.evaluated
                    .path_buffer
                    .extend_from_slice(&self.acc_paths[i]);
                let len = self.evaluated.path_buffer.len() as u32 - start;
                self.evaluated.states[i].overrides.path = Some(PathBufferRange { start, len });
            }
            if self.flags[i].mask {
                let start = self.evaluated.path_buffer.len() as u32;
                self.evaluated
                    .path_buffer
                    .extend_from_slice(&self.acc_masks[i]);
                let len = self.evaluated.path_buffer.len() as u32 - start;
                self.evaluated.states[i].overrides.mask = Some(PathBufferRange { start, len });
            }
        }
    }

    fn eval_blend(&mut self, time: Time) {
        let mut cumulative = 0.0_f32;
        for si in 0..self.sources.len() {
            let w = self.weights[si];
            let flags = self.flags.clone();
            if si == 0 {
                self.sources[si].evaluator.sample_locals(time);
                self.components
                    .copy_from_slice(&self.sources[si].evaluator.components);
                self.own_opacity
                    .copy_from_slice(&self.sources[si].evaluator.own_opacity);
                // A zero-weight first source must not veto visibility; the
                // first positive-weight source seeds the AND fold below.
                if w > 0.0 {
                    self.own_visible
                        .copy_from_slice(&self.sources[si].evaluator.own_visible);
                } else {
                    self.own_visible.fill(true);
                }
                self.own_blur
                    .copy_from_slice(&self.sources[si].evaluator.own_blur);
                cumulative = w;
                self.init_overrides_from(0);
                let _ = flags;
                continue;
            }
            self.sources[si].evaluator.sample_locals(time);
            cumulative += w;
            let alpha = if cumulative > 0.0 {
                w / cumulative
            } else {
                0.0
            };
            let a64 = f64::from(alpha);
            let src = &self.sources[si];
            for (i, fl) in flags.iter().enumerate() {
                let sc = src.evaluator.components[i];
                let acc = &mut self.components[i];
                acc.position = lerp_vec2(acc.position, sc.position, a64);
                acc.anchor = lerp_vec2(acc.anchor, sc.anchor, a64);
                acc.scale = lerp_vec2(acc.scale, sc.scale, a64);
                acc.rotation = lerp_f32(acc.rotation, sc.rotation, a64);
                acc.skew = lerp_f32(acc.skew, sc.skew, a64);
                acc.skew_axis = lerp_f32(acc.skew_axis, sc.skew_axis, a64);
                self.own_opacity[i] =
                    lerp_f32(self.own_opacity[i], src.evaluator.own_opacity[i], a64);
                self.own_blur[i] =
                    lerp_f32(self.own_blur[i], src.evaluator.own_blur[i], a64).max(0.0);
                if w > 0.0 {
                    self.own_visible[i] = self.own_visible[i] && src.evaluator.own_visible[i];
                }
                if fl.fill {
                    if let (Some(cur), Some(v)) =
                        (self.evaluated.states[i].overrides.fill, eff_fill(src, i))
                    {
                        self.evaluated.states[i].overrides.fill = Some(cur.lerp(v, alpha));
                    }
                }
                if fl.stroke_color {
                    if let (Some(cur), Some(v)) = (
                        self.evaluated.states[i].overrides.stroke_color,
                        eff_stroke_color(src, i),
                    ) {
                        self.evaluated.states[i].overrides.stroke_color = Some(cur.lerp(v, alpha));
                    }
                }
                if fl.stroke_width {
                    if let (Some(cur), Some(v)) = (
                        self.evaluated.states[i].overrides.stroke_width,
                        eff_stroke_width(src, i),
                    ) {
                        self.evaluated.states[i].overrides.stroke_width =
                            Some(lerp_f32(cur, v, a64).max(0.0));
                    }
                }
                if fl.clip {
                    if let (Some(cur), Some(v)) =
                        (self.evaluated.states[i].overrides.clip, eff_clip(src, i))
                    {
                        self.evaluated.states[i].overrides.clip = Some(lerp_rect(cur, v, a64));
                    }
                }
                if fl.gradient {
                    let cur = self.evaluated.states[i].overrides.fill_gradient.clone();
                    let v = src.evaluator.evaluated.states[i]
                        .overrides
                        .fill_gradient
                        .clone();
                    if let (Some(c), Some(n)) = (cur, v) {
                        if let Some(mixed) = c.lerp_f64(&n, a64) {
                            self.evaluated.states[i].overrides.fill_gradient = Some(mixed);
                        }
                    }
                }
                if fl.stroke_gradient {
                    let cur = self.evaluated.states[i].overrides.stroke_gradient.clone();
                    let v = src.evaluator.evaluated.states[i]
                        .overrides
                        .stroke_gradient
                        .clone();
                    if let (Some(c), Some(n)) = (cur, v) {
                        if let Some(mixed) = c.lerp_f64(&n, a64) {
                            self.evaluated.states[i].overrides.stroke_gradient = Some(mixed);
                        }
                    }
                }
                if fl.path {
                    let src_cmds = eff_path(src, i);
                    if src_cmds.len() == self.acc_paths[i].len() {
                        for (acc_cmd, src_cmd) in self.acc_paths[i].iter_mut().zip(src_cmds.iter())
                        {
                            if let Some(m) = acc_cmd.lerp_f64(*src_cmd, a64) {
                                *acc_cmd = m;
                            }
                        }
                    }
                }
                if fl.mask {
                    let src_cmds = eff_mask(src, i);
                    if src_cmds.len() == self.acc_masks[i].len() {
                        for (acc_cmd, src_cmd) in self.acc_masks[i].iter_mut().zip(src_cmds.iter())
                        {
                            if let Some(m) = acc_cmd.lerp_f64(*src_cmd, a64) {
                                *acc_cmd = m;
                            }
                        }
                    }
                }
            }
        }
        for v in &mut self.own_opacity {
            *v = clamp01(*v);
        }
    }

    fn eval_additive(&mut self, time: Time) {
        // Start from the first source's base, then add every
        // source's weighted delta from its own base.
        self.components
            .copy_from_slice(&self.sources[0].evaluator.base_components);
        self.own_opacity
            .copy_from_slice(&self.sources[0].evaluator.base_opacity);
        self.own_visible
            .copy_from_slice(&self.sources[0].evaluator.base_visible);
        self.own_blur
            .copy_from_slice(&self.sources[0].evaluator.base_blur);
        self.sources[0].evaluator.sample_locals(time);
        self.init_overrides_from(0);
        for si in 0..self.sources.len() {
            if si > 0 {
                self.sources[si].evaluator.sample_locals(time);
            }
            let w = f64::from(self.weights[si]);
            let src = &self.sources[si];
            for i in 0..self.flags.len() {
                let base = src.evaluator.base_components[i];
                let local = src.evaluator.components[i];
                let acc = &mut self.components[i];
                acc.position = crate::math::Vec2::new(
                    acc.position.x + ((f64::from(local.position.x - base.position.x)) * w) as f32,
                    acc.position.y + ((f64::from(local.position.y - base.position.y)) * w) as f32,
                );
                acc.anchor = crate::math::Vec2::new(
                    acc.anchor.x + ((f64::from(local.anchor.x - base.anchor.x)) * w) as f32,
                    acc.anchor.y + ((f64::from(local.anchor.y - base.anchor.y)) * w) as f32,
                );
                acc.scale = crate::math::Vec2::new(
                    acc.scale.x + ((f64::from(local.scale.x - base.scale.x)) * w) as f32,
                    acc.scale.y + ((f64::from(local.scale.y - base.scale.y)) * w) as f32,
                );
                acc.rotation += ((f64::from(local.rotation - base.rotation)) * w) as f32;
                acc.skew += ((f64::from(local.skew - base.skew)) * w) as f32;
                acc.skew_axis += ((f64::from(local.skew_axis - base.skew_axis)) * w) as f32;
                self.own_opacity[i] = clamp01(
                    self.own_opacity[i]
                        + ((f64::from(
                            src.evaluator.own_opacity[i] - src.evaluator.base_opacity[i],
                        )) * w) as f32,
                );
                self.own_blur[i] = (self.own_blur[i]
                    + ((f64::from(src.evaluator.own_blur[i] - src.evaluator.base_blur[i])) * w)
                        as f32)
                    .max(0.0);
            }
        }
    }

    /// Sample all sources at `time`, mix their local values, and
    /// compose the world hierarchy. Deterministic for identical
    /// inputs (source order is part of the input: incremental
    /// blending is order-sensitive in floating point).
    pub fn evaluate(&mut self, time: Time) -> &EvaluatedScene {
        self.evaluated.time = Time(sanitize_time(time, self.max_duration));
        for state in &mut self.evaluated.states {
            state.overrides = NodeOverrides::default();
        }
        match self.mode {
            MixMode::Blend => self.eval_blend(time),
            MixMode::Additive => self.eval_additive(time),
        }
        self.finish_paths();
        compose_states(
            &mut self.evaluated.states,
            &self.parents,
            &self.order,
            &self.components,
            &self.own_opacity,
            &self.own_visible,
            &self.own_blur,
        );
        &self.evaluated
    }
}

impl ValidatedAnimation {
    /// Build the (single-owner) evaluator for this animation.
    pub fn evaluator(&self) -> Evaluator {
        Evaluator::new(self)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::animation::{Animation, Property};
    use crate::scene::{NodeKind, Scene, SceneNode};
    use crate::NodeId;
    use alloc::vec;

    fn validated(nodes: Vec<SceneNode>, tracks: Vec<Track>, duration: f64) -> ValidatedAnimation {
        ValidatedAnimation::try_from(Animation {
            duration: Time::from_seconds(duration),
            frame_rate: 30.0,
            scene: Scene { nodes },
            tracks,
        })
        .unwrap()
    }

    #[test]
    fn group_opacity_accumulates_to_children() {
        let mut parent = SceneNode::new(NodeId(0), NodeKind::Group);
        parent.opacity = 0.5;
        let mut child = SceneNode::new(NodeId(1), NodeKind::Group).with_parent(NodeId(0));
        child.opacity = 0.5;
        let grandchild = SceneNode::new(NodeId(2), NodeKind::Group).with_parent(NodeId(1));
        let anim = validated(alloc::vec![parent, child, grandchild], vec![], 1.0);
        let mut evaluator = anim.evaluator();
        let ev = evaluator.evaluate(Time::ZERO);
        assert_eq!(ev.states[0].opacity, 0.5);
        assert_eq!(ev.states[1].opacity, 0.25);
        assert_eq!(ev.states[2].opacity, 0.25);
    }

    #[test]
    fn nan_time_sanitizes_to_zero() {
        let anim = validated(
            alloc::vec![SceneNode::new(NodeId(0), NodeKind::Group)],
            vec![],
            1.0,
        );
        let mut e = anim.evaluator();
        let at_nan = e.evaluate(Time(f64::NAN)).states.clone();
        let at_zero = e.evaluate(Time::ZERO).states.clone();
        assert_eq!(at_nan, at_zero);
    }

    #[test]
    fn evaluation_is_bit_deterministic_regardless_of_history() {
        let track = Track::new(
            NodeId(0),
            Property::Rotation,
            alloc::vec![
                crate::keyframe::Keyframe::new(Time::ZERO, AnimValue::Number(0.0)),
                crate::keyframe::Keyframe::with_interpolation(
                    Time::from_seconds(2.0),
                    AnimValue::Number(3.0),
                    crate::Interpolation::ease_in_out(),
                ),
            ],
        );
        let anim = validated(
            alloc::vec![SceneNode::new(NodeId(0), NodeKind::Group)],
            alloc::vec![track],
            2.0,
        );
        let mut e = anim.evaluator();
        let first = e.evaluate(Time::from_seconds(1.0)).states[0].world;
        let _ = e.evaluate(Time::from_seconds(0.25));
        let _ = e.evaluate(Time::from_seconds(1.75));
        let again = e.evaluate(Time::from_seconds(1.0)).states[0].world;
        assert_eq!(
            first.to_matrix4().map(f32::to_bits),
            again.to_matrix4().map(f32::to_bits)
        );
    }

    fn pos_anim(x0: f32, x1: f32) -> ValidatedAnimation {
        let track = Track::new(
            NodeId(0),
            Property::Position,
            alloc::vec![
                crate::keyframe::Keyframe::new(
                    Time::ZERO,
                    AnimValue::Vec2(crate::math::Vec2::new(x0, 0.0)),
                ),
                crate::keyframe::Keyframe::new(
                    Time::from_seconds(1.0),
                    AnimValue::Vec2(crate::math::Vec2::new(x1, 0.0)),
                ),
            ],
        );
        validated(
            alloc::vec![SceneNode::new(NodeId(0), NodeKind::Group)],
            alloc::vec![track],
            1.0,
        )
    }

    /// Large finite weights must not sum to +inf and zero every weight.
    #[test]
    fn mixer_large_finite_weights_normalize_without_overflow() {
        let a = pos_anim(0.0, 100.0);
        let b = pos_anim(0.0, 200.0);
        let mut mixer = Mixer::new(&[(&a, f32::MAX), (&b, f32::MAX)], MixMode::Blend).unwrap();
        let scene = mixer.evaluate(Time::from_seconds(0.5));
        let tx = scene.states[0].world.tx;
        assert!(tx.is_finite(), "tx poisoned: {tx}");
        assert!((tx - 75.0).abs() < 0.01, "tx={tx}");
        // All-zero weights still rejected.
        assert!(matches!(
            Mixer::new(&[(&a, 0.0), (&b, 0.0)], MixMode::Blend),
            Err(MixError::ZeroTotalWeight)
        ));
    }

    /// A zero-weight first source must not veto visibility of a later
    /// positive-weight source.
    #[test]
    fn mixer_zero_weight_first_source_does_not_veto_visibility() {
        let mut hidden = SceneNode::new(NodeId(0), NodeKind::Group);
        hidden.visible = false;
        let shown = SceneNode::new(NodeId(0), NodeKind::Group);
        let a = validated(alloc::vec![hidden], vec![], 1.0);
        let b = validated(alloc::vec![shown], vec![], 1.0);
        let mut mixer = Mixer::new(&[(&a, 0.0), (&b, 1.0)], MixMode::Blend).unwrap();
        let scene = mixer.evaluate(Time::ZERO);
        assert!(scene.states[0].visible);
        let mut mixer = Mixer::new(&[(&b, 1.0), (&a, 1.0)], MixMode::Blend).unwrap();
        let scene = mixer.evaluate(Time::ZERO);
        assert!(!scene.states[0].visible);
    }

    /// #10: stroke gradient topology mismatches must be rejected just like
    /// fill gradients (different stop counts cannot morph).
    #[test]
    fn mixer_rejects_stroke_gradient_topology_mismatch() {
        let node = SceneNode::new(
            NodeId(0),
            NodeKind::Shape {
                path: crate::value::Path::new(alloc::vec![]),
                fill: None,
                stroke: None,
            },
        );
        let stop = |offset: f32| crate::value::GradientStop {
            offset,
            color: crate::math::Color::rgba(1.0, 0.0, 0.0, 1.0),
        };
        let g = |n: usize| crate::value::Gradient::Linear {
            start: crate::math::Vec2::new(0.0, 0.0),
            end: crate::math::Vec2::new(10.0, 0.0),
            stops: (0..n).map(|i| stop(i as f32 / (n - 1) as f32)).collect(),
        };
        let source = |n: usize| {
            let track = Track::new(
                NodeId(0),
                Property::StrokeGradient,
                alloc::vec![crate::keyframe::Keyframe::new(
                    Time::ZERO,
                    AnimValue::Gradient(g(n)),
                )],
            );
            validated(alloc::vec![node.clone()], alloc::vec![track], 1.0)
        };
        let a = source(2);
        let b = source(3);
        assert!(matches!(
            Mixer::new(&[(&a, 1.0), (&b, 1.0)], MixMode::Blend),
            Err(MixError::GradientTopologyMismatch(NodeId(0)))
        ));
        let c = source(2);
        assert!(Mixer::new(&[(&a, 1.0), (&c, 1.0)], MixMode::Blend).is_ok());
    }

    #[test]
    fn overshoot_opacity_is_clamped_after_sampling() {
        let track = Track::new(
            NodeId(0),
            Property::Opacity,
            alloc::vec![
                crate::keyframe::Keyframe::with_interpolation(
                    Time::ZERO,
                    AnimValue::Number(0.0),
                    crate::Interpolation::CubicBezier {
                        out_x: 0.3,
                        out_y: 1.8,
                        in_x: 0.7,
                        in_y: 1.8,
                    },
                ),
                crate::keyframe::Keyframe::new(Time::from_seconds(1.0), AnimValue::Number(1.0)),
            ],
        );
        let anim = validated(
            alloc::vec![SceneNode::new(NodeId(0), NodeKind::Group)],
            alloc::vec![track],
            1.0,
        );
        let mut e = anim.evaluator();
        let mid = e.evaluate(Time::from_seconds(0.5));
        assert_eq!(mid.states[0].opacity, 1.0);
    }
}
