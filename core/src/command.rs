use std::sync::Arc;

use crate::color::{Color, Gradient};
use crate::geometry::{Path2D, Rect};
use crate::resources::handle::FontDescriptor;
use crate::resources::handle::ImageHandle;
use crate::scene::{
    BlendMode, ClipRule, ImageFilter, PathStroke, Shadow, TextAlign, TextDirection, TextSpan,
    TextWrap, VerticalAlign,
};
use crate::svg::SvgDocument;

/// Pattern/image text fill (F-103, audit #5 remainder): per-glyph
/// tint sampled from an image-store picture at each glyph center
/// (rect-local), mirroring `fill_gradient` semantics. Sampling is
/// nearest-texel via `image_store::sample_pattern` in every backend.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PatternTextFill {
    /// Image handle (index into the global store).
    pub handle: ImageHandle,
    /// Tiling beyond natural size.
    pub repeat: crate::scene::ImageRepeat,
    /// Destination units per source pixel (`Fill::Image` = 1.0).
    pub tile_scale: f32,
    /// Pattern affine (F-104): `[a, b, c, d, e, f]` mapping pattern
    /// space to rect-local space; glyph centers are inverse-mapped
    /// before sampling. `None` = identity.
    pub transform: Option<[f32; 6]>,
}

/// FNV-1a hash of one command's `Debug` rendering (F-212, eval
/// D-38): the shared glass-cache key stream hash, formerly copied
/// into the OpenGL/Vulkan/WebGPU backends. Debug formatting is
/// deliberate -- it covers every field of every variant (a
/// hand-written structural hash risks missing one and silently
/// colliding cache keys), and callers only hash frames that
/// contain glass/backdrop ops.
pub fn hash_render_command(h: u64, cmd: &RenderCommand) -> u64 {
    use std::fmt::Write as _;

    /// FNV-1a (64-bit) sink fed by `Debug` formatting without ever
    /// materializing the formatted `String`. The byte stream is
    /// identical to `format!("{cmd:?}")`, so hashes are unchanged.
    struct Fnv1aWriter(u64);

    impl std::fmt::Write for Fnv1aWriter {
        fn write_str(&mut self, s: &str) -> std::fmt::Result {
            for &b in s.as_bytes() {
                self.0 ^= u64::from(b);
                self.0 = self.0.wrapping_mul(0x100000001b3);
            }
            Ok(())
        }
    }

    let mut writer = Fnv1aWriter(h);
    let _ = write!(writer, "{cmd:?}");
    writer.0
}

/// A render command consumed by the software backend per frame.
#[derive(Debug, Clone, PartialEq)]
pub enum RenderCommand {
    /// Fill a solid-color rectangle, optionally with rounded corners.
    FillRect {
        /// Bounding rectangle.
        rect: Rect,
        /// Fill color.
        color: Color,
        /// Per-corner radii `[tl, tr, br, bl]`.
        border_radius: [f32; 4],
    },
    /// Fill a rectangle with a gradient, optionally with rounded corners.
    FillGradient {
        /// Bounding rectangle.
        rect: Rect,
        /// Gradient definition (linear, radial or sweep).
        gradient: Gradient,
        /// Per-corner radii `[tl, tr, br, bl]`.
        border_radius: [f32; 4],
    },
    /// Fill a rectangle whose local paint coordinates are mapped to the
    /// screen by a 4x4 node transform.
    ///
    /// `rect`, `gradient` and `border_radius` stay in *local* space; the
    /// transform is applied once by the backend. This is emitted for
    /// rotations/shears/perspective where an axis-aligned [`FillGradient`]
    /// would inflate the shape into its AABB and leave the ramp unrotated.
    FillGradientTransformed {
        /// Local (pre-transform) bounding rectangle.
        rect: Rect,
        /// Gradient definition in local coordinates.
        gradient: Gradient,
        /// Per-corner radii `[tl, tr, br, bl]` in local coordinates.
        border_radius: [f32; 4],
        /// Column-major 4x4 node transform (`x' = m * [x, y, 0, 1]`).
        transform: [f32; 16],
    },
    /// Stroke a rectangle border.
    StrokeRect {
        /// Bounding rectangle.
        rect: Rect,
        /// Stroke color.
        color: Color,
        /// Stroke width in pixels.
        width: f32,
        /// Per-corner radii `[tl, tr, br, bl]` (C8: previously dropped).
        border_radius: [f32; 4],
    },
    /// Draw a shaped text run.
    DrawTextRun {
        /// Text content.
        text: String,
        /// Layout rectangle.
        rect: Rect,
        /// Font descriptor.
        font: FontDescriptor,
        /// Font size in pixels.
        font_size: f32,
        /// Text color.
        color: Color,
        /// Horizontal alignment.
        horizontal_align: TextAlign,
        /// Vertical alignment.
        vertical_align: VerticalAlign,
        /// Base text direction.
        direction: TextDirection,
        /// Explicit line height in pixels (`None` -> `font_size * 1.2`).
        line_height: Option<f32>,
        /// Wrapping policy applied at the rect width.
        wrapping: TextWrap,
        /// Extra advance after each glyph in pixels (F-044).
        letter_spacing: f32,
        /// Single-line truncation mode (F-056).
        ellipsize: crate::scene::EllipsizeMode,
        /// Per-span fonts; empty -> single `font` run.
        spans: Vec<TextSpan>,
        /// Gradient fill (F-073): per-glyph tint sampled at glyph
        /// centers in rect-local coords; overrides `color`/span
        /// colors. `None` = solid colors.
        fill_gradient: Option<crate::color::Gradient>,
        /// SDF glyph rendering (F-084): distance-field glyphs on
        /// all backends.
        sdf: bool,
        /// Hinting policy (F-102): metrics snapping + swash raster
        /// hinting toggle, applied identically by every backend's
        /// shaping/rasterization.
        hinting: crate::scene::TextHinting,
        /// Pattern/image fill (F-103): per-glyph tint sampled from
        /// an image; overrides `fill_gradient` when both are set.
        pattern_fill: Option<PatternTextFill>,
    },
    /// Draw a text run along a path (`<textPath>`, F-131,
    /// audit #52 remainder): glyphs are placed by arc length
    /// (`start_offset` + layout advance) and rotated to the
    /// local tangent on every backend (F-134: all four
    /// implement per-glyph placement). `path` is in the same
    /// device space as `rect`; glyphs past the path end are
    /// skipped. Decorations/highlights have no path placement
    /// and are suppressed for on-path runs.
    DrawTextRunOnPath {
        /// Text content.
        text: String,
        /// Layout rectangle (anchor/clip reference).
        rect: Rect,
        /// Font descriptor.
        font: FontDescriptor,
        /// Font size in pixels.
        font_size: f32,
        /// Text color.
        color: Color,
        /// Resolved path in device coordinates.
        path: Path2D,
        /// Arc-length start offset in device pixels.
        start_offset: f32,
        /// `side="right"`: layout measured back from the path end,
        /// glyphs rotated 180 degrees (F-223, eval D-18).
        right_side: bool,
    },
    /// Draw a raster image.
    DrawImage {
        /// Destination rectangle.
        rect: Rect,
        /// Image handle index into the global store.
        handle: ImageHandle,
        /// Opacity multiplier in [0.0, 1.0].
        opacity: f32,
        /// Rotation in radians about the destination rect center
        /// (iced `Image::rotation`).
        rotation: f32,
        /// Sampling quality (iced `Image::filter_method`).
        filter: ImageFilter,
        /// UV subrect `[u0, v0, u1, v1]` of the source image
        /// (F-069; full `[0,0,1,1]` for ordinary draws). Reversed
        /// ranges (`u0 > u1`) mirror the sample (repeat-mirror tiles).
        uv_rect: [f32; 4],
    },
    /// Draw a drop shadow.
    ///
    /// `rect` is the shadow rectangle (offset already applied by the batcher).
    /// The shadow is rendered as a filled rectangle with the shadow's color,
    /// then blurred using a separable Gaussian blur kernel.
    DrawShadow {
        /// Source rectangle (before offset).
        rect: Rect,
        /// Shadow definition (color, offset, blur).
        shadow: Shadow,
    },
    /// Draw a frosted-glass surface: the backdrop behind the rect is blurred
    /// and tinted, then fresnel borders are drawn over the rounded corners.
    ///
    /// This command is a backdrop pass: it must be emitted before the content
    /// it sits behind (the batcher orders it accordingly).
    ///
    /// Declared limits (F-101): on OpenGL, a glass region of 4096px or
    /// more (including blur padding) falls back to a tint-only overlay
    /// with no backdrop blur. Other backends have no such cap.
    DrawGlass {
        /// Bounding rectangle.
        rect: Rect,
        /// Gaussian blur radius applied to the backdrop.
        blur_radius: f32,
        /// Color multiplied over the blurred backdrop.
        tint: Color,
        /// Per-corner radii `[tl, tr, br, bl]` for the fresnel border.
        border_radius: [f32; 4],
    },
    /// Draw a lit-glass surface: like [`RenderCommand::DrawGlass`], but
    /// the composite also evaluates the panel's fluence grid, glass
    /// optics (IOR/dispersion/frost/absorption/normal Fresnel), and a
    /// refraction offset derived from the SDF. `fluence` is packed
    /// into `fluence_grid` at the backend; `optics` carries the
    /// sanitized [`crate::lighting::GlassOptics`].
    ///
    /// Backends that cannot evaluate it yet must degrade to the
    /// legacy frosted composite (blur + tint + 0.35 rim), never skip
    /// the panel.
    DrawLitGlass {
        /// Bounding rectangle.
        rect: Rect,
        /// Gaussian blur radius applied to the backdrop.
        blur_radius: f32,
        /// Color multiplied over the blurred backdrop.
        tint: Color,
        /// Per-corner radii `[tl, tr, br, bl]`.
        border_radius: [f32; 4],
        /// Glass optics (sanitized at the batcher).
        optics: crate::lighting::GlassOptics,
        /// Incident-light fluence grid over the panel, if built.
        fluence_grid: Option<crate::lighting::FluenceGrid>,
        /// Sphere lights for the physical slab's GGX highlights
        /// (only consumed when `optics.physical`). Sanitized at the
        /// backend; empty = no highlights.
        glass_lights: Vec<crate::lighting::GlassLight>,
    },
    /// Filter the backdrop behind `rect` in place (F-064, audit #35:
    /// general backdrop-filter; the glass rect path is
    /// `DrawGlass`). No tint/fresnel: the filtered backdrop itself
    /// (identity-tinted blur) replaces the region.
    BackdropFilter {
        /// Bounding rectangle (the filtered region).
        rect: Rect,
        /// Kawase blur radius in pixels (0 = identity copy).
        blur_radius: f32,
        /// Per-corner radii `[tl, tr, br, bl]` shaping the region.
        border_radius: [f32; 4],
    },
    /// User WGSL fragment shader over `rect` (F-123, audit #43
    /// narrow reopening). The backend prepends its vertex stage
    /// and compiles the wrapped module (naga-validated). Contract:
    /// - entry `fs_main(@location(0) uv: vec2<f32>) ->
    ///   @location(0) vec4<f32>`, `uv` rect-local with (0,0) at
    ///   the rect's top-left, y down, range 0..1 inside the rect;
    /// - `@group(0) @binding(0) var<uniform> u:
    ///   array<vec4<f32>, 4>;` carries `uniforms` (16 floats);
    /// - output is premultiplied RGBA written with replace
    ///   blending (the shader owns any compositing).
    ///
    /// Software backend: documented skip (cannot execute WGSL).
    /// Modules that fail parse/validation also skip the draw.
    DrawCustomShader {
        /// Bounding rectangle in destination pixels.
        rect: Rect,
        /// User WGSL fragment source (see contract above).
        wgsl: std::sync::Arc<str>,
        /// Uniform floats for binding 0 (`u[0..4]` as vec4s).
        uniforms: [f32; 16],
    },
    /// Begin rendering into named surface `slot` (F-124): the
    /// previous target is saved and restored by [`PopSurface`];
    /// the surface starts transparent. Slots are a per-frame
    /// namespace owned by the emitter (graph nodes); backends
    /// pool the underlying textures/images lazily.
    PushSurface {
        /// Surface slot index.
        slot: u16,
    },
    /// End surface rendering begun by [`PushSurface`].
    PopSurface,
    /// Source-over blit of surface `slot` onto the current target
    /// (premultiplied, full-surface, clip-respecting).
    DrawSurface {
        /// Surface slot index.
        slot: u16,
    },
    /// Fill a path with a solid color.
    FillPath {
        /// The path geometry.
        path: Path2D,
        /// Fill color.
        color: Color,
        /// Clip rule for determining the path interior.
        rule: ClipRule,
    },
    /// Stroke a path.
    StrokePath {
        /// The path geometry.
        path: Path2D,
        /// Stroke style.
        stroke: PathStroke,
    },
    /// Render an SVG document.
    DrawSvg {
        /// Destination rectangle (SVG is scaled to fit).
        rect: Rect,
        /// The parsed SVG document (shared with the scene cache; D15).
        document: Arc<SvgDocument>,
        /// Rotation in radians about the destination center.
        rotation: f32,
    },
    /// Set a clip path for subsequent commands.
    ///
    /// Declared limits (F-101/F-134/F-160): OpenGL clips paths
    /// exactly at any nesting depth (one clip bit plus a winding
    /// field in the stencil buffer), with NonZero and EvenOdd holes
    /// both exact. Vulkan and WebGPU support up to 255 nested clip
    /// paths (one 8-bit stencil level each); deeper clips are ignored
    /// (each backend warns once) and the frame continues normally.
    /// The software backend intersects masks without a depth cap.
    SetClipPath {
        /// The clip path geometry.
        path: Path2D,
        /// Clip rule.
        rule: ClipRule,
        /// Combine with the active clip (F-065; default Intersect).
        op: crate::scene::ClipCombine,
    },
    /// Reset the clip path to the full surface.
    ResetClipPath,
    /// Begin an isolated layer (F-032, #33): subsequent commands render
    /// into a separate surface, composited over the target with
    /// `opacity` at the matching [`RenderCommand::PopLayer`]. Overlapping
    /// translucent content inside the layer composites against itself
    /// first, then the group alpha applies once -- unlike distributing
    /// the alpha into every child paint.
    ///
    /// Declared limits (F-101/F-120): Vulkan and WebGPU isolate up
    /// to 16 nested layers each (dynamic pool); deeper layers draw
    /// straight into the current target (no isolation; each backend
    /// warns once). OpenGL/software pools grow dynamically. On
    /// OpenGL, arithmetic
    /// blend, glass, and styled-shadow effects *inside* nested layers
    /// composite against the main framebuffer rather than the parent
    /// layer surface (F-096).
    PushLayer {
        /// Group opacity in [0.0, 1.0].
        opacity: f32,
        /// Composite blend mode at PopLayer (F-033).
        blend: BlendMode,
        /// Gaussian blur radius applied to the layer surface before
        /// compositing (F-035, feGaussianBlur). 0 = sharp.
        blur: f32,
        /// Composite translation in device pixels (F-036, feOffset).
        offset: [f32; 2],
        /// Morphology neighborhood filter applied to the layer
        /// surface before compositing (F-054, feMorphology).
        morphology: Option<crate::scene::Morphology>,
        /// Convolution kernel applied after morphology (F-055,
        /// feConvolveMatrix).
        convolve: Option<crate::scene::Convolve>,
        /// Turbulence noise replacing the layer surface (F-060,
        /// feTurbulence). Precedence in shader composites:
        /// turbulence > displacement > convolve > morphology.
        turbulence: Option<crate::scene::Turbulence>,
        /// Displacement resampling of the layer (F-060,
        /// feDisplacementMap), applied after morphology/convolve
        /// in software/GL sequential passes.
        displacement: Option<crate::scene::Displacement>,
        /// Alpha-heightmap lighting applied to the layer surface
        /// (F-076, feDiffuseLighting/feSpecularLighting).
        lighting: Option<crate::scene::Lighting>,
        /// Mask blur style (F-105): coverage style applied to the
        /// layer alpha after `blur` (Normal = plain blur).
        mask_style: crate::scene::MaskStyle,
        /// F-238 (eval D-31): device-space bounds of this layer's
        /// content, filled by the batcher's recording pass.
        /// `None` = full surface (backends may size isolated
        /// targets to the rect when present).
        rect: Option<Rect>,
    },
    /// Composite the innermost isolated layer over the target.
    PopLayer,
    /// Begin a mask surface (F-034, #34): subsequent commands render the
    /// mask content into a separate surface; the matching
    /// [`RenderCommand::PopMask`] stores it for the enclosing layer's
    /// composite. `alpha: false` multiplies by luminancexalpha;
    /// `alpha: true` (SVG `mask-type="alpha"`, F-052) multiplies by
    /// mask alpha only.
    PushMask {
        /// True for alpha masks, false for luminance masks.
        alpha: bool,
    },
    /// Finish the mask surface started by [`RenderCommand::PushMask`].
    PopMask,
    /// Push a transform matrix onto the backend's geometry stack (D5).
    ///
    /// Text, images and SVGs are laid out in local space and transformed at
    /// draw time so rotation/shear survives; all other geometry is baked by
    /// the batcher before this command is emitted.
    PushTransform {
        /// Column-major 4x4 matrix applied to subsequent text/image/SVG.
        matrix: [f32; 16],
    },
    /// Pop the most recent [`RenderCommand::PushTransform`].
    PopTransform,
}

/// Scale a whole command list from logical to physical pixels (HiDPI).
///
/// The iced scene is built in logical coordinates while the surface is
/// physical; scaling once at the compositor boundary keeps every backend
/// consistent (reference: iced_tiny_skia applies
/// `Transformation::scale(viewport.scale_factor())` at draw time).
/// No-op for non-positive, non-finite, or ~1.0 scales.
pub fn scale_commands(commands: &mut [RenderCommand], scale: f32) {
    if !scale.is_finite() || scale <= 0.0 || (scale - 1.0).abs() < f32::EPSILON {
        return;
    }
    for command in commands {
        command.scale(scale);
    }
}

mod build;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::color::{GradientStop, LinearGradient};
    use crate::geometry::PathCommand;

    #[test]
    fn test_fill_rect() {
        let cmd = RenderCommand::fill_rect(
            Rect::new(0.0, 0.0, 100.0, 100.0),
            Color::rgba(1.0, 0.0, 0.0, 1.0),
        );
        match cmd {
            RenderCommand::FillRect {
                rect,
                color,
                border_radius,
            } => {
                assert_eq!(rect, Rect::new(0.0, 0.0, 100.0, 100.0));
                assert_eq!(color, Color::rgba(1.0, 0.0, 0.0, 1.0));
                assert_eq!(border_radius, [0.0; 4]);
            }
            _ => panic!("expected FillRect"),
        }
    }

    #[test]
    fn test_fill_rect_rounded() {
        let cmd = RenderCommand::fill_rect_rounded(
            Rect::new(0.0, 0.0, 50.0, 50.0),
            Color::rgba(0.0, 1.0, 0.0, 1.0),
            [5.0, 10.0, 5.0, 10.0],
        );
        match cmd {
            RenderCommand::FillRect {
                rect,
                border_radius,
                ..
            } => {
                assert_eq!(rect.width, 50.0);
                assert_eq!(border_radius, [5.0, 10.0, 5.0, 10.0]);
            }
            _ => panic!("expected FillRect"),
        }
    }

    #[test]
    fn test_fill_gradient() {
        let gradient = Gradient::Linear(LinearGradient {
            spread: crate::color::GradientSpread::Pad,
            interp: crate::color::InterpSpace::Srgb,
            start: (0.0, 0.0),
            end: (100.0, 0.0),
            stops: vec![
                GradientStop {
                    offset: 0.0,
                    color: Color::rgba(0.0, 0.0, 0.0, 0.0),
                };
                2
            ],
            dither: false,
        });
        let cmd = RenderCommand::fill_gradient(Rect::new(0.0, 0.0, 100.0, 100.0), gradient);
        match cmd {
            RenderCommand::FillGradient { rect, .. } => {
                assert_eq!(rect, Rect::new(0.0, 0.0, 100.0, 100.0));
            }
            _ => panic!("expected FillGradient"),
        }
    }

    #[test]
    fn test_stroke_rect() {
        let cmd = RenderCommand::stroke_rect(
            Rect::new(5.0, 5.0, 90.0, 90.0),
            Color::rgba(0.0, 0.0, 1.0, 1.0),
            2.0,
        );
        match cmd {
            RenderCommand::StrokeRect {
                rect,
                color,
                width,
                border_radius,
            } => {
                assert_eq!(rect.x, 5.0);
                assert_eq!(width, 2.0);
                assert_eq!(color, Color::rgba(0.0, 0.0, 1.0, 1.0));
                assert_eq!(border_radius, [0.0; 4]);
            }
            _ => panic!("expected StrokeRect"),
        }
    }

    #[test]
    fn test_draw_text_run_letter_spacing_scales() {
        // F-044: letter-spacing is a pixel measure -- HiDPI command
        // scaling must scale it with the font size.
        let mut cmd = RenderCommand::draw_text_run(
            "Hi",
            Rect::new(0.0, 0.0, 100.0, 20.0),
            FontDescriptor::new("sans-serif", 400, 0),
            16.0,
            Color::rgba(0.0, 0.0, 0.0, 1.0),
            TextAlign::Left,
            VerticalAlign::Top,
            TextDirection::Ltr,
            None,
            crate::scene::TextWrap::None,
            2.0,
            crate::scene::EllipsizeMode::End,
            Vec::new(),
            Default::default(),
        );
        cmd.scale(2.0);
        match cmd {
            RenderCommand::DrawTextRun {
                font_size,
                letter_spacing,
                ..
            } => {
                assert_eq!(font_size, 32.0);
                assert_eq!(letter_spacing, 4.0);
            }
            _ => panic!("expected DrawTextRun"),
        }
    }

    #[test]
    fn test_draw_text_run() {
        let cmd = RenderCommand::draw_text_run(
            "Test",
            Rect::new(10.0, 10.0, 200.0, 50.0),
            FontDescriptor::new("sans-serif", 400, 0),
            16.0,
            Color::rgba(0.0, 0.0, 0.0, 1.0),
            TextAlign::Left,
            VerticalAlign::Top,
            TextDirection::Ltr,
            None,
            crate::scene::TextWrap::None,
            0.0,
            crate::scene::EllipsizeMode::Off,
            Vec::new(),
            Default::default(),
        );
        match cmd {
            RenderCommand::DrawTextRun {
                text,
                font_size,
                direction,
                ..
            } => {
                assert_eq!(text, "Test");
                assert_eq!(font_size, 16.0);
                assert_eq!(direction, TextDirection::Ltr);
            }
            _ => panic!("expected DrawTextRun"),
        }
    }

    #[test]
    fn test_draw_image() {
        use crate::resources::handle::ImageHandle;
        let cmd =
            RenderCommand::draw_image(Rect::new(0.0, 0.0, 100.0, 100.0), ImageHandle(42), 0.5);
        match cmd {
            RenderCommand::DrawImage {
                rect,
                handle,
                opacity,
                ..
            } => {
                assert_eq!(rect.width, 100.0);
                assert_eq!(handle.0, 42);
                assert_eq!(opacity, 0.5);
            }
            _ => panic!("expected DrawImage"),
        }
    }

    #[test]
    fn test_draw_shadow() {
        use crate::scene::Shadow;
        let cmd = RenderCommand::draw_shadow(
            Rect::new(5.0, 5.0, 50.0, 50.0),
            Shadow {
                color: Color::rgba(0.0, 0.0, 0.0, 0.5),
                blur_radius: 8.0,
                style: crate::scene::MaskStyle::Normal,
                offset: (3.0, 3.0),
            },
        );
        match cmd {
            RenderCommand::DrawShadow { rect, shadow } => {
                assert_eq!(rect.x, 5.0);
                assert_eq!(shadow.blur_radius, 8.0);
                assert_eq!(shadow.offset, (3.0, 3.0));
            }
            _ => panic!("expected DrawShadow"),
        }
    }

    /// The streaming `Fnv1aWriter` must produce byte-identical hashes
    /// to the previous `format!("{cmd:?}")` materialization for every
    /// command shape (glass-cache correctness depends on it).
    #[test]
    fn test_hash_render_command_matches_debug_format() {
        fn legacy_hash(mut h: u64, cmd: &RenderCommand) -> u64 {
            for &b in format!("{cmd:?}").as_bytes() {
                h ^= u64::from(b);
                h = h.wrapping_mul(0x100000001b3);
            }
            h
        }
        use crate::geometry::Path2D;
        let mut path = Path2D::new();
        path.move_to(1.0, 2.0);
        path.line_to(30.0, 40.0);
        let cmds = [
            RenderCommand::fill_rect(
                Rect::new(1.0, 2.0, 3.0, 4.0),
                Color::rgba(0.1, 0.2, 0.3, 0.4),
            ),
            RenderCommand::fill_path(
                path.clone(),
                Color::rgba(1.0, 0.0, 0.0, 1.0),
                crate::scene::ClipRule::NonZero,
            ),
            RenderCommand::draw_glass(
                Rect::new(0.0, 0.0, 10.0, 10.0),
                4.0,
                Color::rgba(0.5, 0.5, 0.5, 0.5),
                [2.0; 4],
            ),
        ];
        for cmd in &cmds {
            for seed in [0u64, 1, 0xdead_beef] {
                assert_eq!(
                    crate::command::hash_render_command(seed, cmd),
                    legacy_hash(seed, cmd)
                );
            }
        }
    }

    #[test]
    fn test_draw_glass() {
        let cmd = RenderCommand::draw_glass(
            Rect::new(0.0, 0.0, 100.0, 80.0),
            12.0,
            Color::rgba(0.545, 0.361, 0.965, 0.18),
            [16.0, 16.0, 16.0, 16.0],
        );
        match cmd {
            RenderCommand::DrawGlass {
                rect,
                blur_radius,
                tint,
                border_radius,
            } => {
                assert_eq!(rect, Rect::new(0.0, 0.0, 100.0, 80.0));
                assert_eq!(blur_radius, 12.0);
                assert_eq!(tint, Color::rgba(0.545, 0.361, 0.965, 0.18));
                assert_eq!(border_radius, [16.0; 4]);
            }
            _ => panic!("expected DrawGlass"),
        }
    }

    #[test]
    fn test_fill_path() {
        use crate::geometry::Path2D;
        use crate::scene::ClipRule;
        let mut path = Path2D::new();
        path.move_to(0.0, 0.0);
        path.line_to(100.0, 0.0);
        path.line_to(50.0, 100.0);
        path.close();
        let cmd =
            RenderCommand::fill_path(path, Color::rgba(1.0, 0.0, 0.0, 1.0), ClipRule::EvenOdd);
        match cmd {
            RenderCommand::FillPath { path, color, rule } => {
                assert_eq!(path.commands.len(), 4); // move + 2 lines + close
                assert_eq!(color, Color::rgba(1.0, 0.0, 0.0, 1.0));
                assert!(matches!(rule, ClipRule::EvenOdd));
            }
            _ => panic!("expected FillPath"),
        }
    }

    #[test]
    fn test_stroke_path() {
        use crate::geometry::Path2D;
        let mut path = Path2D::new();
        path.move_to(10.0, 10.0);
        path.line_to(90.0, 90.0);
        let cmd = RenderCommand::stroke_path(path, Color::rgba(0.0, 1.0, 0.0, 1.0), 2.5);
        match cmd {
            RenderCommand::StrokePath { path, stroke } => {
                assert_eq!(path.commands.len(), 2);
                assert_eq!(stroke.color, Color::rgba(0.0, 1.0, 0.0, 1.0));
                assert_eq!(stroke.width, 2.5);
                assert_eq!(stroke.cap_start, crate::geometry::StrokeCap::Butt);
                assert_eq!(stroke.cap_end, crate::geometry::StrokeCap::Butt);
                assert_eq!(stroke.join, crate::geometry::StrokeJoin::Miter);
                assert!(stroke.dash.is_none());
            }
            _ => panic!("expected StrokePath"),
        }
    }

    #[test]
    fn test_set_clip_path() {
        use crate::geometry::Path2D;
        use crate::scene::ClipRule;
        let mut path = Path2D::new();
        path.move_to(0.0, 0.0);
        path.line_to(50.0, 0.0);
        path.line_to(50.0, 50.0);
        path.close();
        let cmd = RenderCommand::set_clip_path(path, ClipRule::NonZero);
        match cmd {
            RenderCommand::SetClipPath { path, rule, .. } => {
                assert_eq!(path.commands.len(), 4);
                assert!(matches!(rule, ClipRule::NonZero));
            }
            _ => panic!("expected SetClipPath"),
        }
    }

    #[test]
    fn test_reset_clip_path() {
        let cmd = RenderCommand::reset_clip_path();
        assert!(matches!(cmd, RenderCommand::ResetClipPath));
    }

    #[test]
    fn test_draw_svg() {
        use crate::svg::SvgDocument;
        let svg_xml = r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 100 100"><rect x="10" y="10" width="80" height="80" fill="red"/></svg>"##;
        let doc = SvgDocument::parse(svg_xml).unwrap();
        let cmd = RenderCommand::draw_svg(Rect::new(0.0, 0.0, 100.0, 100.0), doc, 0.5);
        match cmd {
            RenderCommand::DrawSvg {
                rect,
                document,
                rotation,
            } => {
                assert_eq!(rect.width, 100.0);
                assert!(!document.elements.is_empty());
                assert_eq!(rotation, 0.5);
            }
            _ => panic!("expected DrawSvg"),
        }
    }

    // R3/G11: identical-frame damage skip relies on RenderCommand equality --
    // equal commands must compare equal, and any visual field change must
    // break equality (otherwise present() would skip a frame that changed).
    #[test]
    fn test_partial_eq_fingerprint_semantics() {
        use crate::scene::{TextAlign, TextDirection, VerticalAlign};
        let base = vec![
            RenderCommand::fill_rect_rounded(
                Rect::new(0.0, 0.0, 900.0, 320.0),
                Color::rgba(0.1, 0.1, 0.12, 1.0),
                [16.0, 16.0, 16.0, 16.0],
            ),
            RenderCommand::draw_text_run(
                "Q",
                Rect::new(20.0, 40.0, 60.0, 28.0),
                crate::resources::handle::FontDescriptor::new("sans-serif", 400, 0),
                24.0,
                Color::rgba(1.0, 1.0, 1.0, 1.0),
                TextAlign::Center,
                VerticalAlign::Center,
                TextDirection::Ltr,
                None,
                crate::scene::TextWrap::None,
                0.0,
                crate::scene::EllipsizeMode::Off,
                Vec::new(),
                Default::default(),
            ),
        ];
        assert_eq!(base, base.clone(), "identical build must compare equal");

        let mut moved = base.clone();
        if let RenderCommand::FillRect { rect, .. } = &mut moved[0] {
            rect.x += 1.0;
        }
        assert_ne!(base, moved, "geometry change must break equality");

        let mut recolored = base.clone();
        if let RenderCommand::FillRect { color, .. } = &mut recolored[0] {
            *color = Color::rgba(0.2, 0.2, 0.2, 1.0);
        }
        assert_ne!(base, recolored, "color change must break equality");

        let mut relabeled = base.clone();
        if let RenderCommand::DrawTextRun { text, .. } = &mut relabeled[1] {
            text.push('Q');
        }
        assert_ne!(base, relabeled, "label change must break equality");
    }

    #[test]
    fn scale_commands_logical_to_physical() {
        let mut path = Path2D::new();
        path.move_to(1.0, 2.0).line_to(3.0, 4.0);
        let mut cmds = vec![
            RenderCommand::fill_rect(
                Rect::new(10.0, 20.0, 30.0, 40.0),
                Color::rgba(0.0, 0.0, 0.0, 1.0),
            ),
            RenderCommand::DrawTextRun {
                text: "x".to_string(),
                rect: Rect::new(1.0, 2.0, 3.0, 4.0),
                font: FontDescriptor::new("sans-serif", 400, 0),
                font_size: 10.0,
                color: Color::rgba(0.0, 0.0, 0.0, 1.0),
                horizontal_align: TextAlign::Left,
                vertical_align: VerticalAlign::Top,
                direction: TextDirection::Auto,
                line_height: Some(12.0),
                wrapping: TextWrap::None,
                letter_spacing: 0.0,
                ellipsize: crate::scene::EllipsizeMode::Off,
                spans: Vec::new(),
                fill_gradient: None,
                sdf: false,
                hinting: crate::scene::TextHinting::Default,
                pattern_fill: Default::default(),
            },
            RenderCommand::SetClipPath {
                path,
                rule: ClipRule::NonZero,
                op: crate::scene::ClipCombine::Intersect,
            },
            RenderCommand::PushTransform { matrix: [1.0; 16] },
        ];
        scale_commands(&mut cmds, 2.0);

        match &cmds[0] {
            RenderCommand::FillRect { rect, .. } => {
                assert_eq!(*rect, Rect::new(20.0, 40.0, 60.0, 80.0));
            }
            other => panic!("expected FillRect, got {other:?}"),
        }
        match &cmds[1] {
            RenderCommand::DrawTextRun {
                rect,
                font_size,
                line_height,
                ..
            } => {
                assert_eq!(*rect, Rect::new(2.0, 4.0, 6.0, 8.0));
                assert_eq!(*font_size, 20.0);
                assert_eq!(*line_height, Some(24.0));
            }
            other => panic!("expected DrawTextRun, got {other:?}"),
        }
        match &cmds[2] {
            RenderCommand::SetClipPath { path, .. } => {
                assert_eq!(path.commands[0], PathCommand::MoveTo(2.0, 4.0));
                assert_eq!(path.commands[1], PathCommand::LineTo(6.0, 8.0));
            }
            other => panic!("expected SetClipPath, got {other:?}"),
        }
        match &cmds[3] {
            RenderCommand::PushTransform { matrix } => {
                // #7: conjugation S * M * S^-1. For an all-ones matrix:
                // rows 0/1 x cols 0/1 stay 1, rows 0/1 x cols 2/3 scale by
                // s, rows 2/3 x cols 0/1 divide by s, rest stay 1.
                assert_eq!(matrix[0], 1.0);
                assert_eq!(matrix[1], 1.0);
                assert_eq!(matrix[2], 0.5);
                assert_eq!(matrix[8], 2.0);
                assert_eq!(matrix[12], 2.0);
                assert_eq!(matrix[15], 1.0);
            }
            other => panic!("expected PushTransform, got {other:?}"),
        }
    }

    /// #7: scaling a rotated/projective PushTransform must produce
    /// `S * M * S^-1` so that applying the scaled matrix to pre-scaled
    /// geometry matches scaling the logical rendered result, not squaring it.
    #[test]
    fn scale_commands_conjugates_push_transform() {
        // 90 deg rotation about (10, 20) plus a mild projective row.
        let m = [
            0.0f32, 1.0, 0.0, 0.001, //
            -1.0, 0.0, 0.0, 0.002, //
            0.0, 0.0, 1.0, 0.0, //
            10.0, 20.0, 0.0, 1.0,
        ];
        let s = 2.0f32;
        let mut cmds = vec![RenderCommand::PushTransform { matrix: m }];
        scale_commands(&mut cmds, s);
        let RenderCommand::PushTransform { matrix: m2 } = &cmds[0] else {
            panic!("expected PushTransform");
        };
        let apply = |mat: &[f32; 16], x: f32, y: f32| {
            let w = mat[3] * x + mat[7] * y + mat[15];
            (
                (mat[0] * x + mat[4] * y + mat[12]) / w,
                (mat[1] * x + mat[5] * y + mat[13]) / w,
            )
        };
        let (px, py) = (3.0f32, 7.0f32);
        let (lx, ly) = apply(&m, px, py);
        let (sx, sy) = apply(m2, px * s, py * s);
        assert!((sx - lx * s).abs() < 1e-4, "{sx} vs {}", lx * s);
        assert!((sy - ly * s).abs() < 1e-4, "{sy} vs {}", ly * s);
        // The linear rotation part must not be scaled a second time.
        assert_eq!((m2[0], m2[1], m2[4], m2[5]), (-0.0, 1.0, -1.0, 0.0));
        // Translation scales.
        assert_eq!((m2[12], m2[13]), (20.0, 40.0));
    }

    /// #7/#8: FillGradientTransformed scales its local gradient/rect geometry
    /// and conjugates the node matrix; a focal radial gradient under rotation
    /// keeps all four spatial fields on the same unit scale.
    #[test]
    fn scale_commands_transforms_focal_gradient_under_rotation() {
        use crate::color::{GradientSpread, InterpSpace, RadialGradient};
        let grad = Gradient::Radial(RadialGradient {
            center: (10.0, 20.0),
            radius: 30.0,
            focal_center: (12.0, 18.0),
            focal_radius: 4.0,
            stops: vec![
                GradientStop {
                    offset: 0.0,
                    color: Color::rgba(1.0, 0.0, 0.0, 1.0),
                },
                GradientStop {
                    offset: 1.0,
                    color: Color::rgba(0.0, 0.0, 1.0, 1.0),
                },
            ],
            spread: GradientSpread::Pad,
            interp: InterpSpace::default(),
            dither: false,
        });
        let rot = [
            0.0, 1.0, 0.0, 0.0, -1.0, 0.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 5.0, 7.0, 0.0, 1.0,
        ];
        let mut cmds = vec![RenderCommand::FillGradientTransformed {
            rect: Rect::new(0.0, 0.0, 20.0, 10.0),
            gradient: grad,
            border_radius: [2.0, 2.0, 2.0, 2.0],
            transform: rot,
        }];
        scale_commands(&mut cmds, 2.0);
        match &cmds[0] {
            RenderCommand::FillGradientTransformed {
                rect,
                gradient,
                border_radius,
                transform,
            } => {
                assert_eq!(*rect, Rect::new(0.0, 0.0, 40.0, 20.0));
                assert_eq!(*border_radius, [4.0; 4]);
                assert_eq!((transform[12], transform[13]), (10.0, 14.0));
                // Rotation part unchanged (conjugated, not pre-multiplied).
                assert_eq!(
                    (transform[0], transform[1], transform[4], transform[5]),
                    (0.0, 1.0, -1.0, 0.0)
                );
                let Gradient::Radial(r) = gradient else {
                    panic!("radial");
                };
                assert_eq!(r.center, (20.0, 40.0));
                assert_eq!(r.radius, 60.0);
                assert_eq!(r.focal_center, (24.0, 36.0));
                assert_eq!(r.focal_radius, 8.0);
            }
            other => panic!("expected FillGradientTransformed, got {other:?}"),
        }
    }

    #[test]
    fn scale_commands_unit_scale_is_noop() {
        let cmds = vec![RenderCommand::fill_rect(
            Rect::new(1.0, 2.0, 3.0, 4.0),
            Color::rgba(0.0, 0.0, 0.0, 1.0),
        )];
        let mut scaled = cmds.clone();
        scale_commands(&mut scaled, 1.0);
        assert_eq!(cmds, scaled);
    }

    #[test]
    fn scale_commands_scales_stroke_width_and_dash() {
        use crate::geometry::DashPattern;
        use crate::scene::PathStroke;
        let mut path = Path2D::new();
        path.move_to(0.0, 0.0).line_to(10.0, 0.0);
        let mut cmds = vec![RenderCommand::stroke_path_styled(
            path,
            PathStroke {
                gradient: None,
                color: Color::rgba(0.0, 0.0, 0.0, 1.0),
                width: 3.0,
                cap_start: Default::default(),
                cap_end: Default::default(),
                join: Default::default(),
                miter_limit: crate::scene::DEFAULT_MITER_LIMIT,
                dash: DashPattern::new(&[2.0, 4.0], 1.0),
                non_scaling_stroke: false,
            },
        )];
        scale_commands(&mut cmds, 2.0);
        match &cmds[0] {
            RenderCommand::StrokePath { path, stroke } => {
                assert_eq!(path.commands[0], PathCommand::MoveTo(0.0, 0.0));
                assert_eq!(path.commands[1], PathCommand::LineTo(20.0, 0.0));
                assert_eq!(stroke.width, 6.0);
                let dash = stroke.dash.as_ref().expect("dash survives scaling");
                assert_eq!(dash.segments(), &[4.0, 8.0]);
                assert_eq!(dash.offset(), 2.0);
            }
            other => panic!("expected StrokePath, got {other:?}"),
        }
    }
}
