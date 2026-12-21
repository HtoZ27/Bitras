use std::collections::HashMap;
use std::future::Future;

use iced_core::image;
use iced_core::renderer;
use iced_core::text::{self as iced_text, Editor, Paragraph as ParagraphTrait};
use iced_core::{Background, Color, Font, Pixels, Point, Rectangle, Size, Transformation};

use iced_graphics::compositor;

use crate::conversions::*;
use crate::editor::BitrasEditor;
use crate::paragraph::BitrasParagraph;
use bitras_core::geometry::Rect as BitrasRect;
use bitras_core::scene::{
    Fill, Material, Node, NodeKind, RectNode, Scene, Shadow as BitrasShadow, TextAlign,
    TextDirection, TextNode, VerticalAlign,
};

/// Intersect the layer clip with iced's per-draw clip bounds. A degenerate
/// intersection stays a zero-area rect (never `None`), so the batcher culls
/// the node instead of treating it as unclipped.
pub(crate) fn clip_with_bounds(layer: Option<BitrasRect>, bounds: Rectangle) -> Option<BitrasRect> {
    let b = BitrasRect::new(
        bounds.x,
        bounds.y,
        bounds.width.max(0.0),
        bounds.height.max(0.0),
    );
    Some(match layer {
        Some(l) => {
            let x = l.x.max(b.x);
            let y = l.y.max(b.y);
            let right = l.right().min(b.right());
            let bottom = l.bottom().min(b.bottom());
            BitrasRect::new(x, y, (right - x).max(0.0), (bottom - y).max(0.0))
        }
        None => b,
    })
}

/// Same as [`clip_with_bounds`], but maps iced's per-draw clip bounds
/// through the active transformation first (reference: iced_tiny_skia
/// `layer.rs` -- `clip_bounds * transformation`). The layer clip is already
/// in screen space (`start_layer` transforms it), so the per-draw bounds
/// must be transformed too; otherwise clips leak inside
/// `start_transformation` (residual D4/D6).
pub(crate) fn clip_with_bounds_transformed(
    layer: Option<BitrasRect>,
    bounds: Rectangle,
    transform: Option<[f32; 16]>,
) -> Option<BitrasRect> {
    let b = transformed_bounds(bounds, transform);
    clip_with_bounds(
        layer,
        Rectangle {
            x: b.x,
            y: b.y,
            width: b.width,
            height: b.height,
        },
    )
}

/// D20: keep a per-handle mapping only while the image is still being
/// drawn. Iced's `image::Id` carries no weak reference we could observe, so
/// a frame-generation GC is the available signal: a hidden/removed image
/// stops refreshing its clock and is unregistered after this many frames.
pub(crate) const IMAGE_ID_TTL_FRAMES: u64 = 300;

/// Hard ceiling on tracked handles between TTL sweeps.
const IMAGE_ID_CAP: usize = 512;

pub struct BitrasRenderer {
    pub(crate) scene: Scene,
    default_font: Font,
    default_size: Pixels,
    pub(crate) image_ids: HashMap<image::Id, u64>,
    /// B-013: lifetime owner for every store entry this renderer registers.
    /// Dropping the renderer clears them immediately instead of leaving them
    /// for global LRU eviction.
    pub(crate) image_scope: bitras_core::image_store::ImageScope,
    /// F-082 (#54): in-flight background decodes keyed by handle id.
    /// A draw whose decode is pending uses a 1x1 transparent
    /// placeholder store id (in `image_ids`) until
    /// `poll_pending_image_decodes` swaps in the real pixels.
    pub(crate) pending_image_decodes: crate::image_render::PendingDecodes,
    /// F-083: animated GIF frame sets by handle id (frame clocks
    /// start when their decode lands).
    pub(crate) animated_images: HashMap<image::Id, crate::image_render::AnimatedImage>,
    /// D20: last frame in which each handle was drawn (same keys as
    /// `image_ids`).
    pub(crate) image_last_used: HashMap<image::Id, u64>,
    image_frame: u64,
    /// D22: viewport recorded by `reset`. `fill_paragraph` uses it to tell an
    /// unclipped full-surface draw from a clipped one without guessing from
    /// the clip's size.
    pub(crate) surface_bounds: Option<Rectangle>,
    pub(crate) transform: Option<[f32; 16]>,
    pub(crate) clip: Option<BitrasRect>,
    /// D4: `start_layer`/`end_layer` are nested in real widget trees
    /// (`container` inside `scrollable`), so the previous clip must be
    /// restored, not dropped.
    clip_stack: Vec<Option<BitrasRect>>,
    /// D4: same for nested `start_transformation` calls; matrices compose
    /// parent x child exactly like iced's layer stack.
    transform_stack: Vec<Option<[f32; 16]>>,
    /// iced 0.15 renderer hint (`Renderer::hint`). Stored for introspection;
    /// the Bitras text stack does not do metrics hinting (`hint_factor` is
    /// always `None`), so this only needs to survive the roundtrip.
    scale: Option<renderer::Scale>,
}

/// Column-major 4x4 multiply: `a * b` (parent then child).
pub(crate) fn compose_transform(parent: Option<[f32; 16]>, child: [f32; 16]) -> [f32; 16] {
    let Some(a) = parent else {
        return child;
    };
    let mut out = [0.0f32; 16];
    for col in 0..4 {
        for row in 0..4 {
            let mut sum = 0.0;
            for k in 0..4 {
                sum += a[k * 4 + row] * child[col * 4 + k];
            }
            out[col * 4 + row] = sum;
        }
    }
    out
}

/// AABB of a rectangle after an affine/perspective matrix (z = 0 plane).
pub(crate) fn transformed_bounds(bounds: Rectangle, transform: Option<[f32; 16]>) -> BitrasRect {
    let Some(m) = transform else {
        return BitrasRect::new(bounds.x, bounds.y, bounds.width, bounds.height);
    };
    let corners = [
        (bounds.x, bounds.y),
        (bounds.x + bounds.width, bounds.y),
        (bounds.x, bounds.y + bounds.height),
        (bounds.x + bounds.width, bounds.y + bounds.height),
    ];
    let mut min_x = f32::MAX;
    let mut min_y = f32::MAX;
    let mut max_x = f32::MIN;
    let mut max_y = f32::MIN;
    for (x, y) in corners {
        let w = m[3] * x + m[7] * y + m[15];
        if !w.is_finite() || w.abs() <= 1e-6 {
            // Degenerate: fall back to the untransformed bounds rather than
            // hiding a whole layer behind a singular matrix.
            return BitrasRect::new(bounds.x, bounds.y, bounds.width, bounds.height);
        }
        let tx = (m[0] * x + m[4] * y + m[12]) / w;
        let ty = (m[1] * x + m[5] * y + m[13]) / w;
        min_x = min_x.min(tx);
        min_y = min_y.min(ty);
        max_x = max_x.max(tx);
        max_y = max_y.max(ty);
    }
    BitrasRect::new(min_x, min_y, max_x - min_x, max_y - min_y)
}

pub(crate) fn intersect_clip(a: Option<BitrasRect>, b: BitrasRect) -> Option<BitrasRect> {
    Some(match a {
        Some(l) => {
            let x = l.x.max(b.x);
            let y = l.y.max(b.y);
            let right = l.right().min(b.right());
            let bottom = l.bottom().min(b.bottom());
            BitrasRect::new(x, y, (right - x).max(0.0), (bottom - y).max(0.0))
        }
        None => b,
    })
}

impl Default for BitrasRenderer {
    fn default() -> Self {
        Self::new()
    }
}

impl iced_core::Renderer for BitrasRenderer {
    fn hint(&mut self, scale: renderer::Scale) {
        self.scale = Some(scale);
    }

    fn scale(&self) -> Option<renderer::Scale> {
        self.scale
    }

    fn settings(&self) -> renderer::Settings {
        renderer::Settings {
            font: self.default_font,
            text_size: self.default_size,
            // The Bitras text stack renders in logical units; metrics
            // hinting is not performed, so keep it off (this makes the
            // default `hint_factor` return `None`).
            metrics_hinting: false,
            ..renderer::Settings::default()
        }
    }

    fn start_layer(&mut self, bounds: Rectangle) {
        // D4: layer bounds are recorded in screen space (iced pushes them
        // through the current transformation), and nested layers intersect
        // rather than replace the parent clip.
        self.clip_stack.push(self.clip);
        let bounds = transformed_bounds(bounds, self.transform);
        self.clip = intersect_clip(self.clip, bounds);
    }

    fn end_layer(&mut self) {
        self.clip = self.clip_stack.pop().flatten();
    }

    fn start_transformation(&mut self, transformation: Transformation) {
        // D4: iced semantics -- `current * new`, restored on pop.
        self.transform_stack.push(self.transform);
        self.transform = Some(compose_transform(self.transform, transformation.into()));
    }

    fn end_transformation(&mut self) {
        self.transform = self.transform_stack.pop().flatten();
    }

    fn fill_quad(&mut self, quad: iced_core::renderer::Quad, background: impl Into<Background>) {
        let background = background.into();
        let bounds = quad.bounds;
        let rect = BitrasRect::new(bounds.x, bounds.y, bounds.width, bounds.height);

        let fill = match background {
            Background::Color(c) => Fill::Color(to_bitras_color(c)),
            Background::Gradient(grad) => to_bitras_gradient(&grad, rect),
        };

        let shadow_opacity = if quad.shadow.color.a > 0.0 {
            Some(BitrasShadow {
                color: to_bitras_color(quad.shadow.color),
                offset: (quad.shadow.offset.x, quad.shadow.offset.y),
                blur_radius: quad.shadow.blur_radius,
                style: bitras_core::scene::MaskStyle::Normal,
            })
        } else {
            None
        };

        // Glass trigger: a translucent panel (0 < alpha < 1) with either a
        // border or a shadow becomes a backdrop-blur Material::Glass. Plain
        // translucent fills (no border/shadow) stay Solid so subtle accent
        // tints don't turn every surface into a blur region.
        let material = match &background {
            Background::Color(c)
                if c.a > 0.0
                    && c.a < 1.0
                    && (quad.border.width > 0.0 || quad.shadow.color.a > 0.0) =>
            {
                Material::Glass {
                    blur_radius: 12.0,
                    tint: to_bitras_color(*c),
                }
            }
            _ => Material::Solid,
        };

        self.scene.add(Node {
            transform: self.transform,
            opacity: 1.0,
            clip: self.clip,
            clip_path: None,
            mask_filter: None,
            kind: NodeKind::Rect(RectNode {
                rect,
                border_radius: to_border_radius(quad.border.radius),
                border_width: quad.border.width,
                border_color: to_bitras_color(quad.border.color),
                material,
                fill,
                shadow: shadow_opacity,
            }),
        });
    }

    fn reset(&mut self, new_bounds: Rectangle) {
        self.scene.clear();
        // D22: remember the viewport; iced passes it as `clip_bounds` for
        // text that no layer clips.
        self.surface_bounds = Some(new_bounds);
        // An unbalanced widget tree must not leak clip/transform state into
        // the next frame.
        self.clip = None;
        self.transform = None;
        self.clip_stack.clear();
        self.transform_stack.clear();
        // D20: production per-frame clock for the image-handle GC.
        self.advance_image_frame();
    }

    fn allocate_image(
        &self,
        handle: &image::Handle,
        callback: impl FnOnce(Result<image::Allocation, image::Error>) + Send + 'static,
    ) {
        // The pipeline is decode-on-draw, so allocation only has to validate
        // the handle and report its dimensions. Reuse `load_image` so the
        // allocation path accepts exactly the handles the draw path accepts
        // (and fails with the same error for unsupported input).
        callback(<Self as image::Renderer>::load_image(self, handle));
    }
}

impl iced_text::Renderer for BitrasRenderer {
    type Paragraph = BitrasParagraph;
    type Editor = BitrasEditor;

    const ICON_FONT: Font = Font::new("icons");
    const CHECKMARK_ICON: char = '\u{f00c}';
    const ARROW_DOWN_ICON: char = '\u{e800}';
    const SCROLL_UP_ICON: char = '\u{e801}';
    const SCROLL_DOWN_ICON: char = '\u{e802}';
    const SCROLL_LEFT_ICON: char = '\u{e803}';
    const SCROLL_RIGHT_ICON: char = '\u{e804}';
    const ICED_LOGO: char = '\u{e900}';

    fn fill_paragraph(
        &mut self,
        text: &Self::Paragraph,
        position: Point,
        color: Color,
        clip_bounds: Rectangle,
    ) {
        let bounds = text.bounds();
        let font_size = text.size().0;
        let txt = text.text();
        let (h_align, direction) = to_text_params(text.align_x(), txt);

        // iced 0.14 places a Center-aligned paragraph box lower than the
        // widget's true content box by half the excess span (measured +25px
        // for an 18x74 key label). Its `clip_bounds` is the true content box,
        // so re-anchor the text rect onto it; unclipped text (title bar,
        // full-surface clip) keeps the position iced computed.
        //
        // D22: "full surface" is an identity check against the viewport from
        // `reset`, not a ">=200x200 at (0,0)" guess. The old heuristic
        // misclassified a small window as clipped (shifting its centered
        // text) and a large child region as the whole surface (leaving it
        // 25px low).
        let vertical_align = to_vertical_align(text.align_y());
        let full_surface = self.clip_is_full_surface(clip_bounds);
        let (rect_x, rect_y, rect_w, rect_h) =
            if vertical_align == VerticalAlign::Center && !full_surface {
                (
                    clip_bounds.x,
                    clip_bounds.y,
                    clip_bounds.width.max(0.0),
                    clip_bounds.height.max(0.0),
                )
            } else {
                (position.x, position.y, bounds.width, bounds.height)
            };

        self.scene.add(Node {
            transform: self.transform,
            opacity: 1.0,
            clip: clip_with_bounds_transformed(self.clip, clip_bounds, self.transform),
            clip_path: None,
            mask_filter: None,
            kind: NodeKind::Text(TextNode {
                rect: BitrasRect::new(rect_x, rect_y, rect_w, rect_h),
                text: txt.to_string(),
                font: to_font_descriptor(text.font()),
                font_size,
                color: to_bitras_color(color),
                horizontal_align: h_align,
                vertical_align: to_vertical_align(text.align_y()),
                direction,
                line_height: to_line_height(text.line_height(), font_size),
                wrapping: to_text_wrap(text.wrapping()),
                letter_spacing: 0.0,
                ellipsize: to_ellipsize_mode(text.ellipsis()),
                embolden: false,
                sdf: false,
                hinting: Default::default(),
                pattern_fill: Default::default(),
                gradient_fill: None,
                shadow: None,
                outline: None,
                spans: to_text_spans(text.spans(), font_size),
            }),
        });
    }

    fn fill_editor(
        &mut self,
        editor: &Self::Editor,
        position: Point,
        color: Color,
        clip_bounds: Rectangle,
    ) {
        let bounds = editor.bounds();
        let clip = clip_with_bounds_transformed(self.clip, clip_bounds, self.transform);

        // Draw selection highlight if there's a selection. The editor's own
        // line/grapheme model is used directly: iced 0.15's `Position.index`
        // is a byte offset, while `line_visual_x` takes grapheme columns.
        if let Some(selection_line) = editor.select_line {
            let selection_col = editor.select_col.unwrap_or(0);
            let line_h = editor.size().0 * 1.2;

            let (start_line, start_col, end_line, end_col) =
                if (selection_line, selection_col) <= (editor.cursor_line, editor.cursor_col) {
                    (
                        selection_line,
                        selection_col,
                        editor.cursor_line,
                        editor.cursor_col,
                    )
                } else {
                    (
                        editor.cursor_line,
                        editor.cursor_col,
                        selection_line,
                        selection_col,
                    )
                };

            // Selection rects from shaped geometry (G2): per-line widths and
            // per-column boundaries replace the `size * 0.6` estimate, so the
            // highlight hugs the actual glyphs (RTL incl. the mirroring).
            for line_idx in start_line..=end_line {
                let max_col = editor.line_grapheme_count(line_idx);
                let start = if line_idx == start_line { start_col } else { 0 }.min(max_col);
                let end = if line_idx == end_line {
                    end_col
                } else {
                    max_col
                };
                let x0 = editor.line_visual_x(line_idx, start);
                let x1 = editor.line_visual_x(line_idx, end);
                let x = position.x + x0.min(x1);
                let w = (x1 - x0).abs().max(1.0);
                let y = position.y + line_idx as f32 * line_h;
                let h = line_h;

                // Selection highlight (semi-transparent blue)
                self.scene.add(Node {
                    transform: self.transform,
                    opacity: 0.3,
                    clip,
                    clip_path: None,
                    mask_filter: None,
                    kind: NodeKind::Rect(RectNode {
                        rect: BitrasRect::new(x, y, w, h),
                        border_radius: [0.0; 4],
                        border_width: 0.0,
                        border_color: to_bitras_color(Color::TRANSPARENT),
                        material: Material::Solid,
                        fill: Fill::Color(to_bitras_color(Color {
                            r: 0.0,
                            g: 0.5,
                            b: 1.0,
                            a: 1.0,
                        })),
                        shadow: None,
                    }),
                });
            }
        }

        self.scene.add(Node {
            transform: self.transform,
            opacity: 1.0,
            clip,
            clip_path: None,
            mask_filter: None,
            kind: NodeKind::Text(TextNode {
                rect: BitrasRect::new(position.x, position.y, bounds.width, bounds.height),
                text: editor.text().to_string(),
                font: to_font_descriptor(editor.font()),
                font_size: editor.size().0,
                color: to_bitras_color(color),
                horizontal_align: TextAlign::Left,
                vertical_align: VerticalAlign::Top,
                direction: TextDirection::Auto,
                ..TextNode::default()
            }),
        });

        let cursor_pos = editor.selection();
        if let Some(iced_core::text::editor::Selection::Caret(caret_point)) = cursor_pos {
            let cursor_x = position.x + caret_point.x;
            let cursor_y = position.y + caret_point.y;
            let cursor_h = editor.size().0 * 1.2; // line height

            self.scene.add(Node {
                transform: self.transform,
                opacity: 1.0,
                clip,
                clip_path: None,
                mask_filter: None,
                kind: NodeKind::Rect(RectNode {
                    rect: BitrasRect::new(cursor_x, cursor_y, 2.0, cursor_h),
                    border_radius: [0.0; 4],
                    border_width: 0.0,
                    border_color: to_bitras_color(Color::TRANSPARENT),
                    material: Material::Solid,
                    fill: Fill::Color(to_bitras_color(color)),
                    shadow: None,
                }),
            });
        }
    }

    fn fill_text(
        &mut self,
        text: iced_text::Text<String>,
        position: Point,
        color: Color,
        clip_bounds: Rectangle,
    ) {
        let (h_align, direction) = to_text_params(text.align_x, &text.content);
        let v_align = to_vertical_align(text.align_y);
        let clip = clip_with_bounds_transformed(self.clip, clip_bounds, self.transform);
        // iced `position` is an *anchor*, not the rect origin (reference:
        // iced_tiny_skia/src/text.rs:128-140). The backends align *inside*
        // `rect`, so shifting the rect by the anchor fraction lands the
        // aligned text exactly on `position` (e.g. checkbox/scrollable
        // icons passed `bounds.center()` and were offset by half a rect).
        let anchor_x = match h_align {
            TextAlign::Center => 0.5,
            TextAlign::Right => 1.0,
            _ => 0.0,
        };
        let anchor_y = match v_align {
            VerticalAlign::Center => 0.5,
            VerticalAlign::Bottom => 1.0,
            VerticalAlign::Top | VerticalAlign::Baseline => 0.0,
        };
        self.scene.add(Node {
            transform: self.transform,
            opacity: 1.0,
            clip,
            clip_path: None,
            mask_filter: None,
            kind: NodeKind::Text(TextNode {
                rect: BitrasRect::new(
                    position.x - text.bounds.width * anchor_x,
                    position.y - text.bounds.height * anchor_y,
                    text.bounds.width,
                    text.bounds.height,
                ),
                text: text.content,
                font: to_font_descriptor(text.font),
                font_size: text.size.0,
                color: to_bitras_color(color),
                horizontal_align: h_align,
                vertical_align: v_align,
                direction,
                line_height: to_line_height(text.line_height, text.size.0),
                wrapping: to_text_wrap(text.wrapping),
                letter_spacing: 0.0,
                ellipsize: to_ellipsize_mode(text.ellipsis),
                embolden: false,
                sdf: false,
                hinting: Default::default(),
                pattern_fill: Default::default(),
                gradient_fill: None,
                shadow: None,
                outline: None,
                spans: Vec::new(),
            }),
        });
    }
}

impl iced_graphics::text::Renderer for BitrasRenderer {
    fn fill_raw(&mut self, raw: iced_graphics::text::Raw) {
        let text = match raw.buffer.upgrade() {
            Some(buffer) => buffer
                .lines
                .iter()
                .map(|line| line.text())
                .collect::<Vec<&str>>()
                .join("\n"),
            None => return,
        };
        self.scene.add(Node {
            transform: self.transform,
            opacity: 1.0,
            clip: self.clip,
            clip_path: None,
            mask_filter: None,
            kind: NodeKind::Text(TextNode {
                rect: BitrasRect::new(
                    raw.position.x,
                    raw.position.y,
                    raw.clip_bounds.width.max(0.0),
                    raw.clip_bounds.height.max(0.0),
                ),
                text,
                font: to_font_descriptor(self.default_font),
                font_size: self.default_size.0,
                color: to_bitras_color(raw.color),
                horizontal_align: TextAlign::Left,
                vertical_align: VerticalAlign::Top,
                direction: TextDirection::Auto,
                ..TextNode::default()
            }),
        });
    }
}

/// Why an offscreen screenshot could not be produced.
///
/// iced's [`renderer::Headless::screenshot`] and
/// [`compositor::Renderer::screenshot`] must return `Vec<u8>`, so a
/// failure there is logged and yields an empty vector. Consumers that
/// need to distinguish "empty image" from "render failed" call
/// [`BitrasRenderer::try_screenshot`] or
/// [`BitrasCompositor::try_screenshot`](crate::BitrasCompositor::try_screenshot)
/// instead.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ScreenshotError {
    /// The renderer screenshot path needs the `software` feature for PNG
    /// encoding; GPU-only builds have no CPU encoder here.
    SoftwareFeatureRequired,
    /// The requested size could not be allocated as an offscreen surface.
    BackendUnavailable { width: u32, height: u32 },
    /// The backend could not read the rendered surface back to CPU memory.
    ReadbackFailed { width: u32, height: u32 },
    /// Rendered pixels could not be encoded as PNG.
    EncodeFailed { width: u32, height: u32 },
}

impl std::fmt::Display for ScreenshotError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::SoftwareFeatureRequired => write!(
                f,
                "renderer screenshot requires the `software` feature \
                 (or use the compositor screenshot path)"
            ),
            Self::BackendUnavailable { width, height } => {
                write!(f, "screenshot backend unavailable ({width}x{height})")
            }
            Self::ReadbackFailed { width, height } => {
                write!(f, "screenshot readback failed ({width}x{height})")
            }
            Self::EncodeFailed { width, height } => {
                write!(f, "screenshot PNG encode failed ({width}x{height})")
            }
        }
    }
}

impl std::error::Error for ScreenshotError {}

impl renderer::Headless for BitrasRenderer {
    fn new(
        settings: renderer::Settings,
        _backend: Option<&str>,
    ) -> impl Future<Output = Option<Self>> {
        std::future::ready(Some(Self {
            scene: Scene::new(),
            default_font: settings.font,
            default_size: settings.text_size,
            image_ids: HashMap::new(),
            image_scope: bitras_core::image_store::ImageScope::new(),
            pending_image_decodes: HashMap::new(),
            animated_images: HashMap::new(),
            image_last_used: HashMap::new(),
            image_frame: 0,
            surface_bounds: None,
            transform: None,
            clip: None,
            clip_stack: Vec::new(),
            transform_stack: Vec::new(),
            scale: None,
        }))
    }

    fn name(&self) -> String {
        "BITRAS Render".into()
    }

    fn screenshot(
        &mut self,
        size: Size<u32>,
        scale_factor: f32,
        background_color: Color,
    ) -> Vec<u8> {
        match self.try_screenshot(size, scale_factor, background_color) {
            Ok(png) => png,
            Err(error) => {
                bitras_core::bitras_error!("[bitras] screenshot failed: {error}");
                Vec::new()
            }
        }
    }
}

impl compositor::Default for BitrasRenderer {
    type Compositor = crate::BitrasCompositor;
}

mod create;
mod screenshot;

#[cfg(test)]
mod tests {
    use super::*;
    use iced_core::Renderer as _;

    #[cfg(feature = "software")]
    use bitras_core::backend::RenderBackend;
    #[cfg(feature = "software")]
    use bitras_software::SoftwareBackend;

    #[cfg(feature = "software")]
    fn render_to_pixels(r: &BitrasRenderer, w: u32, h: u32) -> (u32, u32, Vec<u8>) {
        let cmds = bitras_core::render_graph::build(r.scene());
        let mut backend = SoftwareBackend::new(w, h).expect("backend");
        backend.begin_frame();
        backend.execute(&cmds);
        let (bw, bh, px) = backend.pixels();
        (bw, bh, px.to_vec())
    }

    /// D4: nested layers restore the parent clip instead of clearing it.
    #[test]
    fn test_nested_layers_restore_parent_clip() {
        let mut r = BitrasRenderer::new();
        r.start_layer(Rectangle {
            x: 0.0,
            y: 0.0,
            width: 100.0,
            height: 100.0,
        });
        r.start_layer(Rectangle {
            x: 20.0,
            y: 20.0,
            width: 40.0,
            height: 40.0,
        });
        assert_eq!(r.clip, Some(BitrasRect::new(20.0, 20.0, 40.0, 40.0)));
        r.end_layer();
        assert_eq!(r.clip, Some(BitrasRect::new(0.0, 0.0, 100.0, 100.0)));
        r.end_layer();
        assert_eq!(r.clip, None);
    }

    /// D4: a layer pushed under a transformation is recorded in screen space.
    #[test]
    fn test_layer_bounds_follow_active_transform() {
        let mut r = BitrasRenderer::new();
        r.start_transformation(Transformation::translate(10.0, 5.0));
        r.start_layer(Rectangle {
            x: 0.0,
            y: 0.0,
            width: 50.0,
            height: 20.0,
        });
        assert_eq!(r.clip, Some(BitrasRect::new(10.0, 5.0, 50.0, 20.0)));
        r.end_layer();
        r.end_transformation();
        assert_eq!(r.clip, None);
        assert_eq!(r.transform, None);
    }

    /// D4: nested transformations compose parent x child and restore.
    #[test]
    fn test_nested_transformations_compose_and_restore() {
        let mut r = BitrasRenderer::new();
        r.start_transformation(Transformation::translate(10.0, 10.0));
        let parent = r.transform.expect("parent transform");
        r.start_transformation(Transformation::translate(5.0, 5.0));
        let child = r.transform.expect("child transform");
        assert!((child[12] - 15.0).abs() < 1e-4, "x translation composes");
        assert!((child[13] - 15.0).abs() < 1e-4, "y translation composes");
        r.end_transformation();
        assert_eq!(r.transform, Some(parent));
        r.end_transformation();
        assert_eq!(r.transform, None);
    }

    /// R-004: rounded-rect fill must cut the corners.
    #[test]
    #[cfg(feature = "software")]
    fn test_r004_rounded_fill_cuts_corners() {
        let mut r = BitrasRenderer::new();
        let quad = iced_core::renderer::Quad {
            bounds: Rectangle {
                x: 8.0,
                y: 8.0,
                width: 48.0,
                height: 48.0,
            },
            border: iced_core::Border {
                color: Color::TRANSPARENT,
                width: 0.0,
                radius: 16.0.into(),
            },
            shadow: iced_core::Shadow {
                color: Color::TRANSPARENT,
                offset: iced_core::Vector::new(0.0, 0.0),
                blur_radius: 0.0,
            },
            snap: false,
        };
        r.fill_quad(quad, Color::from_rgb(1.0, 0.0, 0.0));

        let (w, h, px) = render_to_pixels(&r, 64, 64);
        let at = |x: u32, y: u32| -> [u8; 4] {
            let i = ((y * w + x) * 4) as usize;
            [px[i], px[i + 1], px[i + 2], px[i + 3]]
        };
        assert_eq!((w, h), (64, 64));
        // Center of the quad is solid red.
        assert_eq!(at(32, 32), [255, 0, 0, 255]);
        // Corner outside the 16px radius arc stays transparent.
        assert_eq!(at(8, 8), [0, 0, 0, 0]);
        // Top edge midpoint is inside the fill.
        assert_eq!(at(32, 10), [255, 0, 0, 255]);
    }

    /// C8: rounded-rect stroke must follow the corner arcs.
    #[test]
    #[cfg(feature = "software")]
    fn test_c8_rounded_stroke_follows_corners() {
        let mut r = BitrasRenderer::new();
        let quad = iced_core::renderer::Quad {
            bounds: Rectangle {
                x: 8.0,
                y: 8.0,
                width: 48.0,
                height: 48.0,
            },
            border: iced_core::Border {
                color: Color::from_rgb(1.0, 0.0, 0.0),
                width: 6.0,
                radius: 12.0.into(),
            },
            shadow: iced_core::Shadow {
                color: Color::TRANSPARENT,
                offset: iced_core::Vector::new(0.0, 0.0),
                blur_radius: 0.0,
            },
            snap: false,
        };
        r.fill_quad(quad, Color::TRANSPARENT);

        let (w, _, px) = render_to_pixels(&r, 64, 64);
        let at = |x: u32, y: u32| -> [u8; 4] {
            let i = ((y * w + x) * 4) as usize;
            [px[i], px[i + 1], px[i + 2], px[i + 3]]
        };
        // Corner outside the 12px arc stays (near-)transparent -- AA bleed
        // from the arc may leave a faint trace, far below solid coverage.
        let corner = at(8, 8);
        assert!(
            corner[3] < 64,
            "corner should be near-transparent, got {corner:?}"
        );
        // ...while the top edge midpoint carries the 6px red stroke.
        let [rr, gg, bb, aa] = at(32, 8);
        assert!(
            rr > 200 && aa > 200,
            "edge pixel should be red, got [{rr},{gg},{bb},{aa}]"
        );
        assert!(gg < 60 && bb < 60, "no green/blue bleed");
    }

    // ---- Glass trigger tests ------------------------------------------------

    fn last_rect_material(r: &BitrasRenderer) -> Material {
        let node = r
            .scene
            .nodes
            .iter()
            .rev()
            .find(|n| matches!(n.kind, NodeKind::Rect(_)))
            .expect("no RectNode in scene");
        match &node.kind {
            NodeKind::Rect(n) => n.material.clone(),
            _ => unreachable!(),
        }
    }

    /// Translucent fill + border -> Glass (backdrop blur trigger).
    #[test]
    fn test_glass_translucent_with_border() {
        let mut r = BitrasRenderer::new();
        let quad = iced_core::renderer::Quad {
            bounds: Rectangle {
                x: 0.0,
                y: 0.0,
                width: 200.0,
                height: 100.0,
            },
            border: iced_core::Border {
                color: Color::from_rgb(1.0, 1.0, 1.0),
                width: 1.0,
                radius: 8.0.into(),
            },
            shadow: iced_core::Shadow::default(),
            snap: false,
        };
        r.fill_quad(quad, Color::from_rgba(0.5, 0.6, 0.7, 0.85));
        match last_rect_material(&r) {
            Material::Glass { blur_radius, tint } => {
                assert_eq!(blur_radius, 12.0);
                assert!((tint.a - 0.85).abs() < 1e-6);
            }
            other => panic!("expected Glass, got {other:?}"),
        }
    }

    /// Translucent fill + shadow -> Glass (backdrop blur trigger).
    #[test]
    fn test_glass_translucent_with_shadow() {
        let mut r = BitrasRenderer::new();
        let quad = iced_core::renderer::Quad {
            bounds: Rectangle {
                x: 0.0,
                y: 0.0,
                width: 200.0,
                height: 100.0,
            },
            border: iced_core::Border::default(),
            shadow: iced_core::Shadow {
                color: Color::from_rgba(0.0, 0.0, 0.0, 0.3),
                offset: iced_core::Vector::new(0.0, 4.0),
                blur_radius: 8.0,
            },
            snap: false,
        };
        r.fill_quad(quad, Color::from_rgba(1.0, 0.5, 0.0, 0.5));
        assert!(matches!(last_rect_material(&r), Material::Glass { .. }));
    }

    /// Fully opaque fill (alpha == 1.0) + border -> Solid (NOT glass).
    #[test]
    fn test_glass_opaque_stays_solid() {
        let mut r = BitrasRenderer::new();
        let quad = iced_core::renderer::Quad {
            bounds: Rectangle {
                x: 0.0,
                y: 0.0,
                width: 200.0,
                height: 100.0,
            },
            border: iced_core::Border {
                color: Color::BLACK,
                width: 1.0,
                radius: 0.0.into(),
            },
            shadow: iced_core::Shadow::default(),
            snap: false,
        };
        r.fill_quad(quad, Color::from_rgb(1.0, 0.0, 0.0));
        assert_eq!(last_rect_material(&r), Material::Solid);
    }

    /// Transparent fill (alpha == 0.0) + border -> Solid (NOT glass).
    #[test]
    fn test_glass_zero_alpha_stays_solid() {
        let mut r = BitrasRenderer::new();
        let quad = iced_core::renderer::Quad {
            bounds: Rectangle {
                x: 0.0,
                y: 0.0,
                width: 200.0,
                height: 100.0,
            },
            border: iced_core::Border {
                color: Color::WHITE,
                width: 2.0,
                radius: 4.0.into(),
            },
            shadow: iced_core::Shadow::default(),
            snap: false,
        };
        r.fill_quad(quad, Color::TRANSPARENT);
        assert_eq!(last_rect_material(&r), Material::Solid);
    }

    /// Translucent fill alone (no border, no shadow) -> Solid (NOT glass).
    #[test]
    fn test_glass_plain_translucent_stays_solid() {
        let mut r = BitrasRenderer::new();
        let quad = iced_core::renderer::Quad {
            bounds: Rectangle {
                x: 0.0,
                y: 0.0,
                width: 200.0,
                height: 100.0,
            },
            border: iced_core::Border::default(),
            shadow: iced_core::Shadow::default(),
            snap: false,
        };
        r.fill_quad(quad, Color::from_rgba(1.0, 1.0, 1.0, 0.4));
        assert_eq!(last_rect_material(&r), Material::Solid);
    }

    // ---- D22: surface identity for paragraph anchoring ---------------------

    /// A Center-aligned 18x74 box, the geometry from the original +25px bug
    /// report (a key label).
    fn centered_key_paragraph() -> BitrasParagraph {
        use iced_core::text::{
            Alignment as TextAlignment, LineHeight, Paragraph as _, Shaping, Text, Wrapping,
        };
        BitrasParagraph::with_text(Text {
            content: "Key",
            font: Font::DEFAULT,
            size: Pixels(16.0),
            bounds: Size::new(18.0, 74.0),
            align_x: TextAlignment::Center,
            align_y: iced_core::alignment::Vertical::Center,
            line_height: LineHeight::default(),
            wrapping: Wrapping::Word,
            shaping: Shaping::Advanced,
            ellipsis: iced_core::text::Ellipsis::None,
            hint_factor: None,
        })
    }

    fn last_text_rect(r: &BitrasRenderer) -> BitrasRect {
        let node = r.scene.nodes.last().expect("text node");
        match &node.kind {
            NodeKind::Text(t) => t.rect,
            _ => panic!("expected text node"),
        }
    }

    fn fill_text_at(
        r: &mut BitrasRenderer,
        align_x: iced_core::text::Alignment,
        align_y: iced_core::alignment::Vertical,
        position: Point,
    ) {
        use iced_core::text::{LineHeight, Renderer as _, Shaping, Text, Wrapping};
        r.fill_text(
            Text {
                content: "abc".to_string(),
                font: Font::DEFAULT,
                size: Pixels(16.0),
                bounds: Size::new(40.0, 20.0),
                align_x,
                align_y,
                line_height: LineHeight::default(),
                wrapping: Wrapping::None,
                shaping: Shaping::Advanced,
                ellipsis: iced_core::text::Ellipsis::None,
                hint_factor: None,
            },
            position,
            Color::BLACK,
            Rectangle {
                x: 0.0,
                y: 0.0,
                width: 300.0,
                height: 300.0,
            },
        );
    }

    /// iced `position` is an anchor: Center/Center means the *text center*
    /// sits at `position`, so the rect origin shifts by half its size.
    #[test]
    fn test_fill_text_center_anchor_shifts_rect() {
        let mut r = BitrasRenderer::new();
        fill_text_at(
            &mut r,
            iced_core::text::Alignment::Center,
            iced_core::alignment::Vertical::Center,
            Point::new(100.0, 50.0),
        );
        let rect = last_text_rect(&r);
        assert_eq!(rect.x, 80.0); // 100 - 40/2
        assert_eq!(rect.y, 40.0); // 50 - 20/2
    }

    #[test]
    fn test_fill_text_right_bottom_anchor_shifts_rect() {
        let mut r = BitrasRenderer::new();
        fill_text_at(
            &mut r,
            iced_core::text::Alignment::Right,
            iced_core::alignment::Vertical::Bottom,
            Point::new(100.0, 50.0),
        );
        let rect = last_text_rect(&r);
        assert_eq!(rect.x, 60.0); // 100 - 40
        assert_eq!(rect.y, 30.0); // 50 - 20
    }

    #[test]
    fn test_fill_text_left_top_anchor_keeps_position() {
        let mut r = BitrasRenderer::new();
        fill_text_at(
            &mut r,
            iced_core::text::Alignment::Left,
            iced_core::alignment::Vertical::Top,
            Point::new(100.0, 50.0),
        );
        let rect = last_text_rect(&r);
        assert_eq!(rect.x, 100.0);
        assert_eq!(rect.y, 50.0);
    }

    /// Residual D4/D6: per-draw clip bounds follow the active
    /// transformation instead of leaking in untransformed space.
    #[test]
    fn test_per_draw_clip_follows_active_transform() {
        let mut r = BitrasRenderer::new();
        r.start_transformation(Transformation::translate(10.0, 5.0));
        fill_text_at(
            &mut r,
            iced_core::text::Alignment::Left,
            iced_core::alignment::Vertical::Top,
            Point::new(0.0, 0.0),
        );
        let node = r.scene.nodes.last().expect("text node");
        assert_eq!(node.clip, Some(BitrasRect::new(10.0, 5.0, 300.0, 300.0)));
        r.end_transformation();
    }

    /// D22: a 180x120 window is the whole surface even though it is below
    /// the old 200x200 threshold, so centered text keeps iced's position.
    #[test]
    fn test_d22_small_window_clip_is_full_surface() {
        use iced_core::text::Renderer as _;
        let mut r = BitrasRenderer::new();
        let surface = Rectangle {
            x: 0.0,
            y: 0.0,
            width: 180.0,
            height: 120.0,
        };
        r.reset(surface);
        let para = centered_key_paragraph();
        r.fill_paragraph(&para, Point::new(10.0, 40.0), Color::BLACK, surface);
        let rect = last_text_rect(&r);
        assert_eq!(
            (rect.x, rect.y, rect.width, rect.height),
            (10.0, 40.0, 18.0, 74.0),
            "full-surface text must not be re-anchored in a small window"
        );
    }

    /// D22: a 400x400 clip at the origin inside a larger window is a child
    /// region, not the surface; centered text re-anchors to it (the old
    /// heuristic left it at iced's too-low position).
    #[test]
    fn test_d22_large_child_clip_is_not_full_surface() {
        use iced_core::text::Renderer as _;
        let mut r = BitrasRenderer::new();
        r.reset(Rectangle {
            x: 0.0,
            y: 0.0,
            width: 1200.0,
            height: 800.0,
        });
        let para = centered_key_paragraph();
        let clip = Rectangle {
            x: 0.0,
            y: 0.0,
            width: 400.0,
            height: 400.0,
        };
        r.fill_paragraph(&para, Point::new(10.0, 40.0), Color::BLACK, clip);
        let rect = last_text_rect(&r);
        assert_eq!(
            (rect.x, rect.y, rect.width, rect.height),
            (0.0, 0.0, 400.0, 400.0),
            "a large child clip must still re-anchor centered text"
        );
    }

    /// D22: an offset full-size clip still matches the surface within iced's
    /// sub-pixel tolerance (0.25px here).
    #[test]
    fn test_d22_full_surface_matches_with_subpixel_offset() {
        use iced_core::text::Renderer as _;
        let mut r = BitrasRenderer::new();
        r.reset(Rectangle {
            x: 0.0,
            y: 0.0,
            width: 640.0,
            height: 480.0,
        });
        let para = centered_key_paragraph();
        let clip = Rectangle {
            x: 0.25,
            y: 0.0,
            width: 640.0,
            height: 480.0,
        };
        r.fill_paragraph(&para, Point::new(10.0, 40.0), Color::BLACK, clip);
        let rect = last_text_rect(&r);
        assert_eq!(
            (rect.x, rect.y),
            (10.0, 40.0),
            "sub-pixel clip jitter must not flip surface detection"
        );
    }

    #[cfg(feature = "software")]
    #[test]
    fn screenshot_renders_scene_to_png() {
        // F-150 audit: screenshot() always returned an empty Vec.
        use iced_core::renderer::Headless as _;
        let mut r = BitrasRenderer::new();
        let red = bitras_core::color::Color::rgba(1.0, 0.0, 0.0, 1.0);
        r.scene.add(Node::rect(RectNode {
            rect: BitrasRect::new(10.0, 10.0, 50.0, 50.0),
            border_radius: [0.0; 4],
            border_width: 0.0,
            border_color: red,
            material: Material::Solid,
            fill: Fill::Color(red),
            shadow: None,
        }));
        let png = r.screenshot(Size::new(100, 80), 1.0, Color::WHITE);
        assert_eq!(&png[0..8], b"\x89PNG\r\n\x1a\n", "PNG magic");
        let w = u32::from_be_bytes(png[16..20].try_into().unwrap());
        let h = u32::from_be_bytes(png[20..24].try_into().unwrap());
        assert_eq!((w, h), (100, 80));
        assert!(
            png.len() > 100,
            "non-trivial PNG payload: {} bytes",
            png.len()
        );
    }

    #[cfg(feature = "software")]
    #[test]
    fn try_screenshot_reports_success_explicitly() {
        let mut r = BitrasRenderer::new();
        let png = r
            .try_screenshot(Size::new(32, 24), 1.0, Color::WHITE)
            .expect("software screenshot");
        assert_eq!(&png[0..8], b"\x89PNG\r\n\x1a\n", "PNG magic");
    }

    #[test]
    fn screenshot_error_messages_name_the_failure() {
        let unavailable = ScreenshotError::BackendUnavailable {
            width: 10,
            height: 20,
        };
        assert!(unavailable.to_string().contains("10x20"));
        assert!(unavailable.to_string().contains("unavailable"));
        let readback = ScreenshotError::ReadbackFailed {
            width: 640,
            height: 480,
        };
        assert!(readback.to_string().contains("readback failed"));
        assert!(ScreenshotError::SoftwareFeatureRequired
            .to_string()
            .contains("software"));
    }

    #[cfg(feature = "software")]
    #[test]
    fn screenshot_scales_to_physical_pixels() {
        // D-4: the retained scene is logical; a 2x screenshot must scale it
        // into the full physical image instead of drawing it in the
        // top-left quadrant.
        use iced_core::renderer::Headless as _;
        let mut r = BitrasRenderer::new();
        let red = bitras_core::color::Color::rgba(1.0, 0.0, 0.0, 1.0);
        r.scene.add(Node::rect(RectNode {
            rect: BitrasRect::new(10.0, 10.0, 50.0, 50.0),
            border_radius: [0.0; 4],
            border_width: 0.0,
            border_color: red,
            material: Material::Solid,
            fill: Fill::Color(red),
            shadow: None,
        }));
        let png = r.screenshot(Size::new(100, 80), 2.0, Color::WHITE);
        let (w, h, rgba) = bitras_software::decode_png(&png).expect("decode screenshot");
        assert_eq!((w, h), (200, 160));
        let at = |x: usize, y: usize| {
            let i = (y * 200 + x) * 4;
            (rgba[i], rgba[i + 1], rgba[i + 2])
        };
        // Logical (10,10,50,50) at 2x becomes physical (20,20,100,100).
        let (r_, g_, _) = at(60, 60);
        assert!(
            r_ > 200 && g_ < 80,
            "scaled red inside the physical rect: ({r_},{g_})"
        );
        let (r_, g_, _) = at(10, 10);
        assert!(
            g_ > 200 && r_ > 200,
            "logical origin stays white: ({r_},{g_})"
        );
        let (r_, g_, _) = at(150, 130);
        assert!(
            g_ > 200 && r_ > 200,
            "far corner stays white (content not quadranted): ({r_},{g_})"
        );
    }
}
