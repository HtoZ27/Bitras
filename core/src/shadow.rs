//! Soft-shadow tessellation for the vertex-colour backends.
//!
//! Raven draws a shadow as one analytic primitive: for a point at signed
//! distance `d` from the rounded rect, `coverage = 1 - smoothstep(-blur, blur, d)`
//! (`rvn_paint_shadow` in `src/render/draw.c`, `PRIM_SHADOW` in the fragment
//! shader). OpenGL and software approximate the same field with a separable
//! Gaussian blur (sigma = radius / 2, half coverage on the edge).
//!
//! Vulkan and WebGPU have neither a per-fragment shadow shader nor a
//! per-primitive offscreen pass, so this module samples the Raven SDF field on
//! concentric outlines and emits a triangle mesh with per-vertex alpha. The
//! result matches the reference curve at every ring and interpolates linearly
//! between rings; with 12 rings the worst-case alpha error is a few percent,
//! far below the quantization step of 8-bit output at typical blur radii.
//!
//! `[TL, TR, BR, BL]` corner radii are not part of `RenderCommand::DrawShadow`
//! (iced drops them), so the shape is a plain rect as in Raven's
//! `rvn_paint_shadow` call for non-glass widgets.

use crate::color::Color;
use crate::geometry::Rect;
use crate::gradient::{ray_outline_distance, rounded_rect_outline, GradientVertex};

/// Mesh vertex type shared with the gradient tessellator.
pub type ShadowVertex = GradientVertex;

/// Angular samples per ring. Shadows are deliberately blurry, so 32 rays keep
/// the rounded offset contours within a third of a pixel at 4K radii.
const SHADOW_SEGMENTS: usize = 32;

/// Rings between the inner (full-coverage) and outer (zero-coverage) contours.
const SHADOW_RINGS: usize = 12;

/// Maximum blur radius, matching the software/OpenGL shadow clamp.
const MAX_BLUR: f32 = 64.0;

/// Build a triangle list for a soft shadow of `rect` with the given colour and
/// Gaussian-equivalent blur radius.
///
/// Coverage follows Raven's `1 - smoothstep(-blur, blur, d)`: the rect edge is
/// at 50%, `blur` pixels inside is fully opaque, `blur` pixels outside is
/// fully transparent. A non-positive blur degrades to a solid rect, exactly
/// like the software fast path.
pub fn shadow_mesh(rect: Rect, color: Color, blur_radius: f32) -> Vec<ShadowVertex> {
    shadow_mesh_styled(rect, color, blur_radius, crate::scene::MaskStyle::Normal)
}

/// Styled shadow mesh (F-067): coverage follows `style`
/// (see `styled_coverage`).
pub fn shadow_mesh_styled(
    rect: Rect,
    color: Color,
    blur_radius: f32,
    style: crate::scene::MaskStyle,
) -> Vec<ShadowVertex> {
    if !rect.x.is_finite()
        || !rect.y.is_finite()
        || !rect.width.is_finite()
        || !rect.height.is_finite()
        || !rect.right().is_finite()
        || !rect.bottom().is_finite()
        || rect.width <= 0.0
        || rect.height <= 0.0
        || !color.r.is_finite()
        || !color.g.is_finite()
        || !color.b.is_finite()
        || !color.a.is_finite()
        || color.a <= 0.0
    {
        return Vec::new();
    }

    let blur = if blur_radius.is_finite() {
        blur_radius.clamp(0.0, MAX_BLUR)
    } else {
        0.0
    };

    if blur <= 0.0 {
        return solid_rect(rect, color);
    }

    // Raven clamps the smoothstep width to at least half a pixel so a
    // sub-pixel blur still antialiases instead of vanishing.
    let blur = blur.max(0.5);

    // The SDF field inside the rect bottoms out half the short side from the
    // edge; deeper points are all fully covered. Clamp the innermost ring
    // there so a blur wider than the rect still fades monotonically.
    let max_inset = (rect.width.min(rect.height) * 0.5 - 0.5).max(0.0);
    let inner = -blur.min(max_inset);
    let outer = blur;

    let center = (rect.x + rect.width * 0.5, rect.y + rect.height * 0.5);

    // One ring per coverage step. All rings share the same ray directions so
    // consecutive rings triangulate as bands.
    let angles: Vec<f32> = (0..SHADOW_SEGMENTS)
        .map(|i| (i as f32 / SHADOW_SEGMENTS as f32) * std::f32::consts::TAU)
        .collect();

    let mut rings: Vec<(f32, Vec<(f32, f32)>)> = Vec::with_capacity(SHADOW_RINGS + 1);
    for step in 0..=SHADOW_RINGS {
        let t = step as f32 / SHADOW_RINGS as f32;
        let distance = inner + (outer - inner) * t;
        let outline = offset_outline(rect, distance, max_inset);
        if outline.len() < 3 {
            continue;
        }
        let mut points = Vec::with_capacity(angles.len());
        for angle in &angles {
            let dir = (angle.cos(), angle.sin());
            let hit = ray_outline_distance(&outline, center, dir).unwrap_or(0.0);
            points.push((center.0 + dir.0 * hit, center.1 + dir.1 * hit));
        }
        rings.push((distance, points));
    }
    if rings.len() < 2 {
        return solid_rect(rect, color);
    }

    let mut out = Vec::new();
    let samples = angles.len();

    // Interior fan: every point of ring 0 sits on the same iso-distance, so
    // the whole fan carries one alpha. When the blur is wider than the rect
    // this is still below 1, matching the SDF centre.
    let inner_color = if style == crate::scene::MaskStyle::Solid {
        color
    } else {
        shade_styled(color, rings[0].0, blur, style)
    };
    for i in 0..samples {
        let a = rings[0].1[i];
        let b = rings[0].1[(i + 1) % samples];
        push_tri(
            &mut out,
            center,
            inner_color,
            a,
            inner_color,
            b,
            inner_color,
        );
    }

    for pair in rings.windows(2) {
        let (d0, ref ring0) = pair[0];
        let (d1, ref ring1) = pair[1];
        let c0 = shade_styled(color, d0, blur, style);
        let c1 = shade_styled(color, d1, blur, style);
        for i in 0..samples {
            let j = (i + 1) % samples;
            let p00 = ring0[i];
            let p01 = ring0[j];
            let p10 = ring1[i];
            let p11 = ring1[j];
            // Two triangles; winding is irrelevant (both GPU pipelines
            // disable face culling).
            push_tri(&mut out, p00, c0, p10, c1, p11, c1);
            push_tri(&mut out, p00, c0, p11, c1, p01, c0);
        }
    }
    out
}

/// Raven's coverage curve with Pad-like clamping: 1 at/below `-blur`, 0.5 on
/// the edge, 0 at/above `+blur`.
fn coverage(distance: f32, blur: f32) -> f32 {
    let x = ((distance + blur) / (2.0 * blur)).clamp(0.0, 1.0);
    1.0 - x * x * (3.0 - 2.0 * x)
}

fn shade_styled(color: Color, distance: f32, blur: f32, style: crate::scene::MaskStyle) -> Color {
    Color::rgba(
        color.r,
        color.g,
        color.b,
        color.a * styled_coverage(distance, blur, style),
    )
}

/// Style-adjusted coverage (F-067): Normal is the Raven smoothstep;
/// Outer clamps the interior to 1 (no inside fade); Inner clamps
/// the exterior to 0; Solid keeps the interior plateau at 1 even
/// when the blur field would fade the center (the mesh's innermost
/// ring handles the plateau via the style-aware inner distance).
pub fn styled_coverage(distance: f32, blur: f32, style: crate::scene::MaskStyle) -> f32 {
    use crate::scene::MaskStyle;
    if !blur.is_finite() || blur <= 0.0 || !distance.is_finite() {
        let hard = if distance <= 0.0 { 1.0 } else { 0.0 };
        return match style {
            MaskStyle::Outer if distance < 0.0 => 1.0,
            MaskStyle::Inner if distance > 0.0 => 0.0,
            _ => hard,
        };
    }
    let c = coverage(distance, blur);
    match style {
        // B8#5: Solid holds the interior plateau at full alpha for
        // every inside distance (like Outer), so the innermost ring
        // band matches the full-alpha interior fan instead of
        // stepping down to the Normal coverage at the ring boundary.
        MaskStyle::Solid => {
            if distance < 0.0 {
                1.0
            } else {
                c
            }
        }
        MaskStyle::Normal => c,
        MaskStyle::Outer => {
            if distance < 0.0 {
                1.0
            } else {
                c
            }
        }
        MaskStyle::Inner => {
            if distance > 0.0 {
                0.0
            } else {
                c
            }
        }
    }
}

/// Iso-contour of the box SDF at signed `distance`.
///
/// Outside (`distance > 0`) the offset of a sharp rectangle is a rounded
/// rectangle with corner radius equal to the distance. Inside it is a sharp
/// inset rectangle, clamped at `max_inset` where the inset would collapse.
fn offset_outline(rect: Rect, distance: f32, max_inset: f32) -> Vec<(f32, f32)> {
    // B8#6: every positive distance uses the true rounded offset
    // (corner radius = distance); the old 0.5 threshold popped the
    // corner radius from sharp to 0.5 in one ring step.
    if distance > 0.0 {
        let grown = Rect::new(
            rect.x - distance,
            rect.y - distance,
            rect.width + 2.0 * distance,
            rect.height + 2.0 * distance,
        );
        return rounded_rect_outline(grown, [distance; 4]);
    }
    let inset = distance.max(-max_inset);
    let r = Rect::new(
        rect.x - inset,
        rect.y - inset,
        rect.width + 2.0 * inset,
        rect.height + 2.0 * inset,
    );
    vec![
        (r.x, r.y),
        (r.x + r.width, r.y),
        (r.x + r.width, r.y + r.height),
        (r.x, r.y + r.height),
    ]
}

fn solid_rect(rect: Rect, color: Color) -> Vec<ShadowVertex> {
    let (x0, y0) = (rect.x, rect.y);
    let (x1, y1) = (rect.x + rect.width, rect.y + rect.height);
    let mut out = Vec::with_capacity(6);
    for (x, y) in [(x0, y0), (x1, y0), (x1, y1), (x0, y0), (x1, y1), (x0, y1)] {
        out.push(ShadowVertex { x, y, color });
    }
    out
}

#[allow(clippy::too_many_arguments)]
fn push_tri(
    out: &mut Vec<ShadowVertex>,
    a: (f32, f32),
    ca: Color,
    b: (f32, f32),
    cb: Color,
    c: (f32, f32),
    cc: Color,
) {
    out.push(ShadowVertex {
        x: a.0,
        y: a.1,
        color: ca,
    });
    out.push(ShadowVertex {
        x: b.0,
        y: b.1,
        color: cb,
    });
    out.push(ShadowVertex {
        x: c.0,
        y: c.1,
        color: cc,
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn red() -> Color {
        Color::rgba(1.0, 0.0, 0.0, 1.0)
    }

    #[test]
    fn test_shadow_mesh_feather_profile() {
        let mesh = shadow_mesh(Rect::new(0.0, 0.0, 100.0, 60.0), red(), 8.0);
        assert!(!mesh.is_empty());

        // Edge midpoint coverage is the smoothstep midpoint: 50%.
        let edge = mesh
            .iter()
            .filter(|v| (v.x - 100.0).abs() < 0.01 && (v.y - 30.0).abs() < 1.0)
            .map(|v| v.color.a)
            .fold(0.0f32, f32::max);
        assert!(
            (edge - 0.5).abs() < 0.04,
            "edge alpha {edge} should be ~0.5"
        );

        // The centre stays fully covered.
        assert!(mesh.iter().any(|v| v.x > 40.0
            && v.x < 60.0
            && v.y > 25.0
            && v.y < 35.0
            && v.color.a > 0.99));

        // Nothing survives beyond the blur radius.
        assert!(
            !mesh
                .iter()
                .any(|v| v.x > 108.01 || v.x < -8.01 || v.y > 68.01 || v.y < -8.01),
            "feather must not exceed rect + blur"
        );
        // The outermost ring is transparent.
        assert!(mesh
            .iter()
            .any(|v| (v.x - 108.0).abs() < 0.05 && v.color.a < 1e-4));
    }

    #[test]
    fn test_shadow_mesh_zero_blur_is_solid_rect() {
        let mesh = shadow_mesh(Rect::new(10.0, 10.0, 40.0, 20.0), red(), 0.0);
        assert_eq!(mesh.len(), 6);
        assert!(mesh.iter().all(|v| v.color == red()));
        assert!(mesh.iter().all(|v| v.x >= 10.0 && v.x <= 50.0));
        assert!(mesh.iter().all(|v| v.y >= 10.0 && v.y <= 30.0));
    }

    #[test]
    fn test_shadow_mesh_blur_wider_than_rect_fades_center() {
        let mesh = shadow_mesh(Rect::new(0.0, 0.0, 20.0, 10.0), red(), 30.0);
        assert!(!mesh.is_empty());
        assert!(mesh.iter().all(|v| v.x.is_finite() && v.y.is_finite()));
        // Half the short side is 5 px from the edge: still feathering.
        let center_alpha = mesh
            .iter()
            .filter(|v| (v.x - 10.0).abs() < 0.01 && (v.y - 5.0).abs() < 0.01)
            .map(|v| v.color.a)
            .next()
            .expect("centre vertex");
        assert!(
            center_alpha > 0.4 && center_alpha < 0.7,
            "centre alpha {center_alpha} must stay mid-feather"
        );
    }

    #[test]
    fn test_shadow_mesh_styles() {
        // F-067: Inner zeroes outside coverage; Outer keeps the
        // interior at full alpha deep inside; Solid plateaus.
        let rect = Rect::new(0.0, 0.0, 40.0, 40.0);
        let color = Color::rgba(0.0, 0.0, 0.0, 1.0);
        let inner_mesh = shadow_mesh_styled(rect, color, 8.0, crate::scene::MaskStyle::Inner);
        let outer_ring_alpha = inner_mesh
            .iter()
            .filter(|v| v.x > 41.0 || v.y > 41.0 || v.x < -1.0 || v.y < -1.0)
            .map(|v| v.color.a)
            .fold(0.0f32, f32::max);
        assert_eq!(outer_ring_alpha, 0.0, "Inner must vanish outside");
        let outer_mesh = shadow_mesh_styled(rect, color, 8.0, crate::scene::MaskStyle::Outer);
        let center = outer_mesh
            .iter()
            .min_by(|a, b| (a.x - 20.0).abs().partial_cmp(&(b.x - 20.0).abs()).unwrap());
        assert!(
            center.is_some_and(|v| v.color.a > 0.99),
            "Outer interior stays opaque: {center:?}"
        );
        let solid_mesh = shadow_mesh_styled(rect, color, 30.0, crate::scene::MaskStyle::Solid);
        let c = solid_mesh
            .iter()
            .min_by(|a, b| (a.x - 20.0).abs().partial_cmp(&(b.x - 20.0).abs()).unwrap());
        assert!(c.is_some_and(|v| v.color.a > 0.99), "Solid plateau: {c:?}");
    }

    #[test]
    fn test_shadow_mesh_degenerate_inputs() {
        assert!(shadow_mesh(
            Rect::new(0.0, 0.0, 10.0, 10.0),
            Color::rgba(1.0, 0.0, 0.0, 0.0),
            8.0
        )
        .is_empty());
        assert!(shadow_mesh(Rect::new(0.0, 0.0, 0.0, 10.0), red(), 8.0).is_empty());
        assert!(shadow_mesh(Rect::new(0.0, 0.0, 10.0, 10.0), red(), f32::NAN).len() == 6);
    }

    /// #25: non-finite geometry or any non-finite RGB channel must be
    /// rejected before tessellation so no ShadowVertex carries NaN/Inf.
    #[test]
    fn shadow_mesh_rejects_non_finite_rect_and_color() {
        let cases = [
            (Rect::new(f32::NAN, 0.0, 10.0, 10.0), red(), 0.0),
            (Rect::new(0.0, f32::INFINITY, 10.0, 10.0), red(), 0.0),
            (Rect::new(0.0, 0.0, f32::NAN, 10.0), red(), 8.0),
            (Rect::new(0.0, 0.0, 10.0, f32::INFINITY), red(), 8.0),
            // x + width overflows to +inf even though each field is finite.
            (Rect::new(f32::MAX, 0.0, f32::MAX, 10.0), red(), 8.0),
            (
                Rect::new(0.0, 0.0, 10.0, 10.0),
                Color::rgba(f32::NAN, 0.0, 0.0, 1.0),
                0.0,
            ),
            (
                Rect::new(0.0, 0.0, 10.0, 10.0),
                Color::rgba(1.0, f32::INFINITY, 0.0, 1.0),
                8.0,
            ),
            (
                Rect::new(0.0, 0.0, 10.0, 10.0),
                Color::rgba(1.0, 0.0, f32::NAN, 1.0),
                8.0,
            ),
        ];
        for (rect, color, blur) in cases {
            for style in [
                crate::scene::MaskStyle::Normal,
                crate::scene::MaskStyle::Outer,
                crate::scene::MaskStyle::Inner,
                crate::scene::MaskStyle::Solid,
            ] {
                assert!(
                    shadow_mesh_styled(rect, color, blur, style).is_empty(),
                    "invalid shadow {rect:?} {color:?} blur={blur} style={style:?}"
                );
            }
        }
        // styled_coverage must not propagate NaN blur/distance.
        for style in [
            crate::scene::MaskStyle::Normal,
            crate::scene::MaskStyle::Outer,
            crate::scene::MaskStyle::Inner,
            crate::scene::MaskStyle::Solid,
        ] {
            assert!(styled_coverage(-2.0, f32::NAN, style).is_finite());
            assert!(styled_coverage(f32::NAN, 4.0, style).is_finite());
            assert!(styled_coverage(2.0, f32::INFINITY, style).is_finite());
        }
    }
}
