//! Path conversion and fill/stroke rasterization for
//! `SoftwareBackend` (split from `lib.rs`, WP-19 pure move).

use super::*;

impl SoftwareBackend {
    /// Convert a [`Path2D`] to a tiny-skia [`sk::Path`].
    pub(super) fn path2d_to_sk(path: &Path2D) -> Option<sk::Path> {
        let mut pb = sk::PathBuilder::new();
        let mut cur = (0.0f32, 0.0f32);
        for cmd in &path.commands {
            match *cmd {
                PathCommand::MoveTo(x, y) => {
                    pb.move_to(x, y);
                    cur = (x, y);
                }
                PathCommand::LineTo(x, y) => {
                    pb.line_to(x, y);
                    cur = (x, y);
                }
                PathCommand::QuadTo(cx, cy, x, y) => {
                    pb.quad_to(cx, cy, x, y);
                    cur = (x, y);
                }
                PathCommand::CubicTo(c1x, c1y, c2x, c2y, x, y) => {
                    pb.cubic_to(c1x, c1y, c2x, c2y, x, y);
                    cur = (x, y);
                }
                // F-048: tiny-skia has no conic verb -- flatten by
                // exact rational evaluation (same 12 steps as the
                // GPU flatteners, so geometry matches everywhere).
                PathCommand::ConicTo(cx, cy, x, y, w) => {
                    for i in 1..=12 {
                        let t = i as f32 / 12.0;
                        let (px, py) =
                            bitras_core::geometry::conic_point(cur, (cx, cy), (x, y), w, t);
                        pb.line_to(px, py);
                    }
                    cur = (x, y);
                }
                PathCommand::Close => pb.close(),
            }
        }
        pb.finish()
    }

    /// Fill a path with a solid color.
    /// Rasterize `sk_path` under `rule` into `target` (F-063):
    /// forward rules fill directly; inverse rules fill a scratch
    /// mask with the base rule, invert it, and composite the paint
    /// through it (intersected with the active clip).
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn fill_path_rule(
        &mut self,
        sk_path: &sk::Path,
        paint: &sk::Paint,
        rule: ClipRule,
        transform: sk::Transform,
    ) {
        // F-238: compose the origin translation onto an identity
        // transform (device-space FillPath commands) for band/
        // sized-layer surfaces. Non-identity callers (SVG elements)
        // already carry the origin via the active transform stack
        // composed by draw_svg_impl -- composing again would shift
        // twice.
        let transform = if self.origin != (0, 0)
            && transform.sx == 1.0
            && transform.sy == 1.0
            && transform.kx == 0.0
            && transform.ky == 0.0
            && transform.tx == 0.0
            && transform.ty == 0.0
        {
            sk::Transform::from_translate(-(self.origin.0 as f32), -(self.origin.1 as f32))
                .pre_concat(transform)
        } else {
            transform
        };
        let base = match rule.base() {
            ClipRule::NonZero => sk::FillRule::Winding,
            ClipRule::EvenOdd => sk::FillRule::EvenOdd,
            _ => unreachable!(),
        };
        if !rule.is_inverse() {
            self.pixmap
                .fill_path(sk_path, paint, base, transform, self.clip_mask.as_ref());
            return;
        }
        let (w, h) = (self.pixmap.width(), self.pixmap.height());
        let Some(mut scratch) = sk::Mask::new(w, h) else {
            Self::warn_mask_alloc_failed(w, h);
            return;
        };
        scratch.fill_path(sk_path, base, true, transform);
        let sd = scratch.data_mut();
        for v in sd.iter_mut() {
            *v = 255 - *v;
        }
        // F-063: fill_path clips to the path geometry, so invert
        // alone never paints outside it -- paint through a frame
        // path (surface rect with the path as a hole is wrong for
        // even-odd overlaps; instead fill the full surface rect
        // through the inverted mask).
        let mut frame = sk::PathBuilder::new();
        let (fw, fh) = (self.pixmap.width() as f32, self.pixmap.height() as f32);
        frame.move_to(0.0, 0.0);
        frame.line_to(fw, 0.0);
        frame.line_to(fw, fh);
        frame.line_to(0.0, fh);
        frame.close();
        if let Some(frame_path) = frame.finish() {
            // Intersect with the active clip first (F-150 audit:
            // this branch previously returned before the clip
            // intersection below, so inverse fills bled outside
            // the active clip).
            if let Some(clip) = self.clip_mask.as_ref() {
                let cd = clip.data();
                for (sv, cv) in scratch.data_mut().iter_mut().zip(cd.iter()) {
                    *sv = Self::premultiply_u8(*sv, *cv);
                }
            }
            self.pixmap.fill_path(
                &frame_path,
                paint,
                sk::FillRule::Winding,
                sk::Transform::identity(),
                Some(&scratch),
            );
            return;
        }
        // F-063: respect the active clip by intersecting coverage.
        if let Some(clip) = self.clip_mask.as_ref() {
            let cd = clip.data();
            for (sv, cv) in scratch.data_mut().iter_mut().zip(cd.iter()) {
                *sv = Self::premultiply_u8(*sv, *cv);
            }
        }
        self.pixmap
            .fill_path(sk_path, paint, base, transform, Some(&scratch));
    }

    pub(crate) fn fill_path_impl(
        &mut self,
        path: &Path2D,
        color: bitras_core::color::Color,
        rule: ClipRule,
    ) {
        let Some(sk_path) = Self::path2d_to_sk(path) else {
            return;
        };
        let (r, g, b, a) = color.to_rgba8();
        let mut paint = sk::Paint::default();
        paint.set_color_rgba8(r, g, b, a);
        paint.anti_alias = true;
        let fill_rule = match rule.base() {
            ClipRule::NonZero => sk::FillRule::Winding,
            ClipRule::EvenOdd => sk::FillRule::EvenOdd,
            _ => unreachable!(),
        };
        let _ = fill_rule;
        // Honor a pushed transform like the GPU backends do for
        // direct command streams. The scene pipeline is unaffected:
        // the batcher pre-transforms path geometry and emits these
        // commands with an empty transform stack (identity here,
        // which keeps `fill_path_rule`'s band-origin compose).
        let transform = self
            .active_transform()
            .unwrap_or_else(sk::Transform::identity);
        self.fill_path_rule(&sk_path, &paint, rule, transform);
    }

    /// Stroke a path with a solid color, caps, joins and an optional dash
    /// pattern (tiny-skia native stroke).
    pub(crate) fn stroke_path_impl(
        &mut self,
        path: &Path2D,
        stroke: &bitras_core::scene::PathStroke,
    ) {
        // Honor a pushed transform like the GPU backends do for
        // direct command streams (the batcher pre-transforms scene
        // paths and emits with an empty stack, so this is identity
        // on the scene pipeline). The band-origin pre-shift only
        // applies to identity transforms, mirroring
        // `fill_path_rule`'s compose condition; a pushed transform
        // in a banded frame keeps device-space points.
        let transform = self
            .active_transform()
            .unwrap_or_else(sk::Transform::identity);
        let is_identity_transform = transform.sx == 1.0
            && transform.sy == 1.0
            && transform.kx == 0.0
            && transform.ky == 0.0
            && transform.tx == 0.0
            && transform.ty == 0.0;
        let owned_path;
        let path = if self.origin != (0, 0) && is_identity_transform {
            let mut p = path.clone();
            p.translate(-(self.origin.0 as f32), -(self.origin.1 as f32));
            owned_path = p;
            &owned_path
        } else {
            path
        };
        let (r, g, b, a) = stroke.color.to_rgba8();
        let mut paint = sk::Paint::default();
        paint.set_color_rgba8(r, g, b, a);
        paint.anti_alias = true;
        // F-047: tiny-skia strokes carry a single cap. Equal start/end
        // caps (the overwhelmingly common case) keep the native
        // stroker; differing caps take the shared mesh tessellator
        // and fill its triangles, matching the GPU backends exactly.
        if stroke.cap_start != stroke.cap_end {
            let triangles = bitras_core::tessellate::stroke_triangles(
                path,
                stroke.width,
                stroke.cap_start,
                stroke.cap_end,
                stroke.join,
                stroke.miter_limit,
                stroke.dash.as_ref(),
            );
            let mut builder = sk::PathBuilder::new();
            for tri in triangles.as_chunks::<3>().0.iter() {
                builder.move_to(tri[0][0], tri[0][1]);
                builder.line_to(tri[1][0], tri[1][1]);
                builder.line_to(tri[2][0], tri[2][1]);
                builder.close();
            }
            if let Some(mesh_path) = builder.finish() {
                self.pixmap.fill_path(
                    &mesh_path,
                    &paint,
                    sk::FillRule::Winding,
                    transform,
                    self.clip_mask.as_ref(),
                );
            }
            return;
        }
        let Some(sk_path) = Self::path2d_to_sk(path) else {
            return;
        };
        let sk_stroke = sk_stroke(
            stroke.width,
            stroke.cap_start,
            stroke.join,
            stroke.miter_limit,
            stroke.dash.as_ref(),
        );
        self.pixmap.stroke_path(
            &sk_path,
            &paint,
            &sk_stroke,
            transform,
            self.clip_mask.as_ref(),
        );
    }
}
