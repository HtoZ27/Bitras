//! `RenderCommand` constructors and geometry transforms
//! (split from `command.rs`, WP-19 pure move).

use super::*;

impl RenderCommand {
    /// Scale this command's geometry by `s` (logical -> physical pixels).
    /// Colors, fill rules, rotation angles and opacities are unchanged.
    ///
    /// #7: matrices are conjugated (`S * M * S^-^1`), because the child
    /// geometry they transform is scaled by `S` as well. Pre-multiplying
    /// alone (`S * M`) applied against scaled geometry yields
    /// `S * M * (S * p)` -- a double scale under rotation/translation.
    /// Conjugation keeps the 2D linear part intact and scales only the
    /// translation/projective coupling: `m[8,9,12,13] *= s` and
    /// `m[2,3,6,7] /= s` (uniform `S = diag(s, s, 1, 1)`).
    pub fn scale(&mut self, s: f32) {
        fn scale_radii(radii: &mut [f32; 4], s: f32) {
            for r in radii {
                *r *= s;
            }
        }
        fn scale_matrix(m: &mut [f32; 16], s: f32) {
            if !s.is_finite() || s <= 0.0 {
                return;
            }
            for i in [8usize, 9, 12, 13] {
                m[i] *= s;
            }
            let inv = 1.0 / s;
            for i in [2usize, 3, 6, 7] {
                m[i] *= inv;
            }
        }
        match self {
            Self::FillRect {
                rect,
                border_radius,
                ..
            } => {
                *rect = rect.scaled(s);
                scale_radii(border_radius, s);
            }
            Self::FillGradient {
                rect,
                gradient,
                border_radius,
            } => {
                *rect = rect.scaled(s);
                gradient.scale_geometry(s);
                scale_radii(border_radius, s);
            }
            Self::FillGradientTransformed {
                rect,
                border_radius,
                gradient,
                transform,
            } => {
                // Local geometry (rect, radii, gradient) scales with S and
                // the conjugated matrix maps it back to scaled screen space.
                *rect = rect.scaled(s);
                scale_radii(border_radius, s);
                gradient.scale_geometry(s);
                scale_matrix(transform, s);
            }
            Self::StrokeRect {
                rect,
                width,
                border_radius,
                ..
            } => {
                *rect = rect.scaled(s);
                *width *= s;
                scale_radii(border_radius, s);
            }
            Self::DrawTextRun {
                rect,
                font_size,
                line_height,
                letter_spacing,
                spans,
                fill_gradient,
                pattern_fill,
                ..
            } => {
                *rect = rect.scaled(s);
                *font_size *= s;
                *letter_spacing *= s;
                if let Some(lh) = line_height {
                    *lh *= s;
                }
                if let Some(g) = fill_gradient {
                    g.scale_geometry(s);
                }
                if let Some(pf) = pattern_fill {
                    pf.tile_scale *= s;
                    if let Some(m) = pf.transform.as_mut() {
                        for v in m {
                            *v *= s;
                        }
                    }
                }
                for span in spans.iter_mut() {
                    if let Some(sz) = span.size.as_mut() {
                        *sz *= s;
                    }
                    if let Some(lh) = span.line_height.as_mut() {
                        *lh *= s;
                    }
                }
            }
            Self::DrawImage { rect, .. } => {
                *rect = rect.scaled(s);
            }
            Self::DrawShadow { rect, shadow } => {
                *rect = rect.scaled(s);
                shadow.offset.0 *= s;
                shadow.offset.1 *= s;
                shadow.blur_radius *= s;
            }
            Self::DrawGlass {
                rect,
                blur_radius,
                border_radius,
                ..
            }
            | Self::BackdropFilter {
                rect,
                blur_radius,
                border_radius,
            } => {
                *rect = rect.scaled(s);
                *blur_radius *= s;
                scale_radii(border_radius, s);
            }
            Self::DrawLitGlass {
                rect,
                blur_radius,
                border_radius,
                optics,
                glass_lights,
                ..
            } => {
                *rect = rect.scaled(s);
                *blur_radius *= s;
                scale_radii(border_radius, s);
                optics.thickness_px *= s;
                optics.bevel_px *= s;
                optics.gap_px *= s;
                optics.dome_px *= s;
                optics.shape_radius_px *= s;
                optics.shape_b_radius_px *= s;
                optics.union_k_px *= s;
                optics.shape_b_rect = optics.shape_b_rect.map(|v| v * s);
                optics.settings.shadow_offset[0] *= s;
                optics.settings.shadow_offset[1] *= s;
                optics.settings.shadow_blur *= s;
                for l in glass_lights.iter_mut() {
                    // pos = [x, y, z, radius]: all are pixel measures.
                    l.pos[0] *= s;
                    l.pos[1] *= s;
                    l.pos[2] *= s;
                    l.pos[3] *= s;
                }
            }
            Self::DrawCustomShader { rect, .. } => {
                *rect = rect.scaled(s);
            }
            Self::DrawTextRunOnPath {
                rect,
                path,
                start_offset,
                font_size,
                ..
            } => {
                *rect = rect.scaled(s);
                path.scale(s);
                *start_offset *= s;
                *font_size *= s;
            }
            Self::FillPath { path, .. } => path.scale(s),
            Self::StrokePath { path, stroke } => {
                path.scale(s);
                // F-125: non-scaling strokes keep device-pixel
                // width/dash under DPI scaling too.
                if !stroke.non_scaling_stroke {
                    stroke.width *= s;
                    if let Some(dash) = stroke.dash.as_mut() {
                        *dash = dash.scaled(s);
                    }
                }
            }
            Self::DrawSvg { rect, .. } => {
                *rect = rect.scaled(s);
            }
            Self::SetClipPath { path, .. } => path.scale(s),
            Self::PushTransform { matrix } => scale_matrix(matrix, s),
            Self::PushLayer {
                blur,
                offset,
                morphology,
                displacement,
                lighting,
                rect,
                ..
            } => {
                *blur *= s;
                offset[0] *= s;
                offset[1] *= s;
                if let Some(m) = morphology {
                    m.radius[0] *= s;
                    m.radius[1] *= s;
                }
                // B2#7: displacement amount and lighting kernel/light
                // geometry are pixel measures and scale with the rest.
                if let Some(d) = displacement {
                    d.scale *= s;
                }
                if let Some(l) = lighting {
                    l.kernel_unit_length *= s;
                    match &mut l.light {
                        crate::scene::LightSource::Point { x, y, z } => {
                            *x *= s;
                            *y *= s;
                            *z *= s;
                        }
                        crate::scene::LightSource::Spot {
                            x,
                            y,
                            z,
                            points_at_x,
                            points_at_y,
                            points_at_z,
                            ..
                        } => {
                            *x *= s;
                            *y *= s;
                            *z *= s;
                            *points_at_x *= s;
                            *points_at_y *= s;
                            *points_at_z *= s;
                        }
                        crate::scene::LightSource::Distant { .. } => {}
                    }
                }
                if let Some(r) = rect {
                    *r = r.scaled(s);
                }
            }
            Self::ResetClipPath
            | Self::PushSurface { .. }
            | Self::PopSurface
            | Self::DrawSurface { .. }
            | Self::PopTransform
            | Self::PopLayer
            | Self::PushMask { .. }
            | Self::PopMask => {}
        }
    }

    /// Translate this command's geometry by `(dx, dy)` (F-112
    /// banding): rects/paths/gradient geometry/clip paths move;
    /// relative offsets (layer composite offset, shadow offset)
    /// and sizes stay. `PushTransform` matrices gain the
    /// translation in their translation column (post-translate).
    pub fn translate(&mut self, dx: f32, dy: f32) {
        fn tr(rect: &mut Rect, dx: f32, dy: f32) {
            rect.x += dx;
            rect.y += dy;
        }
        // Post-translate in homogeneous space: T(dx,dy) * M adds
        // dx*row3 to row0 and dy*row3 to row1. For a plain affine row3
        // ([0,0,0,1]) this reduces to m[12]/m[13] += dx/dy.
        fn tr_matrix(m: &mut [f32; 16], dx: f32, dy: f32) {
            let (r3x, r3y, r3w) = (m[3], m[7], m[15]);
            m[0] += dx * r3x;
            m[4] += dx * r3y;
            m[8] += 0.0;
            m[12] += dx * r3w;
            m[1] += dy * r3x;
            m[5] += dy * r3y;
            m[9] += 0.0;
            m[13] += dy * r3w;
        }
        match self {
            Self::FillRect { rect, .. }
            | Self::StrokeRect { rect, .. }
            | Self::DrawImage { rect, .. }
            | Self::DrawShadow { rect, .. }
            | Self::DrawSvg { rect, .. } => tr(rect, dx, dy),
            Self::FillGradient { rect, gradient, .. } => {
                tr(rect, dx, dy);
                gradient.translate_geometry(dx, dy);
            }
            Self::FillGradientTransformed {
                rect, transform, ..
            } => {
                tr(rect, dx, dy);
                tr_matrix(transform, dx, dy);
            }
            Self::DrawTextRun { rect, .. } => tr(rect, dx, dy),
            Self::DrawTextRunOnPath { rect, path, .. } => {
                tr(rect, dx, dy);
                path.translate(dx, dy);
            }
            Self::DrawGlass { rect, .. } | Self::BackdropFilter { rect, .. } => {
                tr(rect, dx, dy);
            }
            Self::DrawLitGlass {
                rect,
                optics,
                glass_lights,
                ..
            } => {
                tr(rect, dx, dy);
                optics.shape_b_rect[0] += dx;
                optics.shape_b_rect[1] += dy;
                for l in glass_lights.iter_mut() {
                    l.pos[0] += dx;
                    l.pos[1] += dy;
                }
            }
            Self::DrawCustomShader { rect, .. } => tr(rect, dx, dy),
            Self::FillPath { path, .. } => path.translate(dx, dy),
            Self::StrokePath { path, .. } => path.translate(dx, dy),
            Self::SetClipPath { path, .. } => path.translate(dx, dy),
            Self::PushTransform { matrix } => tr_matrix(matrix, dx, dy),
            Self::PushLayer { rect, .. } => {
                if let Some(rect) = rect {
                    tr(rect, dx, dy);
                }
            }
            Self::ResetClipPath
            | Self::PushSurface { .. }
            | Self::PopSurface
            | Self::DrawSurface { .. }
            | Self::PopTransform
            | Self::PopLayer
            | Self::PushMask { .. }
            | Self::PopMask => {}
        }
    }

    /// Create a fill-rect command with no border radius.
    pub fn fill_rect(rect: Rect, color: Color) -> Self {
        Self::FillRect {
            rect,
            color,
            border_radius: [0.0; 4],
        }
    }

    /// Create a fill-rect command with rounded corners.
    pub fn fill_rect_rounded(rect: Rect, color: Color, border_radius: [f32; 4]) -> Self {
        Self::FillRect {
            rect,
            color,
            border_radius,
        }
    }

    /// Create a fill-gradient command with no border radius.
    pub fn fill_gradient(rect: Rect, gradient: Gradient) -> Self {
        Self::FillGradient {
            rect,
            gradient,
            border_radius: [0.0; 4],
        }
    }

    /// Create a gradient fill whose local paint coordinates are transformed
    /// by `transform` (rotation, shear, scale or perspective).
    pub fn fill_gradient_transformed(
        rect: Rect,
        gradient: Gradient,
        border_radius: [f32; 4],
        transform: [f32; 16],
    ) -> Self {
        Self::FillGradientTransformed {
            rect,
            gradient,
            border_radius,
            transform,
        }
    }

    /// Create a stroke-rect command.
    pub fn stroke_rect(rect: Rect, color: Color, width: f32) -> Self {
        Self::StrokeRect {
            rect,
            color,
            width,
            border_radius: [0.0; 4],
        }
    }

    /// Create a stroke-rect command with per-corner radii (C8).
    pub fn stroke_rect_rounded(
        rect: Rect,
        color: Color,
        width: f32,
        border_radius: [f32; 4],
    ) -> Self {
        Self::StrokeRect {
            rect,
            color,
            width,
            border_radius,
        }
    }

    /// Create a draw-text-run command (T1 RTL).
    ///
    /// Mirrors every field of [`crate::scene::TextNode`], which several backends accept as
    /// individual parameters; group the arguments into a struct only if the
    /// field set moves again.
    #[allow(clippy::too_many_arguments)]
    pub fn draw_text_run(
        text: &str,
        rect: Rect,
        font: FontDescriptor,
        font_size: f32,
        color: Color,
        horizontal_align: TextAlign,
        vertical_align: VerticalAlign,
        direction: TextDirection,
        line_height: Option<f32>,
        wrapping: TextWrap,
        letter_spacing: f32,
        ellipsize: crate::scene::EllipsizeMode,
        spans: Vec<TextSpan>,
        hinting: crate::scene::TextHinting,
    ) -> Self {
        Self::DrawTextRun {
            text: text.to_string(),
            rect,
            font,
            font_size,
            color,
            horizontal_align,
            vertical_align,
            direction,
            line_height,
            wrapping,
            letter_spacing,
            ellipsize,
            spans,
            fill_gradient: None,
            sdf: false,
            hinting,
            pattern_fill: None,
        }
    }

    /// Like [`Self::draw_text_run`] with a gradient fill (F-073):
    /// glyphs are tinted per glyph by sampling `gradient` at their
    /// centers in rect-local coordinates.
    #[allow(clippy::too_many_arguments)]
    pub fn draw_text_run_gradient(
        text: &str,
        rect: Rect,
        font: FontDescriptor,
        font_size: f32,
        color: Color,
        horizontal_align: TextAlign,
        vertical_align: VerticalAlign,
        direction: TextDirection,
        line_height: Option<f32>,
        wrapping: TextWrap,
        letter_spacing: f32,
        ellipsize: crate::scene::EllipsizeMode,
        spans: Vec<TextSpan>,
        gradient: crate::color::Gradient,
        hinting: crate::scene::TextHinting,
    ) -> Self {
        Self::DrawTextRun {
            text: text.to_string(),
            rect,
            font,
            font_size,
            color,
            horizontal_align,
            vertical_align,
            direction,
            line_height,
            wrapping,
            letter_spacing,
            ellipsize,
            spans,
            fill_gradient: Some(gradient),
            sdf: false,
            hinting,
            pattern_fill: None,
        }
    }

    /// Text run with optional gradient fill and SDF mode (F-084).
    #[allow(clippy::too_many_arguments)]
    pub fn draw_text_run_filled(
        text: &str,
        rect: Rect,
        font: FontDescriptor,
        font_size: f32,
        color: Color,
        horizontal_align: TextAlign,
        vertical_align: VerticalAlign,
        direction: TextDirection,
        line_height: Option<f32>,
        wrapping: TextWrap,
        letter_spacing: f32,
        ellipsize: crate::scene::EllipsizeMode,
        spans: Vec<TextSpan>,
        gradient: Option<crate::color::Gradient>,
        sdf: bool,
        hinting: crate::scene::TextHinting,
        pattern: Option<PatternTextFill>,
    ) -> Self {
        Self::DrawTextRun {
            text: text.to_string(),
            rect,
            font,
            font_size,
            color,
            horizontal_align,
            vertical_align,
            direction,
            line_height,
            wrapping,
            letter_spacing,
            ellipsize,
            spans,
            fill_gradient: gradient,
            sdf,
            hinting,
            pattern_fill: pattern,
        }
    }

    /// Create a draw-image command.
    pub fn draw_image(rect: Rect, handle: ImageHandle, opacity: f32) -> Self {
        Self::draw_image_styled(rect, handle, opacity, 0.0, ImageFilter::default())
    }

    /// Create a draw-image command with rotation and sampling filter.
    pub fn draw_image_styled(
        rect: Rect,
        handle: ImageHandle,
        opacity: f32,
        rotation: f32,
        filter: ImageFilter,
    ) -> Self {
        Self::DrawImage {
            rect,
            handle,
            opacity,
            rotation,
            filter,
            uv_rect: [0.0, 0.0, 1.0, 1.0],
        }
    }

    /// Image draw with a UV subrect (F-069: repeat tiles, nine-slice
    /// cells). `uv_rect` is `[u0, v0, u1, v1]` in image space;
    /// reversed ranges mirror.
    pub fn draw_image_uv(
        rect: Rect,
        handle: ImageHandle,
        opacity: f32,
        rotation: f32,
        filter: ImageFilter,
        uv_rect: [f32; 4],
    ) -> Self {
        Self::DrawImage {
            rect,
            handle,
            opacity,
            rotation,
            filter,
            uv_rect,
        }
    }

    /// Create a draw-shadow command.
    pub fn draw_shadow(rect: Rect, shadow: Shadow) -> Self {
        Self::DrawShadow { rect, shadow }
    }

    /// Create a backdrop-filter command (F-064, see
    /// [`RenderCommand::BackdropFilter`]).
    pub fn backdrop_filter(rect: Rect, blur_radius: f32, border_radius: [f32; 4]) -> Self {
        Self::BackdropFilter {
            rect,
            blur_radius,
            border_radius,
        }
    }

    /// Create a draw-glass command (backdrop pass, see [`RenderCommand::DrawGlass`]).
    pub fn draw_glass(rect: Rect, blur_radius: f32, tint: Color, border_radius: [f32; 4]) -> Self {
        Self::DrawGlass {
            rect,
            blur_radius,
            tint,
            border_radius,
        }
    }

    /// Create a lit-glass command (see [`RenderCommand::DrawLitGlass`]).
    pub fn draw_lit_glass(
        rect: Rect,
        blur_radius: f32,
        tint: Color,
        border_radius: [f32; 4],
        optics: crate::lighting::GlassOptics,
        fluence_grid: Option<crate::lighting::FluenceGrid>,
    ) -> Self {
        Self::DrawLitGlass {
            rect,
            blur_radius,
            tint,
            border_radius,
            optics,
            fluence_grid,
            glass_lights: Vec::new(),
        }
    }

    /// Create a lit-glass command with physical GGX sphere lights
    /// (see [`RenderCommand::DrawLitGlass`]). The lights are only
    /// consumed when `optics.physical` is set.
    pub fn draw_lit_glass_with_lights(
        rect: Rect,
        blur_radius: f32,
        tint: Color,
        border_radius: [f32; 4],
        optics: crate::lighting::GlassOptics,
        fluence_grid: Option<crate::lighting::FluenceGrid>,
        glass_lights: Vec<crate::lighting::GlassLight>,
    ) -> Self {
        Self::DrawLitGlass {
            rect,
            blur_radius,
            tint,
            border_radius,
            optics,
            fluence_grid,
            glass_lights,
        }
    }

    /// Create a fill-path command.
    pub fn fill_path(path: Path2D, color: Color, rule: ClipRule) -> Self {
        Self::FillPath { path, color, rule }
    }

    /// Create a stroke-path command with a solid butt-capped Miter-join stroke.
    pub fn stroke_path(path: Path2D, color: Color, width: f32) -> Self {
        Self::StrokePath {
            path,
            stroke: PathStroke::solid(color, width),
        }
    }

    /// Create a stroke-path command with a full [`PathStroke`] style.
    pub fn stroke_path_styled(path: Path2D, stroke: PathStroke) -> Self {
        Self::StrokePath { path, stroke }
    }

    /// Create a draw-SVG command.
    pub fn draw_svg(rect: Rect, document: impl Into<Arc<SvgDocument>>, rotation: f32) -> Self {
        Self::DrawSvg {
            rect,
            document: document.into(),
            rotation,
        }
    }

    /// Create a set-clip-path command.
    pub fn set_clip_path(path: Path2D, rule: ClipRule) -> Self {
        Self::SetClipPath {
            path,
            rule,
            op: crate::scene::ClipCombine::Intersect,
        }
    }

    /// Create a clip-op command (F-065): combine `path` with the
    /// active clip via `op` (Intersect replaces the first level,
    /// Difference subtracts from it).
    pub fn clip_op(path: Path2D, rule: ClipRule, op: crate::scene::ClipCombine) -> Self {
        Self::SetClipPath { path, rule, op }
    }

    /// Create a reset-clip-path command.
    pub fn reset_clip_path() -> Self {
        Self::ResetClipPath
    }

    /// Create a push-transform command (D5).
    pub fn push_transform(matrix: [f32; 16]) -> Self {
        Self::PushTransform { matrix }
    }

    /// Create a pop-transform command (D5).
    pub fn pop_transform() -> Self {
        Self::PopTransform
    }
}
