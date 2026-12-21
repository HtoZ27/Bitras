use tiny_skia as sk;

use bitras_core::color::{Color, Gradient, GradientSpread};
use bitras_core::geometry::Rect;

use crate::{MaskTile, MaskTileKey, SoftwareBackend, MAX_MASK_TILE_BYTES, MAX_TEMPLATE_PATHS};

pub(crate) fn build_rounded_rect_path(rect: sk::Rect, radii: [f32; 4]) -> Option<sk::Path> {
    // Clamp all radii to non-negative before applying half-size limit
    let tl = radii[0]
        .max(0.0)
        .min(rect.width() * 0.5)
        .min(rect.height() * 0.5);
    let tr = radii[1]
        .max(0.0)
        .min(rect.width() * 0.5)
        .min(rect.height() * 0.5);
    let br = radii[2]
        .max(0.0)
        .min(rect.width() * 0.5)
        .min(rect.height() * 0.5);
    let bl = radii[3]
        .max(0.0)
        .min(rect.width() * 0.5)
        .min(rect.height() * 0.5);

    if tl <= 0.0 && tr <= 0.0 && br <= 0.0 && bl <= 0.0 {
        return Some(sk::PathBuilder::from_rect(rect));
    }

    let l = rect.left();
    let t = rect.top();
    let r = rect.right();
    let b = rect.bottom();

    let mut pb = sk::PathBuilder::new();
    pb.move_to(l + tl, t);
    pb.line_to(r - tr, t);
    pb.quad_to(r, t, r, t + tr);
    pb.line_to(r, b - br);
    pb.quad_to(r, b, r - br, b);
    pb.line_to(l + bl, b);
    pb.quad_to(l, b, l, b - bl);
    pb.line_to(l, t + tl);
    pb.quad_to(l, t, l + tl, t);
    pb.close();
    pb.finish()
}

/// Map the core spread mode onto tiny-skia's (F-020). Sweep gradients
/// report `Pad` here: their angle domain is inherently periodic.
fn sk_spread(spread: GradientSpread) -> sk::SpreadMode {
    match spread {
        // tiny-skia has no Decal: paint Pad and let the analytical
        // sampler cut the domain (see fill_gradient_impl).
        GradientSpread::Pad | GradientSpread::Decal => sk::SpreadMode::Pad,
        GradientSpread::Repeat => sk::SpreadMode::Repeat,
        GradientSpread::Reflect => sk::SpreadMode::Reflect,
    }
}

/// True when adjacent stops differ in alpha beyond float noise
/// (F-059): tiny-skia interpolates straight RGBA, the core sampler
/// interpolates premultiplied -- those paths diverge exactly when
/// stop alphas vary, so such gradients take the analytical route.
fn stops_have_varying_alpha(gradient: &Gradient) -> bool {
    let stops = gradient.stops();
    stops
        .windows(2)
        .any(|w| (w[0].color.a - w[1].color.a).abs() > 1e-6)
}

/// Build a tiny-skia shader for a core gradient in local paint coordinates.
///
/// Callers may transform the shader by passing a non-identity transform to
/// `fill_path`; tiny-skia applies it to the shader as well as the path.
/// F-238: shift a gradient's anchor points by `(dx, dy)` (stops
/// unchanged) for origin-local sampling on band/sized surfaces.
fn translate_gradient(g: &Gradient, dx: f32, dy: f32) -> Gradient {
    let mut g = g.clone();
    match &mut g {
        Gradient::Linear(l) => {
            l.start = (l.start.0 + dx, l.start.1 + dy);
            l.end = (l.end.0 + dx, l.end.1 + dy);
        }
        Gradient::Radial(r) => {
            r.center = (r.center.0 + dx, r.center.1 + dy);
            if r.focal_radius != 0.0 {
                r.focal_center = (r.focal_center.0 + dx, r.focal_center.1 + dy);
            }
        }
        Gradient::Sweep(sw) => {
            sw.center = (sw.center.0 + dx, sw.center.1 + dy);
        }
    }
    g
}

/// Column-major 4x4 product `a * b` (b applied first), mirroring
/// the software backend's transform-stack composition.
fn compose_mat4(a: &[f32; 16], b: &[f32; 16]) -> [f32; 16] {
    let mut out = [0.0f32; 16];
    for col in 0..4 {
        for row in 0..4 {
            let mut sum = 0.0;
            for k in 0..4 {
                sum += a[k * 4 + row] * b[col * 4 + k];
            }
            out[col * 4 + row] = sum;
        }
    }
    out
}

fn build_skia_shader(gradient: &Gradient) -> Option<sk::Shader<'_>> {
    let stops: Vec<sk::GradientStop> = gradient
        .stops()
        .iter()
        .map(|s| {
            let (r, g, b, a) = s.color.to_rgba8();
            sk::GradientStop::new(s.offset, sk::Color::from_rgba8(r, g, b, a))
        })
        .collect();
    if stops.is_empty() {
        return None;
    }
    match gradient {
        Gradient::Linear(lg) => sk::LinearGradient::new(
            sk::Point::from_xy(lg.start.0, lg.start.1),
            sk::Point::from_xy(lg.end.0, lg.end.1),
            stops,
            sk_spread(lg.spread),
            sk::Transform::identity(),
        )
        .map(|s| s as sk::Shader),
        Gradient::Radial(rg) => {
            // tiny-skia 0.12: two-point conical takes the true start
            // circle (focal point / radius); concentric gradients pass
            // (center, 0.0), preserving the single-radius radial.
            let (start, start_radius) = if rg.focal_radius > 0.0 {
                (rg.focal_center, rg.focal_radius)
            } else {
                (rg.center, 0.0)
            };
            sk::RadialGradient::new(
                sk::Point::from_xy(start.0, start.1),
                start_radius,
                sk::Point::from_xy(rg.center.0, rg.center.1),
                rg.radius,
                stops,
                sk_spread(rg.spread),
                sk::Transform::identity(),
            )
            .map(|s| s as sk::Shader)
        }
        Gradient::Sweep(sg) => {
            // Match vello's degenerate handling exactly: invalid angles are
            // transparent, and a non-positive/sub-epsilon arc paints the
            // first stop. (tiny-skia would return `None` for a reversed arc
            // and has a two-colour hard-stop fallback for a zero-width one.)
            if !sg.center.0.is_finite()
                || !sg.center.1.is_finite()
                || !sg.start_angle.is_finite()
                || !sg.end_angle.is_finite()
            {
                return None;
            }
            if stops.len() == 1
                || sg.end_angle - sg.start_angle <= bitras_core::gradient::MIN_SWEEP_ARC
            {
                let (r, g, b, a) = gradient.stops()[0].color.to_rgba8();
                return Some(sk::Shader::SolidColor(sk::Color::from_rgba8(r, g, b, a)));
            }
            // tiny-skia measures angles in degrees and applies the same
            // unwrapped `(angle - start) / (end - start)` formula as core,
            // so the radians-to-degrees conversion is exact in behaviour.
            sk::SweepGradient::new(
                sk::Point::from_xy(sg.center.0, sg.center.1),
                sg.start_angle.to_degrees(),
                sg.end_angle.to_degrees(),
                stops,
                sk::SpreadMode::Pad,
                sk::Transform::identity(),
            )
            .map(|s| s as sk::Shader)
        }
    }
}

mod rects;
mod tiles;

#[cfg(test)]
mod tests {
    use super::super::*;
    use crate::gradient::build_rounded_rect_path;
    use bitras_core::backend::RenderBackend as _;
    use bitras_core::color::Color;
    use bitras_core::geometry::Rect;

    #[test]
    fn partial_blend_simd_matches_scalar() {
        let mut state = 0x9e37_79b9_7f4a_7c15u64;
        let mut next = || {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            state
        };
        for n in 0..64usize {
            let len = n * 4;
            let mut src = vec![0u8; len];
            let mut fast = vec![0u8; len];
            for i in 0..len {
                src[i] = (next() & 0xFF) as u8;
                fast[i] = (next() & 0xFF) as u8;
            }
            let mut reference = fast.clone();
            SoftwareBackend::blend_partial_scalar(&mut reference, &src);
            SoftwareBackend::blend_partial_row(&mut fast, &src);
            assert_eq!(fast, reference, "partial row length {} pixels", n);
        }
    }

    #[test]
    fn template_reuses_single_path_per_geometry() {
        let mut backend = SoftwareBackend::new(64, 64).unwrap();
        let radii = [6.0; 4];
        let color = Color::rgba(1.0, 1.0, 1.0, 1.0);
        let key = {
            let r = sk::Rect::from_xywh(0.0, 0.0, 58.0, 52.0).unwrap();
            SoftwareBackend::rounded_rect_key(r, radii)
        };
        backend.fill_rect_impl(Rect::new(0.0, 0.0, 58.0, 52.0), color, radii);
        let a_ptr = backend.template_paths.get(&key).expect("built") as *const sk::Path as usize;
        backend.fill_rect_impl(Rect::new(3.0, 4.0, 58.0, 52.0), color, radii);
        let b_ptr = backend.template_paths.get(&key).expect("reused") as *const sk::Path as usize;
        assert_eq!(a_ptr, b_ptr, "same geometry never rebuilds the template");
        assert_eq!(
            backend.template_paths.len(),
            1,
            "one template for one geometry"
        );

        // Different geometry gets its own template.
        backend.fill_rect_impl(Rect::new(0.0, 0.0, 40.0, 40.0), color, radii);
        assert_eq!(backend.template_paths.len(), 2);
    }

    #[test]
    fn translated_fill_matches_direct_build() {
        // Rasterizing the origin template with a translate transform must be
        // pixel-identical to building the path at the target offset directly.
        let (x, y) = (31.0f32, 17.0f32);
        let radii = [6.0; 4];
        let color = Color::rgba(0.0, 0.7, 0.2, 1.0);

        let mut via_template = SoftwareBackend::new(120, 80).unwrap();
        via_template.begin_frame();
        via_template.fill_rect_impl(Rect::new(x, y, 58.0, 52.0), color, radii);
        via_template.end_frame();

        let mut direct = SoftwareBackend::new(120, 80).unwrap();
        direct.begin_frame();
        let rect_sk = sk::Rect::from_xywh(x, y, 58.0, 52.0).unwrap();
        let path = build_rounded_rect_path(rect_sk, radii).unwrap();
        let (r, g, b, a) = color.to_rgba8();
        let mut paint = sk::Paint::default();
        paint.set_color(sk::Color::from_rgba8(r, g, b, a));
        paint.anti_alias = true;
        direct.pixmap.fill_path(
            &path,
            &paint,
            sk::FillRule::Winding,
            sk::Transform::identity(),
            None,
        );
        direct.end_frame();

        assert_eq!(
            via_template.pixmap.data(),
            direct.pixmap.data(),
            "template+translate must be pixel-identical to direct build"
        );
    }

    #[test]
    fn template_path_limit_resets_instead_of_growing() {
        let mut backend = SoftwareBackend::new(64, 64).unwrap();
        for i in 0..(MAX_TEMPLATE_PATHS + 16) {
            let w = (i % 40 + 10) as f32;
            backend.fill_rect_impl(
                Rect::new(0.0, 0.0, w, w),
                Color::rgba(1.0, 1.0, 1.0, 1.0),
                [4.0; 4],
            );
        }
        assert!(
            backend.template_paths.len() <= MAX_TEMPLATE_PATHS,
            "template cache stays bounded"
        );
    }

    #[test]
    fn mask_tile_blit_matches_fill_path() {
        // The Mask-Tile fast-path (origin tile + blit at integral position, no
        // clip) must be byte-identical to the plain fill_path+translate path.
        let (x, y) = (8.0f32, 8.0f32); // OSK-style integral position
        let radii = [6.0; 4];
        let color = Color::rgba(41.0 / 255.0, 43.0 / 255.0, 51.0 / 255.0, 1.0);

        let mut via_tile = SoftwareBackend::new(120, 80).unwrap();
        via_tile.begin_frame();
        via_tile.fill_rect_impl(Rect::new(x, y, 58.0, 52.0), color, radii);
        via_tile.end_frame();
        // A second identical draw must reuse the same tile (cache populated once).
        assert_eq!(
            via_tile.mask_tiles.len(),
            1,
            "one tile per fill geometry+color"
        );

        let mut direct = SoftwareBackend::new(120, 80).unwrap();
        direct.begin_frame();
        let rect_sk = sk::Rect::from_xywh(x, y, 58.0, 52.0).unwrap();
        let path = build_rounded_rect_path(rect_sk, radii).unwrap();
        let (r, g, b, a) = color.to_rgba8();
        let mut paint = sk::Paint::default();
        paint.set_color(sk::Color::from_rgba8(r, g, b, a));
        paint.anti_alias = true;
        direct.pixmap.fill_path(
            &path,
            &paint,
            sk::FillRule::Winding,
            sk::Transform::identity(),
            None,
        );
        direct.end_frame();

        assert_eq!(
            via_tile.pixmap.data(),
            direct.pixmap.data(),
            "cached tile blit must be byte-identical to fill_path"
        );
    }

    #[test]
    fn mask_tile_stroke_matches_stroke_path() {
        // Stroke tiles must also be byte-identical to the plain stroke_path path.
        let (x, y) = (8.0f32, 8.0f32);
        let radii = [6.0; 4];
        let width = 1.0f32;
        let color = Color::rgba(26.0 / 255.0, 26.0 / 255.0, 31.0 / 255.0, 1.0);

        let mut via_tile = SoftwareBackend::new(120, 80).unwrap();
        via_tile.begin_frame();
        via_tile.stroke_rect_impl(Rect::new(x, y, 58.0, 52.0), color, width, radii);
        via_tile.end_frame();
        assert_eq!(
            via_tile.mask_tiles.len(),
            1,
            "one tile per stroke geometry+color"
        );

        let mut direct = SoftwareBackend::new(120, 80).unwrap();
        direct.begin_frame();
        let rect_sk = sk::Rect::from_xywh(x, y, 58.0, 52.0).unwrap();
        let path = build_rounded_rect_path(rect_sk, radii).unwrap();
        let (r, g, b, a) = color.to_rgba8();
        let mut paint = sk::Paint::default();
        paint.set_color(sk::Color::from_rgba8(r, g, b, a));
        paint.anti_alias = true;
        let stroke = sk::Stroke {
            width,
            ..Default::default()
        };
        direct
            .pixmap
            .stroke_path(&path, &paint, &stroke, sk::Transform::identity(), None);
        direct.end_frame();

        assert_eq!(
            via_tile.pixmap.data(),
            direct.pixmap.data(),
            "cached stroke-tile blit must be byte-identical to stroke_path"
        );
    }

    #[test]
    fn mask_tile_falls_back_for_fractional_position() {
        // Fractional positions must NOT use the tile (blit would truncate);
        // the fallback path produces the correctly-placed pixels.
        let radii = [6.0; 4];
        let color = Color::rgba(0.0, 0.7, 0.2, 1.0);

        let mut backend = SoftwareBackend::new(120, 80).unwrap();
        backend.begin_frame();
        backend.fill_rect_impl(Rect::new(8.5, 8.0, 58.0, 52.0), color, radii);
        backend.end_frame();
        assert_eq!(
            backend.mask_tiles.len(),
            0,
            "fractional x must fall back to the path path (no tile)"
        );

        // Compare against a directly-built equivalent.
        let mut direct = SoftwareBackend::new(120, 80).unwrap();
        direct.begin_frame();
        let rect_sk = sk::Rect::from_xywh(8.5, 8.0, 58.0, 52.0).unwrap();
        let path = build_rounded_rect_path(rect_sk, radii).unwrap();
        let (r, g, b, a) = color.to_rgba8();
        let mut paint = sk::Paint::default();
        paint.set_color(sk::Color::from_rgba8(r, g, b, a));
        paint.anti_alias = true;
        direct.pixmap.fill_path(
            &path,
            &paint,
            sk::FillRule::Winding,
            sk::Transform::identity(),
            None,
        );
        direct.end_frame();

        assert_eq!(
            backend.pixmap.data(),
            direct.pixmap.data(),
            "fallback path must match direct build for fractional position"
        );
    }

    #[test]
    fn mask_tile_budget_stays_bounded() {
        // The byte budget caps RAM; exceeding it evicts instead of growing.
        let mut backend = SoftwareBackend::new(64, 64).unwrap();
        let mut distinct = 0;
        while backend.mask_tile_bytes < MAX_MASK_TILE_BYTES && distinct < 2000 {
            let w = (distinct % 40 + 10) as f32;
            let c = distinct as f32 / 32.0 % 1.0;
            backend.fill_rect_impl(
                Rect::new(0.0, 0.0, w, w),
                Color::rgba(c, 0.2, 0.3, 1.0),
                [4.0; 4],
            );
            distinct += 1;
        }
        assert!(
            backend.mask_tile_bytes <= MAX_MASK_TILE_BYTES,
            "mask tile budget must stay bounded, got {}",
            backend.mask_tile_bytes
        );
    }

    #[test]
    fn solid_color_key_is_exhaustive_over_shader_variants() {
        // `solid_color_key` must classify every tiny-skia `Shader` variant.
        // The match has no wildcard, so an upstream variant addition is a
        // compile error; this test exercises the current five variants.
        let mut paint = sk::Paint::default();
        paint.set_color(sk::Color::from_rgba8(10, 20, 30, 40));
        assert_eq!(
            SoftwareBackend::solid_color_key(&paint),
            Some(0x0A14_1E28),
            "solid colors are tile-keyed by packed RGBA"
        );

        let stops = vec![
            sk::GradientStop::new(0.0, sk::Color::from_rgba8(255, 0, 0, 255)),
            sk::GradientStop::new(1.0, sk::Color::from_rgba8(0, 0, 255, 255)),
        ];
        paint.shader = sk::LinearGradient::new(
            sk::Point::from_xy(0.0, 0.0),
            sk::Point::from_xy(1.0, 0.0),
            stops.clone(),
            sk::SpreadMode::Pad,
            sk::Transform::identity(),
        )
        .expect("linear shader");
        assert!(SoftwareBackend::solid_color_key(&paint).is_none());

        paint.shader = sk::RadialGradient::new(
            sk::Point::from_xy(0.0, 0.0),
            0.0,
            sk::Point::from_xy(0.0, 0.0),
            1.0,
            stops.clone(),
            sk::SpreadMode::Pad,
            sk::Transform::identity(),
        )
        .expect("radial shader");
        assert!(SoftwareBackend::solid_color_key(&paint).is_none());

        paint.shader = sk::SweepGradient::new(
            sk::Point::from_xy(0.0, 0.0),
            0.0,
            360.0,
            stops,
            sk::SpreadMode::Pad,
            sk::Transform::identity(),
        )
        .expect("sweep shader");
        assert!(SoftwareBackend::solid_color_key(&paint).is_none());

        let pixmap = sk::Pixmap::new(2, 2).expect("pixmap");
        paint.shader = sk::Pattern::new(
            pixmap.as_ref(),
            sk::SpreadMode::Pad,
            sk::FilterQuality::Nearest,
            1.0,
            sk::Transform::identity(),
        );
        assert!(SoftwareBackend::solid_color_key(&paint).is_none());
    }

    #[test]
    fn gradient_fill_does_not_use_tiles() {
        // Gradient paints are position-dependent; they must take the path path.
        let mut backend = SoftwareBackend::new(64, 64).unwrap();
        backend.begin_frame();
        let gradient = bitras_core::color::Gradient::Linear(bitras_core::color::LinearGradient {
            spread: bitras_core::color::GradientSpread::Pad,
            interp: bitras_core::color::InterpSpace::Srgb,
            start: (0.0, 0.0),
            end: (64.0, 0.0),
            stops: vec![
                bitras_core::color::GradientStop {
                    offset: 0.0,
                    color: Color::rgba(1.0, 0.0, 0.0, 1.0),
                },
                bitras_core::color::GradientStop {
                    offset: 1.0,
                    color: Color::rgba(0.0, 0.0, 1.0, 1.0),
                },
            ],
            dither: false,
        });
        backend.execute(&[bitras_core::command::RenderCommand::FillGradient {
            rect: Rect::new(0.0, 0.0, 64.0, 64.0),
            gradient,
            border_radius: [5.0; 4],
        }]);
        backend.end_frame();
        assert_eq!(
            backend.mask_tiles.len(),
            0,
            "gradient fills must not populate the tile cache"
        );
    }
}
