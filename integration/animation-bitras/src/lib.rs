//! Pure `bitras-animation` -> `bitras-core::scene::Scene` adapter.
//!
//! [`build_scene`] rebuilds a flat core scene from the validated
//! base scene plus evaluated state every frame. It keeps no state:
//! stopping or seeking an animation can never lose base values,
//! because nothing is ever written back into the animation.
//!
//! Transform handling (F-226, eval D-12/D-44): every kind receives
//! the full evaluated world matrix. Shapes/Rects warp through
//! projected geometry; Text/Image/SVG warp through the batcher's
//! PushTransform (rotation, shear and -- on GPU backends --
//! perspective; the software backend approximates perspective
//! with its affine part). Stroke width scales
//! with the node transform (`non_scaling_stroke = false`), so a
//! `StrokeWidth` track composes multiplicatively with `Scale`.
//!
//! Animated GIF/APNG assets referenced by image nodes keep their
//! own wall-clock frame selection inside the iced integration
//! (F-083 there); scene time does not drive them.

use bitras_animation::{
    AssetId, Color as AnimColor, EvaluatedScene, FontRef, NodeKind as AnimKind, NodeOverrides,
    Rect as AnimRect, StrokeStyle, ValidatedAnimation,
};
use bitras_core::color::{
    Color as CoreColor, Gradient as CoreGradient, GradientStop as CoreGradientStop, LinearGradient,
    RadialGradient, SweepGradient,
};
use bitras_core::geometry::{
    DashPattern as CoreDashPattern, Path2D, PathCommand as CorePathCommand, Rect as CoreRect,
};
use bitras_core::resources::handle::{FontDescriptor, ImageHandle};
use bitras_core::scene::{ClipRule, Fill, ImageNode, Node, PathNode, PathStroke, Scene, TextNode};

// F-210 (eval D-45): animation and core now share the leaf
// `bitras-types` Color/Rect, so these conversions are identities
// kept only so call sites read as a bridge.
fn conv_color(c: AnimColor) -> CoreColor {
    c
}

fn conv_rect(r: AnimRect) -> CoreRect {
    r
}

fn conv_gradient(g: &bitras_animation::Gradient) -> CoreGradient {
    use bitras_animation::Gradient as AnimGradient;
    let mut stops: Vec<CoreGradientStop> = g
        .stops()
        .iter()
        .map(|s| CoreGradientStop {
            offset: s.offset,
            color: conv_color(s.color),
        })
        .collect();
    if stops.is_empty() {
        // Validated animations reject empty ramps; keep the bridge total for
        // unvalidated hand-built values (same fallback as before).
        stops.push(CoreGradientStop {
            offset: 0.0,
            color: CoreColor::rgba(0.0, 0.0, 0.0, 1.0),
        });
    }
    match g {
        AnimGradient::Linear { start, end, .. } => CoreGradient::Linear(LinearGradient {
            start: (start.x, start.y),
            end: (end.x, end.y),
            spread: Default::default(),
            interp: Default::default(),
            stops,
            dither: false,
        }),
        AnimGradient::Radial { center, radius, .. } => CoreGradient::Radial(RadialGradient {
            center: (center.x, center.y),
            radius: *radius,
            focal_radius: 0.0,
            focal_center: (center.x, center.y),
            spread: Default::default(),
            interp: Default::default(),
            stops,
            dither: false,
        }),
        AnimGradient::Sweep {
            center,
            start_angle,
            end_angle,
            ..
        } => CoreGradient::Sweep(SweepGradient {
            center: (center.x, center.y),
            start_angle: *start_angle,
            end_angle: *end_angle,
            interp: Default::default(),
            stops,
            dither: false,
        }),
    }
}

/// Affine-map every point of an animation path (Bezier control
/// points included -- exact under affine maps), for baking a world
/// transform into mask geometry (F-234).
fn map_path(
    path: &bitras_animation::Path,
    m: &bitras_animation::Matrix2D,
) -> bitras_animation::Path {
    use bitras_animation::{PathCommand as AC, Point};
    let t = |p: Point| {
        let (x, y) = m.apply(p.x, p.y);
        Point::new(x, y)
    };
    let commands = path
        .commands
        .iter()
        .map(|c| match *c {
            AC::MoveTo(p) => AC::MoveTo(t(p)),
            AC::LineTo(p) => AC::LineTo(t(p)),
            AC::CubicTo {
                control1,
                control2,
                end,
            } => AC::CubicTo {
                control1: t(control1),
                control2: t(control2),
                end: t(end),
            },
            AC::Close => AC::Close,
        })
        .collect();
    bitras_animation::Path::new(commands)
}

fn conv_path_cmds(cmds: &[bitras_animation::PathCommand]) -> Path2D {
    let mut out = Path2D::new();
    for cmd in cmds {
        match *cmd {
            bitras_animation::PathCommand::MoveTo(p) => {
                out.commands.push(CorePathCommand::MoveTo(p.x, p.y));
            }
            bitras_animation::PathCommand::LineTo(p) => {
                out.commands.push(CorePathCommand::LineTo(p.x, p.y));
            }
            bitras_animation::PathCommand::CubicTo {
                control1,
                control2,
                end,
            } => {
                out.commands.push(CorePathCommand::CubicTo(
                    control1.x, control1.y, control2.x, control2.y, end.x, end.y,
                ));
            }
            bitras_animation::PathCommand::Close => {
                out.commands.push(CorePathCommand::Close);
            }
        }
    }
    out
}

fn compose_stroke(base: Option<&StrokeStyle>, overrides: &NodeOverrides) -> Option<PathStroke> {
    if base.is_none()
        && overrides.stroke_color.is_none()
        && overrides.stroke_width.is_none()
        && overrides.stroke_gradient.is_none()
    {
        return None;
    }
    let color = overrides
        .stroke_color
        .or_else(|| base.map(|b| b.color))
        .map(conv_color)
        .unwrap_or_else(|| CoreColor::rgba(0.0, 0.0, 0.0, 1.0));
    let width = overrides
        .stroke_width
        .or_else(|| base.map(|b| b.width))
        .unwrap_or(0.0);
    // A dash the core builder rejects (unreachable for validated
    // input) degrades to a solid stroke rather than dropping it.
    let dash = base
        .and_then(|b| b.dash.as_ref())
        .and_then(|d| CoreDashPattern::new(&d.segments, d.offset));
    // F-232 (eval D-43/D-17): gradient stroke paint (track override
    // wins over the base style), solid color stays the fallback.
    let gradient = overrides
        .stroke_gradient
        .as_ref()
        .or_else(|| base.and_then(|b| b.gradient.as_ref()))
        .map(conv_gradient);
    Some(PathStroke {
        gradient,
        color,
        width,
        cap_start: Default::default(),
        cap_end: Default::default(),
        join: Default::default(),
        miter_limit: bitras_core::scene::DEFAULT_MITER_LIMIT,
        dash,
        non_scaling_stroke: false,
    })
}

/// Build one core scene frame from a validated animation and its
/// evaluated state (both from the same animation; dense node ids
/// make the state lookup total).
///
/// Unresolved assets follow frozen rules: an image whose resolver
/// returns `None` emits no node at all (never a guessed handle);
/// a text node whose font resolver returns `None` falls back to
/// `FontDescriptor::default()` and still draws.
pub fn build_scene(
    validated: &ValidatedAnimation,
    evaluated: &EvaluatedScene,
    resolve_image: impl Fn(&AssetId) -> Option<ImageHandle>,
    resolve_font: impl Fn(&FontRef) -> Option<FontDescriptor>,
) -> Scene {
    let mut scene = Scene::new();
    // F-260 (eval D-43): layer masks attach to the layer root,
    // usually a Group node that emits no core node itself, so the
    // mask was dropped at render time. Resolve each node's
    // effective mask from its nearest ancestor-or-self carrying
    // `mask_path`, baked once by that owner's world matrix.
    let by_id: std::collections::HashMap<u32, _> = validated
        .scene()
        .nodes
        .iter()
        .map(|n| (n.id.0, n))
        .collect();
    let mut children: std::collections::HashMap<u32, Vec<&bitras_animation::SceneNode>> =
        std::collections::HashMap::new();
    for n in &validated.scene().nodes {
        if let Some(parent) = n.parent {
            children.entry(parent.0).or_default().push(n);
        }
    }
    let resolve_image: &dyn Fn(&AssetId) -> Option<ImageHandle> = &resolve_image;
    let resolve_font: &dyn Fn(&FontRef) -> Option<FontDescriptor> = &resolve_font;
    let mut ctx = BuildCtx {
        evaluated,
        by_id,
        children,
        resolve_image,
        resolve_font,
        done: std::collections::HashSet::new(),
    };
    for node in &validated.scene().nodes {
        if ctx.done.contains(&node.id.0) {
            continue;
        }
        if let Some(n) = ctx.build_node(node, false, 1.0) {
            scene.add(n);
        }
    }
    scene
}

/// Emission context for [`build_scene`] (F-266, eval D-43):
/// flat world-space emission by default; subtrees rooted at a
/// blurred (`blur > 0`) group materialize as core `Group` nodes
/// with local child transforms so the batcher wraps them in one
/// isolated (mask-filter) layer.
struct BuildCtx<'a> {
    evaluated: &'a EvaluatedScene,
    by_id: std::collections::HashMap<u32, &'a bitras_animation::SceneNode>,
    children: std::collections::HashMap<u32, Vec<&'a bitras_animation::SceneNode>>,
    resolve_image: &'a dyn Fn(&AssetId) -> Option<ImageHandle>,
    resolve_font: &'a dyn Fn(&FontRef) -> Option<FontDescriptor>,
    done: std::collections::HashSet<u32>,
}

impl BuildCtx<'_> {
    /// F-260/F-262: nearest ancestor-or-self mask (animated track
    /// sampled this frame wins over the static `mask_path`), baked
    /// by the owner's world matrix into a world-space clip path.
    fn effective_clip_paths(
        &self,
        node: &bitras_animation::SceneNode,
    ) -> Vec<bitras_core::scene::ClipPath> {
        let mut cur = Some(node);
        while let Some(n) = cur {
            if let Some(owner_state) = self.evaluated.states.get(n.id.0 as usize) {
                // F-262: an animated mask track sampled this
                // frame wins over the static mask_path.
                if let Some(range) = owner_state.overrides.mask {
                    let start = range.start as usize;
                    let end = start + range.len as usize;
                    if end <= self.evaluated.path_buffer.len() {
                        let anim_path = bitras_animation::Path::new(
                            self.evaluated.path_buffer[start..end].to_vec(),
                        );
                        return vec![bitras_core::scene::ClipPath {
                            path: conv_path_cmds(
                                &map_path(&anim_path, &owner_state.world).commands,
                            ),
                            rule: ClipRule::NonZero,
                        }];
                    }
                }
                // F-275: static base path plus intersect levels,
                // each baked by the owner's world matrix.
                let mut clips = Vec::new();
                if let Some(mp) = &n.mask_path {
                    clips.push(bitras_core::scene::ClipPath {
                        path: conv_path_cmds(&map_path(mp, &owner_state.world).commands),
                        rule: ClipRule::NonZero,
                    });
                }
                for mp in &n.mask_clips {
                    clips.push(bitras_core::scene::ClipPath {
                        path: conv_path_cmds(&map_path(mp, &owner_state.world).commands),
                        rule: ClipRule::NonZero,
                    });
                }
                if !clips.is_empty() {
                    return clips;
                }
            }
            cur = n.parent.and_then(|pid| self.by_id.get(&pid.0).copied());
        }
        Vec::new()
    }

    fn apply_common(
        &self,
        core_node: &mut Node,
        node: &bitras_animation::SceneNode,
        state: &bitras_animation::NodeState,
        local: bool,
        opacity_divisor: f32,
        clips: &[bitras_core::scene::ClipPath],
    ) {
        core_node.transform = Some(if local {
            state.local.to_matrix4()
        } else {
            state.world.to_matrix4()
        });
        core_node.opacity = if opacity_divisor > 0.0 {
            state.opacity / opacity_divisor
        } else {
            0.0
        };
        core_node.clip = state.overrides.clip.or(node.clip).map(conv_rect);
        core_node.clip_path = clips.first().cloned();
    }

    /// F-275: wrap `core_node` in one identity group per extra
    /// intersect clip level (sequential clipping = intersection).
    fn wrap_clips(mut core_node: Node, clips: &[bitras_core::scene::ClipPath]) -> Node {
        for clip in clips.iter().skip(1) {
            let mut wrapper = Node::group(vec![core_node]);
            wrapper.clip_path = Some(clip.clone());
            core_node = wrapper;
        }
        core_node
    }

    fn build_node(
        &mut self,
        node: &bitras_animation::SceneNode,
        local: bool,
        opacity_divisor: f32,
    ) -> Option<Node> {
        if !self.done.insert(node.id.0) {
            return None;
        }
        let state = self.evaluated.states.get(node.id.0 as usize)?;
        // F-259 (eval D-43): visibility accumulates in the evaluator,
        // so an invisible ancestor hides the whole subtree here.
        if !state.visible {
            return None;
        }
        let clips = self.effective_clip_paths(node);
        if let AnimKind::Group = &node.kind {
            // Plain groups pass through flat (children are emitted
            // by the top-level loop in world space); blurred groups
            // (and groups inside a blurred subtree) materialize.
            if !local && state.blur <= 0.0 {
                return None;
            }
            let mut gnode = Node::group(vec![]);
            self.apply_common(&mut gnode, node, state, local, opacity_divisor, &clips);
            if state.blur > 0.0 {
                gnode.mask_filter = Some(bitras_core::scene::MaskFilter {
                    blur_radius: state.blur,
                    style: bitras_core::scene::MaskStyle::Normal,
                });
            }
            let mut children = Vec::new();
            let kids: Vec<&bitras_animation::SceneNode> =
                self.children.get(&node.id.0).cloned().unwrap_or_default();
            for child in kids {
                if let Some(n) = self.build_node(child, true, state.opacity) {
                    children.push(n);
                }
            }
            if let bitras_core::scene::NodeKind::Group(gn) = &mut gnode.kind {
                gn.children = children;
            }
            return Some(Self::wrap_clips(gnode, &clips));
        }
        let mut core_node = match &node.kind {
            AnimKind::Group => unreachable!(),
            AnimKind::Shape { path, fill, stroke } => {
                let fill = match &state.overrides.fill_gradient {
                    Some(g) => Some(Fill::Gradient(conv_gradient(g))),
                    None => overrides_fill(state.overrides.fill, *fill).map(Fill::Color),
                };
                let stroke = compose_stroke(stroke.as_ref(), &state.overrides);
                let cmds: &[bitras_animation::PathCommand] = match state.overrides.path {
                    Some(range) => self
                        .evaluated
                        .path_buffer
                        .get(range.start as usize..(range.start + range.len) as usize)
                        .unwrap_or(&[]),
                    None => &path.commands,
                };
                Node::path(PathNode {
                    path: conv_path_cmds(cmds),
                    fill,
                    stroke,
                    fill_rule: ClipRule::NonZero,
                })
            }
            AnimKind::Image { asset_id, rect } => {
                let handle = (self.resolve_image)(asset_id)?;
                Node::image(ImageNode {
                    rect: conv_rect(*rect),
                    handle,
                    rotation: 0.0,
                    filter: Default::default(),
                    border_radius: [0.0; 4],
                    snap: false,
                    repeat: Default::default(),
                    nine_slice: None,
                })
            }
            AnimKind::Text {
                content,
                rect,
                font,
                font_size,
                color,
            } => {
                let font = font
                    .as_ref()
                    .and_then(self.resolve_font)
                    .unwrap_or_default();
                Node::text(TextNode {
                    rect: conv_rect(*rect),
                    text: content.clone(),
                    font,
                    font_size: *font_size,
                    color: conv_color(*color),
                    ..Default::default()
                })
            }
        };
        self.apply_common(&mut core_node, node, state, local, opacity_divisor, &clips);
        if state.blur > 0.0 {
            core_node.mask_filter = Some(bitras_core::scene::MaskFilter {
                blur_radius: state.blur,
                style: bitras_core::scene::MaskStyle::Normal,
            });
        }
        Some(Self::wrap_clips(core_node, &clips))
    }
}

fn overrides_fill(override_fill: Option<AnimColor>, base: Option<AnimColor>) -> Option<CoreColor> {
    override_fill.or(base).map(conv_color)
}

#[cfg(test)]
mod tests {
    use super::*;
    use bitras_animation::{
        AnimValue, Animation, Keyframe, NodeId, Property, Scene, SceneNode, Time, Track, Vec2,
    };
    use bitras_core::scene::NodeKind as CoreNodeKind;

    fn square_path() -> bitras_animation::Path {
        use bitras_animation::{PathCommand, Point};
        let p = |x: f32, y: f32| Point::new(x, y);
        bitras_animation::Path::new(vec![
            PathCommand::MoveTo(p(0.0, 0.0)),
            PathCommand::LineTo(p(100.0, 0.0)),
            PathCommand::LineTo(p(100.0, 100.0)),
            PathCommand::LineTo(p(0.0, 100.0)),
            PathCommand::Close,
        ])
    }

    fn validated(nodes: Vec<SceneNode>, tracks: Vec<Track>) -> ValidatedAnimation {
        ValidatedAnimation::try_from(Animation {
            duration: Time::from_seconds(2.0),
            frame_rate: 30.0,
            scene: Scene { nodes },
            tracks,
        })
        .unwrap()
    }

    /// F-232 (eval D-43/D-17): a base-style gradient stroke flows
    /// into the core PathStroke gradient (solid stays fallback).
    #[test]
    fn gradient_stroke_flows_to_core_stroke() {
        use bitras_animation::{Gradient as AnimGradient, GradientStop, StrokeStyle, Vec2};
        let style = StrokeStyle {
            color: AnimColor::rgba(1.0, 0.0, 0.0, 1.0),
            width: 3.0,
            dash: None,
            gradient: Some(AnimGradient::Linear {
                start: Vec2::new(0.0, 0.0),
                end: Vec2::new(10.0, 0.0),
                stops: vec![
                    GradientStop {
                        offset: 0.0,
                        color: AnimColor::rgba(1.0, 0.0, 0.0, 1.0),
                    },
                    GradientStop {
                        offset: 1.0,
                        color: AnimColor::rgba(0.0, 0.0, 1.0, 1.0),
                    },
                ],
            }),
        };
        let mut node = SceneNode::new(
            NodeId(0),
            AnimKind::Shape {
                path: square_path(),
                fill: None,
                stroke: Some(style),
            },
        );
        node.transform = bitras_animation::Transform::default();
        let validated = validated(vec![node], Vec::new());
        let mut ev = validated.evaluator();
        let evaluated = ev.evaluate(Time::from_seconds(0.0)).clone();
        let scene = build_scene(&validated, &evaluated, no_image, no_font);
        let stroke = match &scene.nodes[0].kind {
            CoreNodeKind::Path(p) => p.stroke.as_ref().expect("stroke"),
            other => panic!("expected path node, got {other:?}"),
        };
        let g = stroke.gradient.as_ref().expect("core gradient stroke");
        match g {
            bitras_core::color::Gradient::Linear(l) => {
                assert_eq!(l.stops.len(), 2);
                assert_eq!(l.stops[1].color, CoreColor::rgba(0.0, 0.0, 1.0, 1.0));
            }
            other => panic!("expected linear gradient, got {other:?}"),
        }
        assert_eq!(stroke.color, CoreColor::rgba(1.0, 0.0, 0.0, 1.0));
    }

    /// F-234 (eval D-43 subset): a static mask_path bakes into the
    /// core clip_path in world space (translated by node position).
    #[test]
    fn static_mask_bakes_into_core_clip_path() {
        let mut node = SceneNode::new(
            NodeId(0),
            AnimKind::Shape {
                path: square_path(),
                fill: Some(AnimColor::rgba(1.0, 0.0, 0.0, 1.0)),
                stroke: None,
            },
        );
        node.transform.position = Vec2::new(10.0, 20.0);
        node.mask_path = Some(square_path());
        let validated = validated(vec![node], Vec::new());
        let mut ev = validated.evaluator();
        let evaluated = ev.evaluate(Time::from_seconds(0.0)).clone();
        let scene = build_scene(&validated, &evaluated, no_image, no_font);
        let core = &scene.nodes[0];
        let clip = core.clip_path.as_ref().expect("world-space clip path");
        match clip.path.commands.first() {
            Some(bitras_core::geometry::PathCommand::MoveTo(x, y)) => {
                assert!(
                    (*x - 10.0).abs() < 1e-4 && (*y - 20.0).abs() < 1e-4,
                    "mask origin must bake the +10/+20 world translation, got ({x}, {y})"
                );
            }
            other => panic!("expected MoveTo mask start, got {other:?}"),
        }
    }

    /// F-259 (eval D-43): an invisible ancestor hides the whole
    /// subtree in the built core scene.
    #[test]
    fn invisible_ancestor_hides_subtree_in_build_scene() {
        let mut parent = SceneNode::new(
            NodeId(0),
            AnimKind::Shape {
                path: square_path(),
                fill: Some(AnimColor::rgba(1.0, 0.0, 0.0, 1.0)),
                stroke: None,
            },
        );
        parent.visible = false;
        let child = SceneNode::new(
            NodeId(1),
            AnimKind::Shape {
                path: square_path(),
                fill: Some(AnimColor::rgba(0.0, 1.0, 0.0, 1.0)),
                stroke: None,
            },
        )
        .with_parent(NodeId(0));
        let validated = validated(vec![parent, child], Vec::new());
        let mut ev = validated.evaluator();
        let evaluated = ev.evaluate(Time::from_seconds(0.0)).clone();
        let scene = build_scene(&validated, &evaluated, no_image, no_font);
        assert!(scene.nodes.is_empty(), "invisible subtree emits nothing");
    }

    /// F-266 (eval D-43): a blurred group emits a core Group node
    /// with a mask filter; children keep local transforms inside.
    #[test]
    fn blurred_group_emits_core_group_with_local_children() {
        let mut group = SceneNode::new(NodeId(0), AnimKind::Group);
        group.transform.position = Vec2::new(10.0, 20.0);
        group.blur = 6.0;
        let mut child = SceneNode::new(
            NodeId(1),
            AnimKind::Shape {
                path: square_path(),
                fill: Some(AnimColor::rgba(1.0, 0.0, 0.0, 1.0)),
                stroke: None,
            },
        );
        child.transform.position = Vec2::new(5.0, 7.0);
        let child = child.with_parent(NodeId(0));
        let validated = validated(vec![group, child], Vec::new());
        let mut ev = validated.evaluator();
        let evaluated = ev.evaluate(Time::from_seconds(0.0)).clone();
        let scene = build_scene(&validated, &evaluated, no_image, no_font);
        assert_eq!(scene.nodes.len(), 1, "one core group emitted");
        let g = &scene.nodes[0];
        let mf = g.mask_filter.expect("blur mask filter");
        assert_eq!(mf.blur_radius, 6.0);
        let gt = g.transform.expect("group world transform");
        assert!((gt[12] - 10.0).abs() < 1e-4 && (gt[13] - 20.0).abs() < 1e-4);
        let bitras_core::scene::NodeKind::Group(gn) = &g.kind else {
            panic!("expected core Group node")
        };
        assert_eq!(gn.children.len(), 1);
        let ct = gn.children[0].transform.expect("child local transform");
        assert!(
            (ct[12] - 5.0).abs() < 1e-4 && (ct[13] - 7.0).abs() < 1e-4,
            "child keeps local translation, got ({}, {})",
            ct[12],
            ct[13]
        );
    }

    fn no_image(_: &AssetId) -> Option<ImageHandle> {
        None
    }
    fn no_font(_: &FontRef) -> Option<FontDescriptor> {
        None
    }

    #[test]
    fn matrix_layout_applies_points_identically() {
        let mut node = SceneNode::new(
            NodeId(0),
            AnimKind::Shape {
                path: square_path(),
                fill: Some(AnimColor::rgba(1.0, 0.0, 0.0, 1.0)),
                stroke: None,
            },
        );
        node.transform = bitras_animation::Transform {
            position: Vec2::new(10.0, 20.0),
            anchor: Vec2::ZERO,
            scale: Vec2::new(2.0, 1.0),
            rotation: 0.7,
            ..Default::default()
        };
        let anim = validated(vec![node], vec![]);
        let mut ev = anim.evaluator();
        let evaluated = ev.evaluate(Time::ZERO).clone();
        let scene = build_scene(&anim, &evaluated, no_image, no_font);
        let m4 = scene.nodes[0].transform.unwrap();
        let expect = evaluated.states[0].world;
        for (x, y) in [(0.0, 0.0), (3.0, -2.0), (100.0, 100.0)] {
            let (ex, ey) = expect.apply(x, y);
            let gx = m4[0] * x + m4[4] * y + m4[12];
            let gy = m4[1] * x + m4[5] * y + m4[13];
            assert!(
                (gx - ex).abs() < 1e-5 && (gy - ey).abs() < 1e-5,
                "({x},{y}) -> ({gx},{gy}) vs ({ex},{ey})"
            );
        }
    }

    #[test]
    fn overrides_restore_base_values_at_t0() {
        let node = SceneNode::new(
            NodeId(0),
            AnimKind::Shape {
                path: square_path(),
                fill: Some(AnimColor::rgba(1.0, 0.0, 0.0, 1.0)),
                stroke: None,
            },
        );
        let tracks = vec![
            Track::new(
                NodeId(0),
                Property::Position,
                vec![
                    Keyframe::new(Time::ZERO, AnimValue::Vec2(Vec2::new(0.0, 0.0))),
                    Keyframe::new(
                        Time::from_seconds(2.0),
                        AnimValue::Vec2(Vec2::new(100.0, 0.0)),
                    ),
                ],
            ),
            Track::new(
                NodeId(0),
                Property::FillColor,
                vec![
                    Keyframe::new(
                        Time::ZERO,
                        AnimValue::Color(AnimColor::rgba(1.0, 0.0, 0.0, 1.0)),
                    ),
                    Keyframe::new(
                        Time::from_seconds(2.0),
                        AnimValue::Color(AnimColor::rgba(0.0, 0.0, 1.0, 1.0)),
                    ),
                ],
            ),
        ];
        let anim = validated(vec![node], tracks);
        let mut ev = anim.evaluator();
        let describe = |scene: &bitras_core::scene::Scene| {
            let n = &scene.nodes[0];
            let tx = n.transform.unwrap()[12];
            let fill = match &n.kind {
                CoreNodeKind::Path(p) => match &p.fill {
                    Some(Fill::Color(c)) => (c.r, c.g, c.b),
                    _ => (-1.0, -1.0, -1.0),
                },
                _ => (-2.0, -2.0, -2.0),
            };
            (tx, fill)
        };
        let moved = build_scene(
            &anim,
            &ev.evaluate(Time::from_seconds(2.0)).clone(),
            no_image,
            no_font,
        );
        assert_eq!(describe(&moved), (100.0, (0.0, 0.0, 1.0)));
        let back = build_scene(&anim, &ev.evaluate(Time::ZERO).clone(), no_image, no_font);
        assert_eq!(
            describe(&back),
            (0.0, (1.0, 0.0, 0.0)),
            "base values restored at t=0"
        );
    }

    #[test]
    fn unresolved_image_skipped_and_font_falls_back() {
        let image = SceneNode::new(
            NodeId(0),
            AnimKind::Image {
                asset_id: AssetId(3),
                rect: bitras_animation::Rect::new(0.0, 0.0, 10.0, 10.0),
            },
        );
        let text = SceneNode::new(
            NodeId(1),
            AnimKind::Text {
                content: "hi".into(),
                rect: bitras_animation::Rect::new(0.0, 0.0, 50.0, 20.0),
                font: Some(FontRef {
                    family: "serif".into(),
                    weight: 700,
                    style: 0,
                }),
                font_size: 16.0,
                color: AnimColor::rgba(0.0, 0.0, 0.0, 1.0),
            },
        );
        let anim = validated(vec![image, text], vec![]);
        let mut ev = anim.evaluator();
        let evaluated = ev.evaluate(Time::ZERO).clone();

        let skipped = build_scene(&anim, &evaluated, no_image, no_font);
        assert_eq!(skipped.nodes.len(), 1, "only the text node remains");
        match &skipped.nodes[0].kind {
            CoreNodeKind::Text(t) => assert_eq!(t.font, FontDescriptor::default()),
            _ => panic!("expected text node"),
        }

        let resolved = build_scene(
            &anim,
            &evaluated,
            |_| Some(ImageHandle(7)),
            |f| Some(FontDescriptor::new(&f.family, f.weight, f.style)),
        );
        assert_eq!(resolved.nodes.len(), 2);
        match &resolved.nodes[0].kind {
            CoreNodeKind::Image(i) => assert_eq!(i.handle, ImageHandle(7)),
            _ => panic!("expected image node"),
        }
        match &resolved.nodes[1].kind {
            CoreNodeKind::Text(t) => assert_eq!(t.font.family, "serif"),
            _ => panic!("expected text node"),
        }
    }

    #[test]
    fn morph_gradient_and_clip_overrides_reach_core_nodes() {
        use bitras_animation::{Gradient, GradientStop, PathCommand};
        let big = bitras_animation::Path::new(vec![
            PathCommand::MoveTo(bitras_animation::Point::new(0.0, 0.0)),
            PathCommand::LineTo(bitras_animation::Point::new(200.0, 0.0)),
            PathCommand::LineTo(bitras_animation::Point::new(200.0, 200.0)),
            PathCommand::LineTo(bitras_animation::Point::new(0.0, 200.0)),
            PathCommand::Close,
        ]);
        let node = SceneNode::new(
            NodeId(0),
            AnimKind::Shape {
                path: square_path(),
                fill: Some(AnimColor::rgba(1.0, 0.0, 0.0, 1.0)),
                stroke: None,
            },
        );
        let grad = |c: AnimColor| {
            AnimValue::Gradient(Gradient::Linear {
                start: Vec2::ZERO,
                end: Vec2::new(100.0, 0.0),
                stops: vec![
                    GradientStop {
                        offset: 0.0,
                        color: c,
                    },
                    GradientStop {
                        offset: 1.0,
                        color: c,
                    },
                ],
            })
        };
        let tracks = vec![
            Track::new(
                NodeId(0),
                Property::Path,
                vec![
                    Keyframe::new(Time::ZERO, AnimValue::Path(square_path())),
                    Keyframe::new(Time::from_seconds(2.0), AnimValue::Path(big)),
                ],
            ),
            Track::new(
                NodeId(0),
                Property::FillGradient,
                vec![
                    Keyframe::new(Time::ZERO, grad(AnimColor::rgba(1.0, 0.0, 0.0, 1.0))),
                    Keyframe::new(
                        Time::from_seconds(2.0),
                        grad(AnimColor::rgba(0.0, 0.0, 1.0, 1.0)),
                    ),
                ],
            ),
            Track::new(
                NodeId(0),
                Property::ClipRect,
                vec![Keyframe::new(
                    Time::ZERO,
                    AnimValue::Rect(bitras_animation::Rect::new(1.0, 2.0, 30.0, 40.0)),
                )],
            ),
        ];
        let anim = validated(vec![node], tracks);
        let mut ev = anim.evaluator();
        let evaluated = ev.evaluate(Time::from_seconds(1.0)).clone();
        let scene = build_scene(&anim, &evaluated, no_image, no_font);
        let n = &scene.nodes[0];
        assert_eq!(
            n.clip,
            Some(bitras_core::geometry::Rect::new(1.0, 2.0, 30.0, 40.0))
        );
        match &n.kind {
            CoreNodeKind::Path(pn) => {
                // Morph midpoint: corner at 150,150.
                assert!(pn
                    .path
                    .commands
                    .contains(&bitras_core::geometry::PathCommand::LineTo(150.0, 150.0)));
                match &pn.fill {
                    Some(Fill::Gradient(bitras_core::color::Gradient::Linear(g))) => {
                        let s0 = g.stops[0].color;
                        assert_eq!((s0.r, s0.g, s0.b, s0.a), (0.5, 0.0, 0.5, 1.0));
                        assert_eq!(g.stops.len(), 2);
                    }
                    other => panic!("expected gradient fill, got {other:?}"),
                }
            }
            _ => panic!("expected path node"),
        }
    }
}
