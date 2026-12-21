//! Painting a widget tree through a small host trait.
//!
//! The tree never knows whether the host is the software rasterizer, a GPU
//! backend, an iced surface or a test recorder. [`ScenePainter`] is the engine
//! adapter: it appends ordinary [`Scene`] nodes so widgets run through the same
//! optimizer/batcher/backends as every other engine primitive.

use crate::color::{Color, Gradient};
use crate::geometry::Rect;
use crate::scene::{
    Fill, Material, Node, NodeKind, RectNode, Scene, TextAlign as SceneTextAlign, TextDirection,
    TextNode, VerticalAlign,
};

use super::{
    Glass, Glow, LabelAlign, Look, TextSpec, WidgetId, WidgetKind, WidgetState, WidgetTree,
};

/// A rectangle request, already resolved from a part's looks.
#[derive(Debug, Clone, PartialEq)]
pub struct PaintRect {
    pub rect: Rect,
    pub radius: [f32; 4],
    pub fill: Option<Color>,
    /// Gradient painted instead of `fill`; glass keeps `fill` as its tint.
    pub gradient: Option<Gradient>,
    pub border_width: f32,
    pub border_color: Color,
    pub shadow: Option<crate::scene::Shadow>,
    pub glass: Option<Glass>,
    pub glow: Option<Glow>,
}

impl PaintRect {
    /// A plain filled shape with no material or halo.
    pub fn solid(rect: Rect, radius: [f32; 4], fill: Color) -> Self {
        Self {
            rect,
            radius,
            fill: Some(fill),
            gradient: None,
            border_width: 0.0,
            border_color: Color::rgba(0.0, 0.0, 0.0, 0.0),
            shadow: None,
            glass: None,
            glow: None,
        }
    }
}

/// A host painter. Clips and opacity are inherited values supplied by the tree.
pub trait Painter {
    fn rect(&mut self, shape: PaintRect, clip: Option<Rect>, opacity: f32);

    #[allow(clippy::too_many_arguments)]
    fn text(
        &mut self,
        rect: Rect,
        spec: &TextSpec,
        color: Color,
        align: LabelAlign,
        rtl: bool,
        clip: Option<Rect>,
        opacity: f32,
    );
}

/// Engine adapter: widget primitives become scene nodes.
pub struct ScenePainter<'a> {
    scene: &'a mut Scene,
    origin_x: f32,
    origin_y: f32,
}

impl<'a> ScenePainter<'a> {
    pub fn new(scene: &'a mut Scene) -> Self {
        Self {
            scene,
            origin_x: 0.0,
            origin_y: 0.0,
        }
    }

    /// Offset every emitted node, for embedding the tree at a window/iced
    /// layout position without re-laying it out.
    pub fn with_origin(mut self, x: f32, y: f32) -> Self {
        self.origin_x = x;
        self.origin_y = y;
        self
    }

    fn rect_at(&self, rect: Rect) -> Rect {
        Rect::new(
            rect.x + self.origin_x,
            rect.y + self.origin_y,
            rect.width,
            rect.height,
        )
    }

    fn clip_at(&self, clip: Option<Rect>) -> Option<Rect> {
        clip.map(|rect| self.rect_at(rect))
    }
}

impl Painter for ScenePainter<'_> {
    fn rect(&mut self, shape: PaintRect, clip: Option<Rect>, opacity: f32) {
        let transparent = Color::rgba(0.0, 0.0, 0.0, 0.0);
        let has_surface = shape.fill.is_some()
            || shape.gradient.is_some()
            || shape.border_width > 0.0
            || shape.shadow.is_some()
            || shape.glass.is_some();
        if !has_surface && shape.glow.is_none() {
            return;
        }
        let opacity = opacity.clamp(0.0, 1.0);

        // Neon halo: a zero-offset colored shadow with a fully transparent
        // fill draws only the blurred rim, in front of nothing.
        if let Some(glow) = &shape.glow {
            if glow.color.a > 0.0 && glow.radius > 0.0 {
                self.scene.add(Node {
                    transform: None,
                    opacity,
                    clip: self.clip_at(clip),
                    clip_path: None,
                    mask_filter: None,
                    kind: NodeKind::Rect(RectNode {
                        rect: self.rect_at(shape.rect),
                        border_radius: shape.radius,
                        border_width: 0.0,
                        border_color: transparent,
                        material: Material::Solid,
                        fill: Fill::Color(transparent),
                        shadow: Some(crate::scene::Shadow {
                            color: glow.color,
                            offset: (0.0, 0.0),
                            blur_radius: glow.radius,
                            style: crate::scene::MaskStyle::Normal,
                        }),
                    }),
                });
            }
        }
        if !has_surface {
            return;
        }
        let material = match &shape.glass {
            Some(glass) => Material::Glass {
                blur_radius: glass.blur_radius.max(0.0),
                tint: glass
                    .tint
                    .or(shape.fill)
                    .or_else(|| {
                        shape
                            .gradient
                            .as_ref()
                            .and_then(|g| g.stops().first().map(|s| s.color))
                    })
                    .unwrap_or(transparent),
            },
            None => Material::Solid,
        };
        // A glass material owns the surface; the gradient would be dropped by
        // the batcher (`DrawGlass` carries only the tint), so use the solid
        // fallback color there. Solid surfaces paint the gradient directly.
        let fill = match (&shape.glass, &shape.gradient) {
            (None, Some(gradient)) => Fill::Gradient(gradient.clone()),
            _ => Fill::Color(shape.fill.unwrap_or(transparent)),
        };
        self.scene.add(Node {
            transform: None,
            opacity,
            clip: self.clip_at(clip),
            clip_path: None,
            mask_filter: None,
            kind: NodeKind::Rect(RectNode {
                rect: self.rect_at(shape.rect),
                border_radius: shape.radius,
                border_width: shape.border_width.max(0.0),
                border_color: shape.border_color,
                material,
                fill,
                shadow: shape.shadow,
            }),
        });
    }

    fn text(
        &mut self,
        rect: Rect,
        spec: &TextSpec,
        color: Color,
        align: LabelAlign,
        rtl: bool,
        clip: Option<Rect>,
        opacity: f32,
    ) {
        if spec.text.is_empty() {
            return;
        }
        let horizontal_align = match (align, rtl) {
            (LabelAlign::Start, false) | (LabelAlign::End, true) => SceneTextAlign::Left,
            (LabelAlign::End, false) | (LabelAlign::Start, true) => SceneTextAlign::Right,
            (LabelAlign::Center, _) => SceneTextAlign::Center,
        };
        self.scene.add(Node {
            transform: None,
            opacity: opacity.clamp(0.0, 1.0),
            clip: self.clip_at(clip),
            clip_path: None,
            mask_filter: None,
            kind: NodeKind::Text(TextNode {
                rect: self.rect_at(rect),
                text: spec.text.clone(),
                font: spec.font.clone(),
                font_size: spec.size,
                color,
                horizontal_align,
                vertical_align: VerticalAlign::Center,
                // B8#3: wrapped labels paint wrapped (measured and
                // arranged multi-line, but previously drawn single-line).
                wrapping: if spec.wrap {
                    crate::scene::TextWrap::Word
                } else {
                    crate::scene::TextWrap::None
                },
                direction: if rtl {
                    TextDirection::Rtl
                } else {
                    TextDirection::Ltr
                },
                ..TextNode::default()
            }),
        });
    }
}

impl WidgetTree {
    /// Paint the whole tree. `viewport` is used only for culling.
    pub fn paint(&self, painter: &mut dyn Painter, viewport: Rect) {
        self.paint_node(self.root, painter, None, 1.0, viewport);
    }

    fn paint_node(
        &self,
        id: WidgetId,
        painter: &mut dyn Painter,
        clip: Option<Rect>,
        opacity: f32,
        viewport: Rect,
    ) {
        let Some(node) = self.get(id) else { return };
        if node.visibility != super::Visibility::Visible {
            return;
        }
        if node.rect.intersect(viewport).is_none() {
            return;
        }
        let opacity = (opacity * node.opacity).clamp(0.0, 1.0);
        if opacity <= 0.001 {
            return;
        }

        let hover_t = node.hover_t;
        let press_t = node.press_t;
        let surface = node.style.surface.resolve(node.state, hover_t, press_t);
        let accent = node.style.accent.resolve(node.state, hover_t, press_t);
        let text = node.style.text.resolve(node.state, hover_t, press_t);
        let rtl = self.is_rtl(id);

        if surface.is_visible() {
            painter.rect(paint_rect(node.rect, &surface), clip, opacity);
        }

        let content = node.padding.inset(node.rect);
        match &node.kind {
            WidgetKind::Label(spec) => {
                let color = text.fill.unwrap_or(spec.color);
                painter.text(content, spec, color, spec.align, rtl, clip, opacity);
            }
            WidgetKind::Button(spec) => {
                let color = text.fill.unwrap_or(spec.color);
                painter.text(content, spec, color, LabelAlign::Center, rtl, clip, opacity);
            }
            WidgetKind::Bar(spec) => {
                let track_color = spec
                    .track
                    .or(surface.fill)
                    .unwrap_or(Color::rgba(1.0, 1.0, 1.0, 0.12));
                let fill_color = spec
                    .fill
                    .or(accent.fill)
                    .unwrap_or(Color::rgba(1.0, 1.0, 1.0, 0.8));
                let track_rect = Rect::new(
                    content.x,
                    content.y + (content.height - spec.height).max(0.0) * 0.5,
                    content.width,
                    spec.height.min(content.height),
                );
                if track_rect.width > 0.0 && track_rect.height > 0.0 {
                    painter.rect(
                        PaintRect::solid(track_rect, [spec.radius; 4], track_color),
                        clip,
                        opacity,
                    );
                    let value = spec.value.clamp(0.0, 1.0);
                    let fill_width = track_rect.width * value;
                    if fill_width > 0.0 {
                        let fill_rect = Rect::new(
                            if rtl {
                                track_rect.right() - fill_width
                            } else {
                                track_rect.x
                            },
                            track_rect.y,
                            fill_width,
                            track_rect.height,
                        );
                        // The fill inherits the accent part's neon halo, so a
                        // glowing bar is just `accent: Look::neon(...)`.
                        painter.rect(
                            PaintRect {
                                rect: fill_rect,
                                radius: [spec.radius; 4],
                                fill: Some(fill_color),
                                gradient: accent.gradient,
                                border_width: 0.0,
                                border_color: Color::rgba(0.0, 0.0, 0.0, 0.0),
                                shadow: None,
                                glass: None,
                                glow: accent.glow.clone(),
                            },
                            clip,
                            opacity,
                        );
                    }
                }
            }
            WidgetKind::Dot(spec) => {
                let diameter = spec.diameter.min(content.width).min(content.height);
                if diameter > 0.0 {
                    let color = spec
                        .color
                        .or(accent.fill)
                        .unwrap_or(Color::rgba(1.0, 1.0, 1.0, 1.0));
                    let rect = Rect::new(
                        content.x + (content.width - diameter) * 0.5,
                        content.y + (content.height - diameter) * 0.5,
                        diameter,
                        diameter,
                    );
                    painter.rect(
                        PaintRect {
                            rect,
                            radius: [diameter * 0.5; 4],
                            fill: Some(color),
                            gradient: accent.gradient,
                            border_width: 0.0,
                            border_color: Color::rgba(0.0, 0.0, 0.0, 0.0),
                            shadow: None,
                            glass: None,
                            glow: accent.glow.clone(),
                        },
                        clip,
                        opacity,
                    );
                }
            }
            WidgetKind::Separator(spec) => {
                // Keep 1px minimum only when there is at least 1px of
                // content to draw in; a sub-pixel content box yields a
                // sub-pixel (or skipped) separator instead of overflowing.
                let thickness = if content.height >= 1.0 {
                    spec.thickness.min(content.height).max(1.0)
                } else {
                    spec.thickness.max(0.0).min(content.height)
                };
                if thickness <= 0.0 {
                    return;
                }
                let color = spec
                    .color
                    .or(accent.fill)
                    .or(surface.fill)
                    .unwrap_or(Color::rgba(1.0, 1.0, 1.0, 0.2));
                painter.rect(
                    PaintRect {
                        rect: Rect::new(
                            content.x,
                            content.y + (content.height - thickness) * 0.5,
                            content.width,
                            thickness,
                        ),
                        radius: [0.0; 4],
                        fill: Some(color),
                        gradient: accent.gradient,
                        border_width: 0.0,
                        border_color: Color::rgba(0.0, 0.0, 0.0, 0.0),
                        shadow: None,
                        glass: None,
                        glow: accent.glow.clone(),
                    },
                    clip,
                    opacity,
                );
            }
            WidgetKind::Container
            | WidgetKind::Row
            | WidgetKind::Column
            | WidgetKind::Stack
            | WidgetKind::Spacer => {}
        }

        // B8#2: an empty clip intersection culls the whole subtree
        // instead of painting children unclipped.
        let child_clip = if node.state.contains(WidgetState::CLIP) {
            match clip {
                Some(parent) => match parent.intersect(node.rect) {
                    Some(rect) => Some(rect),
                    None => return,
                },
                None => Some(node.rect),
            }
        } else {
            clip
        };
        for child in &node.children {
            self.paint_node(*child, painter, child_clip, opacity, viewport);
        }
    }
}

fn paint_rect(rect: Rect, look: &Look) -> PaintRect {
    PaintRect {
        rect,
        radius: look.radius,
        fill: look.fill,
        gradient: look.gradient.clone(),
        border_width: look.border_width,
        border_color: look.border_color,
        shadow: look.shadow.clone(),
        glass: look.glass.clone(),
        glow: look.glow.clone(),
    }
}
