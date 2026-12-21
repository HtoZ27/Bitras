//! Rect/matrix conversion helpers for the iced geometry
//! layer (split from `geometry.rs`, WP-19 pure move).

use super::*;

pub(super) fn is_identity(m: &[f32; 16]) -> bool {
    m.iter()
        .zip(IDENTITY.iter())
        .all(|(a, b)| (a - b).abs() <= 1e-6)
}

pub(super) fn to_bitras_rect(r: Rectangle) -> BitrasRect {
    BitrasRect::new(r.x, r.y, r.width.max(0.0), r.height.max(0.0))
}

pub(super) fn to_iced_rect(r: BitrasRect) -> Rectangle {
    Rectangle::new(Point::new(r.x, r.y), Size::new(r.width, r.height))
}

pub(super) fn nonzero(r: &BitrasRect) -> bool {
    r.width > 0.0 && r.height > 0.0
}

/// Uniform axis-aligned scale + translation held by a matrix, if any.
///
/// Returns `(scale, tx, ty)`. Mirrors the fast-path condition of the
/// reference renderers: pure 2D scale with `sx == sy > 0` plus translation --
/// no skew, rotation (not even 90 deg), negative scale, perspective, or z
/// manipulation. `m` is column-major (`m[col * 4 + row]`).
pub(super) fn uniform_scale_translate(m: &[f32; 16]) -> Option<(f32, f32, f32)> {
    let eps = 1e-6;
    let (a, b, c, d, e, f) = (m[0], m[1], m[4], m[5], m[12], m[13]);
    if b.abs() > eps || c.abs() > eps {
        return None;
    }
    if (a - d).abs() > eps * a.abs().max(d.abs()).max(1.0) {
        return None;
    }
    if a <= 0.0 {
        return None;
    }
    // The z/w lanes must be the identity: no perspective and no z shear.
    if m[2] != 0.0
        || m[3] != 0.0
        || m[6] != 0.0
        || m[7] != 0.0
        || m[8] != 0.0
        || m[9] != 0.0
        || m[10] != 1.0
        || m[11] != 0.0
        || m[14] != 0.0
        || m[15] != 1.0
    {
        return None;
    }
    Some((a, e, f))
}

/// Build the shaped `Text` node for a canvas text run.
///
/// The uniform scale is baked into the font size (tiny-skia style) so the
/// node itself needs no transform matrix. Returns `None` when the run needs
/// the outline fallback: a non-uniform/rotated/skewed/perspective transform,
/// or `Justified` horizontal alignment (the engine can only justify inside a
/// known box, which the canvas API does not have when `max_width` is slack).
///
/// Vertical anchoring works because `rect.height` stays zero: Top draws from
/// `rect.y`, Center ink-centers on `rect.y`, and Bottom anchors the
/// line-box bottom to `rect.y` (backends treat a zero-height rect as a
/// bottom anchor). Horizontal anchoring: `rect.x` is pre-shifted for the
/// bounded (finite `max_width`) case, while the unbounded case relies on
/// the backends' unbounded offset math (a zero-width rect anchors Left at
/// `rect.x`, Center at `rect.x - advance / 2`, Right at `rect.x - advance`).
pub(super) fn canvas_text_node(
    text: &geometry::Text,
    transform: Option<[f32; 16]>,
    clip: Option<BitrasRect>,
) -> Option<Node> {
    let (scale, tx, ty) = match transform {
        None => (1.0, 0.0, 0.0),
        Some(m) => uniform_scale_translate(&m)?,
    };

    if matches!(text.align_x, iced_core::text::Alignment::Justified) {
        return None;
    }

    let size = text.size.0 * scale;
    let finite_width = text.max_width.is_finite();
    let width = if finite_width {
        text.max_width * scale
    } else {
        0.0
    };
    let mapped_x = tx + scale * text.position.x;
    let mapped_y = ty + scale * text.position.y;
    let rect_x = match text.align_x {
        iced_core::text::Alignment::Default
        | iced_core::text::Alignment::Left
        | iced_core::text::Alignment::Justified => mapped_x,
        iced_core::text::Alignment::Center => mapped_x - width * 0.5,
        iced_core::text::Alignment::Right => mapped_x - width,
    };

    let (horizontal_align, direction) = to_text_params(text.align_x, &text.content);
    let line_height = match text.line_height {
        iced_core::text::LineHeight::Absolute(px) => to_line_height(
            iced_core::text::LineHeight::Absolute(iced_core::Pixels(px.0 * scale)),
            size,
        ),
        other => to_line_height(other, size),
    };

    Some(Node {
        transform: None,
        opacity: 1.0,
        clip,
        clip_path: None,
        mask_filter: None,
        kind: NodeKind::Text(TextNode {
            rect: BitrasRect::new(rect_x, mapped_y, width, 0.0),
            text: text.content.clone(),
            font: to_font_descriptor(text.font),
            font_size: size,
            color: to_bitras_color(text.color),
            horizontal_align,
            vertical_align: to_vertical_align(text.align_y),
            direction,
            line_height,
            // Finite width wraps like iced's canvas paragraph (word wrap,
            // the iced default); infinite width stays unbounded.
            wrapping: if finite_width {
                TextWrap::Word
            } else {
                TextWrap::None
            },
            letter_spacing: 0.0,
            ellipsize: bitras_core::scene::EllipsizeMode::Off,
            embolden: false,
            sdf: false,
            hinting: Default::default(),
            pattern_fill: Default::default(),
            gradient_fill: None,
            shadow: None,
            outline: None,
            spans: Vec::new(),
        }),
    })
}
