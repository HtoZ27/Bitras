use crate::command::RenderCommand;

/// Final encoder pass -- validates, culls, and prepares command list for the backend.
///
/// This is the last culling pass before commands reach the backend. The [`Optimizer`]
/// performs scene-level culling earlier (before batching), but some checks are repeated
/// here at the command level to catch cases introduced during batching.
///
/// Optimizations:
/// - Removes zero-area fill commands (a zero-width/height
///   `StrokeRect` still paints a line and is kept -- B9#11)
/// - Removes fully transparent fills (alpha = 0, no border)
///
/// [`Optimizer`]: crate::render_graph::Optimizer
pub struct CommandEncoder;

impl CommandEncoder {
    /// Encode (cull + prepare) a list of render commands.
    pub fn encode(&self, commands: Vec<RenderCommand>) -> Vec<RenderCommand> {
        let mut out = Vec::with_capacity(commands.len());
        for mut cmd in commands {
            if let RenderCommand::PushLayer {
                convolve,
                turbulence,
                displacement,
                rect,
                ..
            } = &mut cmd
            {
                if let Some(c) = convolve.take() {
                    *convolve = Some(c.sanitized());
                }
                if let Some(t) = turbulence.take() {
                    *turbulence = Some(t.sanitized());
                }
                if let Some(d) = displacement.take() {
                    *displacement = Some(d.sanitized());
                }
                // C-2: a sized layer rect reaches backend scratch/TargetBuild
                // allocation code as integer extents; non-finite, non-positive
                // or absurd extents must fall back to the enclosing surface
                // instead of saturating into a giant allocation. (Backends
                // additionally clamp to their device dimension limit.)
                if let Some(r) = rect.as_ref() {
                    const MAX_SIZED_LAYER_EXTENT: f32 = u16::MAX as f32;
                    let valid = r.x.is_finite()
                        && r.y.is_finite()
                        && r.width.is_finite()
                        && r.height.is_finite()
                        && r.width > 0.0
                        && r.height > 0.0
                        && r.width.ceil() <= MAX_SIZED_LAYER_EXTENT
                        && r.height.ceil() <= MAX_SIZED_LAYER_EXTENT;
                    if !valid {
                        *rect = None;
                    }
                }
            }
            if Self::is_visible(&cmd) {
                out.push(cmd);
            }
        }
        out
    }

    /// Returns true if the command would produce visible output.
    fn is_visible(cmd: &RenderCommand) -> bool {
        match cmd {
            RenderCommand::FillRect { rect, color, .. } => {
                rect.width > 0.0 && rect.height > 0.0 && color.a > 0.0
            }
            RenderCommand::FillGradient { rect, gradient, .. }
            | RenderCommand::FillGradientTransformed { rect, gradient, .. } => {
                if rect.width <= 0.0 || rect.height <= 0.0 {
                    return false;
                }
                gradient.is_visible()
            }
            RenderCommand::StrokeRect {
                rect, color, width, ..
            } => {
                // B9#11: a degenerate (zero-width/height) rect still
                // paints its stroke line; only a fully empty rect
                // with no stroke extent is culled.
                (rect.width != 0.0 || rect.height != 0.0)
                    && rect.width.is_finite()
                    && rect.height.is_finite()
                    && color.a > 0.0
                    && *width > 0.0
            }
            // Anchored canvas text carries a zero-area rect by design and
            // still paints ink around the anchor, so rect size alone never
            // proves invisibility. The only safe cull is bounded width-0
            // text (a collapsed widget with nothing to lay out).
            RenderCommand::DrawTextRunOnPath { text, color, .. } => {
                !text.is_empty() && color.a > 0.0
            }
            RenderCommand::DrawTextRun {
                text,
                rect,
                color,
                wrapping,
                spans,
                fill_gradient,
                pattern_fill,
                ..
            } => {
                // Visible when any paint source can ink: base
                // colour, an opaque span override, a visible
                // gradient fill, or a pattern fill. Checking only
                // the base colour deleted whole span/gradient
                // runs whose base happened to be transparent.
                let paint_visible = color.a > 0.0
                    || spans
                        .iter()
                        .any(|s| !s.text.is_empty() && s.color.is_some_and(|c| c.a > 0.0))
                    || fill_gradient.as_ref().is_some_and(|g| g.is_visible())
                    || pattern_fill.is_some();
                // Rich runs shape their spans exclusively, so spans
                // with content are visible even when `text` is empty.
                let has_content = !text.is_empty() || spans.iter().any(|s| !s.text.is_empty());
                has_content
                    && paint_visible
                    && !(*wrapping != crate::scene::TextWrap::None
                        && !(rect.width > 0.0 && rect.width.is_finite()))
            }
            RenderCommand::DrawImage { rect, .. } => rect.width > 0.0 && rect.height > 0.0,
            RenderCommand::DrawShadow { rect, shadow } => {
                rect.width > 0.0
                    && rect.height > 0.0
                    && shadow.color.a > 0.0
                    && shadow.blur_radius >= 0.0
            }
            RenderCommand::DrawGlass { rect, .. } | RenderCommand::DrawLitGlass { rect, .. } => {
                // Glass is never transparent: even a zero-alpha tint still
                // blurs the backdrop behind the rect.
                rect.width > 0.0 && rect.height > 0.0
            }
            // F-064: backdrop filter always counts (identity blur
            // still repaints the region).
            RenderCommand::BackdropFilter { rect, .. } => rect.width > 0.0 && rect.height > 0.0,
            // F-123: custom shader output is opaque-by-contract
            // (replace blending); only degenerate rects cull.
            RenderCommand::DrawCustomShader { rect, .. } => rect.width > 0.0 && rect.height > 0.0,
            RenderCommand::FillPath { path, color, .. } => !path.is_empty() && color.a > 0.0,
            RenderCommand::StrokePath { path, stroke } => {
                // PathStroke contract: width 0 is a 1-device-pixel
                // hairline; negative/non-finite paints nothing.
                !path.is_empty()
                    && stroke.color.a > 0.0
                    && stroke.width.is_finite()
                    && stroke.width >= 0.0
            }
            RenderCommand::DrawSvg { rect, .. } => rect.width > 0.0 && rect.height > 0.0,
            RenderCommand::SetClipPath { .. }
            | RenderCommand::PushSurface { .. }
            | RenderCommand::PopSurface
            | RenderCommand::DrawSurface { .. }
            | RenderCommand::ResetClipPath
            | RenderCommand::PushTransform { .. }
            | RenderCommand::PopTransform
            | RenderCommand::PushLayer { .. }
            | RenderCommand::PopLayer
            | RenderCommand::PushMask { .. }
            | RenderCommand::PopMask => true,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::color::Color;
    use crate::geometry::Rect;

    #[test]
    fn test_encoder_removes_zero_size_rect() {
        let encoder = CommandEncoder;
        let cmds = vec![
            RenderCommand::fill_rect(
                Rect::new(0.0, 0.0, 0.0, 10.0),
                Color::rgba(1.0, 0.0, 0.0, 1.0),
            ),
            RenderCommand::fill_rect(
                Rect::new(0.0, 0.0, 10.0, 0.0),
                Color::rgba(1.0, 0.0, 0.0, 1.0),
            ),
            RenderCommand::fill_rect(
                Rect::new(0.0, 0.0, 10.0, 10.0),
                Color::rgba(1.0, 0.0, 0.0, 1.0),
            ),
        ];
        let out = encoder.encode(cmds);
        assert_eq!(out.len(), 1, "zero-size rects should be removed");
    }

    #[test]
    fn test_encoder_removes_transparent_fill() {
        let encoder = CommandEncoder;
        let cmds = vec![
            RenderCommand::fill_rect(
                Rect::new(0.0, 0.0, 10.0, 10.0),
                Color::rgba(1.0, 0.0, 0.0, 0.0),
            ),
            RenderCommand::fill_rect(
                Rect::new(0.0, 0.0, 10.0, 10.0),
                Color::rgba(1.0, 0.0, 0.0, 1.0),
            ),
        ];
        let out = encoder.encode(cmds);
        assert_eq!(out.len(), 1, "transparent fill should be removed");
    }

    #[test]
    fn test_encoder_removes_empty_text() {
        let encoder = CommandEncoder;
        let cmds = vec![
            RenderCommand::draw_text_run(
                "",
                Rect::new(0.0, 0.0, 100.0, 20.0),
                crate::resources::handle::FontDescriptor::new("sans", 400, 0),
                16.0,
                Color::rgba(0.0, 0.0, 0.0, 1.0),
                crate::scene::TextAlign::Left,
                crate::scene::VerticalAlign::Top,
                crate::scene::TextDirection::Ltr,
                None,
                crate::scene::TextWrap::None,
                0.0,
                crate::scene::EllipsizeMode::Off,
                Vec::new(),
                Default::default(),
            ),
            RenderCommand::draw_text_run(
                "Hello",
                Rect::new(0.0, 0.0, 100.0, 20.0),
                crate::resources::handle::FontDescriptor::new("sans", 400, 0),
                16.0,
                Color::rgba(0.0, 0.0, 0.0, 1.0),
                crate::scene::TextAlign::Left,
                crate::scene::VerticalAlign::Top,
                crate::scene::TextDirection::Ltr,
                None,
                crate::scene::TextWrap::None,
                0.0,
                crate::scene::EllipsizeMode::Off,
                Vec::new(),
                Default::default(),
            ),
        ];
        let out = encoder.encode(cmds);
        assert_eq!(out.len(), 1, "empty text should be removed");
    }

    #[test]
    fn test_encoder_removes_zero_width_stroke() {
        let encoder = CommandEncoder;
        let cmds = vec![
            RenderCommand::stroke_rect(
                Rect::new(0.0, 0.0, 10.0, 10.0),
                Color::rgba(0.0, 0.0, 0.0, 1.0),
                0.0,
            ),
            RenderCommand::stroke_rect(
                Rect::new(0.0, 0.0, 10.0, 10.0),
                Color::rgba(0.0, 0.0, 0.0, 1.0),
                2.0,
            ),
        ];
        let out = encoder.encode(cmds);
        assert_eq!(out.len(), 1, "zero-width stroke should be removed");
    }

    #[test]
    fn test_encoder_preserves_valid_commands() {
        let encoder = CommandEncoder;
        let cmds = vec![
            RenderCommand::fill_rect(
                Rect::new(0.0, 0.0, 10.0, 10.0),
                Color::rgba(1.0, 0.0, 0.0, 1.0),
            ),
            RenderCommand::stroke_rect(
                Rect::new(0.0, 0.0, 10.0, 10.0),
                Color::rgba(0.0, 0.0, 0.0, 1.0),
                1.0,
            ),
            RenderCommand::draw_text_run(
                "Hi",
                Rect::new(0.0, 0.0, 100.0, 20.0),
                crate::resources::handle::FontDescriptor::new("sans", 400, 0),
                16.0,
                Color::rgba(0.0, 0.0, 0.0, 1.0),
                crate::scene::TextAlign::Left,
                crate::scene::VerticalAlign::Top,
                crate::scene::TextDirection::Ltr,
                None,
                crate::scene::TextWrap::None,
                0.0,
                crate::scene::EllipsizeMode::Off,
                Vec::new(),
                Default::default(),
            ),
        ];
        let out = encoder.encode(cmds);
        assert_eq!(out.len(), 3, "all valid commands should be preserved");
    }

    #[test]
    fn test_encoder_culls_empty_fill_path() {
        let encoder = CommandEncoder;
        let empty_path = crate::geometry::Path2D::new();
        let cmds = vec![RenderCommand::fill_path(
            empty_path,
            Color::rgba(1.0, 0.0, 0.0, 1.0),
            crate::scene::ClipRule::NonZero,
        )];
        let out = encoder.encode(cmds);
        assert!(out.is_empty(), "empty fill path should be culled");
    }

    #[test]
    fn test_encoder_culls_transparent_fill_path() {
        let encoder = CommandEncoder;
        let mut path = crate::geometry::Path2D::new();
        path.move_to(0.0, 0.0);
        path.line_to(10.0, 0.0);
        path.line_to(10.0, 10.0);
        path.close();
        let cmds = vec![RenderCommand::fill_path(
            path,
            Color::rgba(1.0, 0.0, 0.0, 0.0),
            crate::scene::ClipRule::NonZero,
        )];
        let out = encoder.encode(cmds);
        assert!(out.is_empty(), "transparent fill path should be culled");
    }

    #[test]
    fn test_encoder_preserves_valid_fill_path() {
        let encoder = CommandEncoder;
        let mut path = crate::geometry::Path2D::new();
        path.move_to(0.0, 0.0);
        path.line_to(10.0, 0.0);
        path.line_to(10.0, 10.0);
        path.close();
        let cmds = vec![RenderCommand::fill_path(
            path,
            Color::rgba(1.0, 0.0, 0.0, 1.0),
            crate::scene::ClipRule::NonZero,
        )];
        let out = encoder.encode(cmds);
        assert_eq!(out.len(), 1);
    }

    #[test]
    fn test_encoder_culls_empty_stroke_path() {
        let encoder = CommandEncoder;
        let empty_path = crate::geometry::Path2D::new();
        let cmds = vec![RenderCommand::stroke_path(
            empty_path,
            Color::rgba(0.0, 0.0, 0.0, 1.0),
            2.0,
        )];
        let out = encoder.encode(cmds);
        assert!(out.is_empty(), "empty stroke path should be culled");
    }

    #[test]
    fn test_encoder_keeps_zero_width_hairline_stroke_path() {
        let encoder = CommandEncoder;
        let mut path = crate::geometry::Path2D::new();
        path.move_to(0.0, 0.0);
        path.line_to(10.0, 10.0);
        let hairline =
            RenderCommand::stroke_path(path.clone(), Color::rgba(0.0, 0.0, 0.0, 1.0), 0.0);
        assert_eq!(
            encoder.encode(vec![hairline]).len(),
            1,
            "width 0 is a 1px hairline and must reach the backends"
        );
        // Negative and non-finite widths paint nothing.
        for w in [-1.0, f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
            let cmd = RenderCommand::stroke_path(path.clone(), Color::rgba(0.0, 0.0, 0.0, 1.0), w);
            assert!(
                encoder.encode(vec![cmd]).is_empty(),
                "stroke width {w} should be culled"
            );
        }
    }

    #[test]
    fn test_encoder_culls_zero_size_svg() {
        let encoder = CommandEncoder;
        let doc = crate::svg::SvgDocument {
            elements: vec![],
            view_box: None,
            width: Some(0.0),
            height: Some(0.0),
            preserve_aspect: Default::default(),
        };
        let cmds = vec![RenderCommand::draw_svg(
            Rect::new(0.0, 0.0, 0.0, 0.0),
            doc,
            0.0,
        )];
        let out = encoder.encode(cmds);
        assert!(out.is_empty(), "zero-size SVG should be culled");
    }

    #[test]
    fn test_encoder_preserves_valid_svg() {
        let encoder = CommandEncoder;
        let doc = crate::svg::SvgDocument {
            elements: vec![],
            view_box: None,
            width: Some(100.0),
            height: Some(100.0),
            preserve_aspect: Default::default(),
        };
        let cmds = vec![RenderCommand::draw_svg(
            Rect::new(0.0, 0.0, 100.0, 100.0),
            doc,
            0.0,
        )];
        let out = encoder.encode(cmds);
        assert_eq!(out.len(), 1);
    }

    #[test]
    fn test_encoder_culls_zero_size_image() {
        let encoder = CommandEncoder;
        let cmds = vec![RenderCommand::draw_image(
            Rect::new(0.0, 0.0, 0.0, 0.0),
            crate::resources::handle::ImageHandle::new(1),
            1.0,
        )];
        let out = encoder.encode(cmds);
        assert!(out.is_empty(), "zero-size image should be culled");
    }

    #[test]
    fn test_encoder_culls_transparent_shadow() {
        let encoder = CommandEncoder;
        let cmds = vec![RenderCommand::draw_shadow(
            Rect::new(0.0, 0.0, 10.0, 10.0),
            crate::scene::Shadow {
                color: Color::rgba(0.0, 0.0, 0.0, 0.0),
                offset: (0.0, 0.0),
                blur_radius: 4.0,
                style: crate::scene::MaskStyle::Normal,
            },
        )];
        let out = encoder.encode(cmds);
        assert!(out.is_empty(), "transparent shadow should be culled");
    }

    #[test]
    fn test_encoder_preserves_clip_commands() {
        let encoder = CommandEncoder;
        let path = crate::geometry::Path2D::new();
        let cmds = vec![
            RenderCommand::set_clip_path(path, crate::scene::ClipRule::NonZero),
            RenderCommand::fill_rect(
                Rect::new(0.0, 0.0, 10.0, 10.0),
                Color::rgba(1.0, 0.0, 0.0, 1.0),
            ),
            RenderCommand::ResetClipPath,
        ];
        let out = encoder.encode(cmds);
        assert_eq!(out.len(), 3, "clip commands should always be preserved");
    }

    #[test]
    fn test_encoder_preserves_glass() {
        // Glass with a zero-alpha tint still blurs the backdrop (T2) -- it must
        // survive command-level culling.
        let encoder = CommandEncoder;
        let cmds = vec![RenderCommand::draw_glass(
            Rect::new(0.0, 0.0, 100.0, 80.0),
            12.0,
            Color::rgba(1.0, 1.0, 1.0, 0.0),
            [16.0; 4],
        )];
        let out = encoder.encode(cmds);
        assert_eq!(out.len(), 1, "glass with zero-alpha tint must be preserved");
    }

    #[test]
    fn test_encoder_culls_transparent_gradient_all_stops() {
        let encoder = CommandEncoder;
        let gradient = crate::color::Gradient::Linear(crate::color::LinearGradient {
            spread: crate::color::GradientSpread::Pad,
            interp: crate::color::InterpSpace::Srgb,
            start: (0.0, 0.0),
            end: (100.0, 0.0),
            stops: vec![
                crate::color::GradientStop {
                    offset: 0.0,
                    color: Color::rgba(1.0, 0.0, 0.0, 0.0),
                };
                2
            ],
            dither: false,
        });
        let cmds = vec![RenderCommand::FillGradient {
            rect: Rect::new(0.0, 0.0, 100.0, 100.0),
            gradient,
            border_radius: [0.0; 4],
        }];
        let out = encoder.encode(cmds);
        assert!(out.is_empty(), "all-transparent gradient should be culled");
    }

    #[test]
    fn test_encoder_keeps_span_and_gradient_text_over_transparent_base() {
        // Audit: a transparent base colour deleted whole runs even
        // when spans/gradient carried the visible paint.
        let encoder = CommandEncoder;
        let run = |color: Color,
                   spans: Vec<crate::scene::TextSpan>,
                   fill_gradient: Option<crate::color::Gradient>|
         -> RenderCommand {
            RenderCommand::DrawTextRun {
                text: "Hi".into(),
                rect: Rect::new(0.0, 0.0, 100.0, 20.0),
                font: crate::resources::handle::FontDescriptor::default(),
                font_size: 16.0,
                color,
                horizontal_align: crate::scene::TextAlign::Left,
                vertical_align: crate::scene::VerticalAlign::Top,
                direction: crate::scene::TextDirection::default(),
                line_height: None,
                wrapping: crate::scene::TextWrap::None,
                letter_spacing: 0.0,
                ellipsize: crate::scene::EllipsizeMode::Off,
                spans,
                fill_gradient,
                sdf: false,
                hinting: crate::scene::TextHinting::Default,
                pattern_fill: None,
            }
        };
        let clear = Color::rgba(0.0, 0.0, 0.0, 0.0);
        let red = Color::rgba(1.0, 0.0, 0.0, 1.0);
        // Opaque span over transparent base: kept.
        let span = crate::scene::TextSpan {
            text: "Hi".into(),
            color: Some(red),
            ..Default::default()
        };
        assert_eq!(
            encoder
                .encode(vec![run(clear, vec![span.clone()], None)])
                .len(),
            1
        );
        // Visible gradient over transparent base: kept.
        let gradient = crate::color::Gradient::Linear(crate::color::LinearGradient {
            spread: crate::color::GradientSpread::Pad,
            interp: crate::color::InterpSpace::Srgb,
            start: (0.0, 0.0),
            end: (100.0, 0.0),
            stops: vec![
                crate::color::GradientStop {
                    offset: 0.0,
                    color: red,
                };
                2
            ],
            dither: false,
        });
        assert_eq!(
            encoder
                .encode(vec![run(clear, vec![], Some(gradient))])
                .len(),
            1
        );
        // Everything transparent: still culled.
        assert!(encoder.encode(vec![run(clear, vec![], None)]).is_empty());

        // Spans-only rich run (empty base text) keeps its visible span.
        let mut spans_only = run(clear, vec![span], None);
        if let RenderCommand::DrawTextRun { text, .. } = &mut spans_only {
            text.clear();
        }
        assert_eq!(encoder.encode(vec![spans_only]).len(), 1);
        // NaN wrapping width must be culled, not treated as > 0.
        let mut nan_width = run(red, vec![], None);
        if let RenderCommand::DrawTextRun { rect, wrapping, .. } = &mut nan_width {
            rect.width = f32::NAN;
            *wrapping = crate::scene::TextWrap::Word;
        }
        assert!(encoder.encode(vec![nan_width]).is_empty());
    }

    /// C-1: public filter fields on PushLayer are clamped in the final
    /// encoder pass before any backend sees them.
    #[test]
    fn test_encoder_sanitizes_push_layer_filters() {
        let encoder = CommandEncoder;
        let cmd = RenderCommand::PushLayer {
            opacity: 1.0,
            blend: crate::scene::BlendMode::SourceOver,
            blur: 0.0,
            offset: [0.0, 0.0],
            morphology: None,
            convolve: Some(crate::scene::Convolve {
                kernel: [f32::NAN; 49],
                order: (u32::MAX, 0),
                divisor: 0.0,
                bias: f32::INFINITY,
                preserve_alpha: false,
                target: (100, 100),
            }),
            turbulence: Some(crate::scene::Turbulence {
                base_frequency: (f32::NAN, f32::INFINITY),
                octaves: 9999,
                seed: 1,
                turb_type: crate::scene::TurbType::Turbulence,
            }),
            displacement: Some(crate::scene::Displacement {
                scale: f32::NAN,
                x_channel: 42,
                y_channel: 7,
                map: Some(crate::scene::DisplacementMap::Turbulence(
                    crate::scene::Turbulence {
                        base_frequency: (0.1, f32::NAN),
                        octaves: 0,
                        seed: 0,
                        turb_type: crate::scene::TurbType::Turbulence,
                    },
                )),
            }),
            lighting: None,
            mask_style: crate::scene::MaskStyle::Normal,
            rect: None,
        };
        let out = encoder.encode(vec![cmd]);
        let RenderCommand::PushLayer {
            convolve,
            turbulence,
            displacement,
            ..
        } = &out[0]
        else {
            panic!("unexpected command");
        };
        let c = convolve.expect("convolve kept");
        assert_eq!(c.order, (7, 1));
        assert_eq!(c.target, (6, 0));
        assert_eq!(c.divisor, 1.0);
        assert_eq!(c.bias, 0.0);
        assert!(c.kernel.iter().all(|k| *k == 0.0));
        let t = turbulence.expect("turbulence kept");
        assert_eq!(t.octaves, 16);
        assert_eq!(t.base_frequency, (0.0, 0.0));
        let d = displacement.expect("displacement kept");
        assert_eq!(d.scale, 0.0);
        assert_eq!((d.x_channel, d.y_channel), (3, 3));
        match d.map {
            Some(crate::scene::DisplacementMap::Turbulence(t)) => {
                assert_eq!(t.octaves, 1);
                assert_eq!(t.base_frequency, (0.1, 0.0));
            }
            other => panic!("unexpected map {other:?}"),
        }
    }

    /// C-2: invalid sized-layer rects are cleared centrally so every backend
    /// falls back to the enclosing extent instead of allocating garbage.
    #[test]
    fn test_encoder_sanitizes_push_layer_rect() {
        let encoder = CommandEncoder;
        let mk = |rect: Option<Rect>| RenderCommand::PushLayer {
            opacity: 1.0,
            blend: crate::scene::BlendMode::SourceOver,
            blur: 0.0,
            offset: [0.0, 0.0],
            morphology: None,
            convolve: None,
            turbulence: None,
            displacement: None,
            lighting: None,
            mask_style: crate::scene::MaskStyle::Normal,
            rect,
        };
        let invalid = [
            Some(Rect::new(f32::NAN, 0.0, 10.0, 10.0)),
            Some(Rect::new(0.0, 0.0, f32::INFINITY, 10.0)),
            Some(Rect::new(0.0, 0.0, 0.0, 10.0)),
            Some(Rect::new(0.0, 0.0, 10.0, -5.0)),
            Some(Rect::new(0.0, 0.0, 1.0e30, 10.0)),
        ];
        for r in invalid {
            let out = encoder.encode(vec![mk(r)]);
            match &out[0] {
                RenderCommand::PushLayer { rect, .. } => assert!(rect.is_none(), "cleared {r:?}"),
                _ => panic!("unexpected variant"),
            }
        }
        let out = encoder.encode(vec![mk(Some(Rect::new(10.0, 20.0, 30.0, 40.0))), mk(None)]);
        match &out[0] {
            RenderCommand::PushLayer { rect, .. } => {
                assert_eq!(*rect, Some(Rect::new(10.0, 20.0, 30.0, 40.0)))
            }
            _ => panic!("unexpected variant"),
        }
    }
}
