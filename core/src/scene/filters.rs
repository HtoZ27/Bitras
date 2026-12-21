//! Scene filter types (split from `scene.rs`, WP-19
//! pure move).

use super::*;

/// One primitive of an SVG filter chain in document order
/// (F-066; mirrors `svg::parse::FilterPrim` for the scene API).
#[derive(Debug, Clone, PartialEq)]
pub enum FilterPrim {
    /// `feColorMatrix` (baked into paints at parse in SVG).
    ColorMatrix([f32; 20]),
    /// `feGaussianBlur` sigma (layer).
    Blur(f32),
    /// `feOffset` (layer composite translation).
    Offset(f32, f32),
    /// `feMorphology` (layer).
    Morphology(Morphology),
    /// `feConvolveMatrix` (layer).
    Convolve(Convolve),
    /// `feTurbulence` (layer).
    Turbulence(Turbulence),
    /// `feDisplacementMap` (layer).
    Displacement(Displacement),
    /// `feDiffuseLighting` / `feSpecularLighting` (F-076,
    /// audit #41 remainder): alpha-as-heightmap lighting.
    Lighting(Lighting),
    /// `feMerge` (F-074/F-106): source-over the node's `inputs`
    /// surfaces in order. Operand selection lives on
    /// [`FilterNode::inputs`], not on the prim.
    Merge,
    /// `feComposite` Porter-Duff/arithmetic and `feBlend`
    /// (F-096/F-106): composite `inputs[0]` (`in`, the layer) over
    /// `inputs[1]` (`in2`, the backdrop) through `blend`.
    Composite { blend: BlendMode },
    /// `feComposite operator="in"` (F-096/F-106): `inputs[0]`
    /// clipped by `inputs[1]`'s alpha (mask sequencing in split).
    ClipIn,
    /// `feFlood` (F-106): fill the filter region with `color`.
    /// Region fields mirror `svg::SvgFlood` (x/y/width/height in
    /// filterUnits space; `object_bounding_box` = filterUnits).
    Flood {
        /// Flood color (flood-color x flood-opacity).
        color: Color,
        /// Region x.
        x: f32,
        /// Region y.
        y: f32,
        /// Region width.
        width: f32,
        /// Region height.
        height: f32,
        /// `true` = objectBoundingBox fractions of the element bbox.
        object_bounding_box: bool,
    },
}

impl FilterPrim {
    /// Layer-surface primitives (vs parse-time paint baking).
    pub fn is_layer(&self) -> bool {
        !matches!(self, FilterPrim::ColorMatrix(_))
    }
}

/// One input surface of a [`FilterNode`] (F-106, audit #52/#44
/// remainder): named filter-graph edges mirroring the SVG
/// `in`/`in2`/`result` attributes (librsvg `FilterContext` model).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FilterInput {
    /// Result of the immediately preceding primitive (or
    /// `SourceGraphic` for the first primitive).
    Previous,
    /// The unfiltered source graphic.
    SourceGraphic,
    /// Source graphic alpha only (RGB zeroed).
    SourceAlpha,
    /// Result of the primitive at this chain index (a named
    /// `result=` in SVG), by document order.
    Named(usize),
}

/// One node of a named filter graph (F-106): a primitive plus its
/// input surfaces. Layer primitives carry exactly one input,
/// `Merge` carries one or more (paint order), `Composite`/`ClipIn`
/// carry `[in, in2]`, `Flood` carries none. Execution expands the
/// graph in the SVG split; bakeable prims (`ColorMatrix`) are
/// pass-throughs there (already baked into paints at parse).
#[derive(Debug, Clone, PartialEq)]
pub struct FilterNode {
    /// The primitive.
    pub prim: FilterPrim,
    /// Input surfaces in spec order.
    pub inputs: Vec<FilterInput>,
    /// Primitive subregion `[x, y, width, height]` in primitiveUnits
    /// space (F-116/B6#16), when the element specified all four attrs.
    pub subregion: Option<[f32; 4]>,
}

/// Filter effects region (F-116): the `<filter>` element's
/// x/y/width/height in filterUnits space (fields mirror
/// `svg::SvgFlood` region resolution).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FilterRegion {
    /// Region x.
    pub x: f32,
    /// Region y.
    pub y: f32,
    /// Region width.
    pub width: f32,
    /// Region height.
    pub height: f32,
    /// `true` = objectBoundingBox fractions of the element bbox.
    pub object_bounding_box: bool,
}

/// A named filter graph with its effects region (F-106/F-116).
#[derive(Debug, Clone, PartialEq)]
pub struct FilterGraph {
    /// Nodes in document order; the last node's surface is the result.
    pub nodes: Vec<FilterNode>,
    /// Filter effects region, when the chain came from a `<filter>`
    /// definition (clips the final result in the split).
    pub region: Option<FilterRegion>,
    /// `primitiveUnits`: `true` = objectBoundingBox (primitive
    /// subregions are fractions of the element bbox), `false` =
    /// userSpaceOnUse (SVG default: user units). (B6#16)
    pub primitive_units_object_bounding_box: bool,
}

/// Morphology operator for layer neighborhood filters (F-054,
/// audit #39): per-channel min (erode) or max (dilate) over a
/// rectangular neighborhood.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MorphOp {
    /// Per-channel minimum over the neighborhood.
    Erode,
    /// Per-channel maximum over the neighborhood.
    Dilate,
}

/// A morphology neighborhood filter for an isolated layer (F-054):
/// `radius` is `[rx, ry]` in pixels (SVG `feMorphology`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Morphology {
    /// Erode or dilate.
    pub op: MorphOp,
    /// Neighborhood radii `[rx, ry]` in pixels.
    pub radius: [f32; 2],
}

/// Convolution kernel filter for an isolated layer (F-055, audit
/// #40; SVG `feConvolveMatrix`). `kernel` is row-major with
/// `order = (width, height)` taps (each dim capped at 7, matching
/// the 49-entry storage); `target` is the kernel anchor tap
/// (defaults to the kernel center). Applied after morphology when
/// both are set on one layer.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Convolve {
    /// Row-major kernel taps (`order.0 * order.1` used).
    pub kernel: [f32; 49],
    /// Kernel dimensions `(width, height)`, each 1..=7.
    pub order: (u32, u32),
    /// Output divisor (SVG `divisor`; parse-time defaulted to the
    /// kernel sum). Results are `acc / divisor + bias` (F-237:
    /// previously every backend multiplied, which only matched
    /// spec for the divisor=1 tests).
    pub divisor: f32,
    /// Output bias added after division.
    pub bias: f32,
    /// True keeps the source alpha channel un-convolved.
    pub preserve_alpha: bool,
    /// Anchor tap `(x, y)` (SVG `targetX`/`targetY`).
    pub target: (i32, i32),
}

impl Convolve {
    /// Clamp all public fields into the documented domain
    /// (`order` 1..=7 per axis, `target` inside the kernel, finite
    /// taps/divisor/bias). Used at the final command pass and before
    /// backend execution so direct `RenderCommand` input cannot index
    /// past the 49-tap storage or loop over unbounded kernels.
    pub fn sanitized(mut self) -> Self {
        self.order.0 = self.order.0.clamp(1, 7);
        self.order.1 = self.order.1.clamp(1, 7);
        for k in &mut self.kernel {
            if !k.is_finite() {
                *k = 0.0;
            }
        }
        if !self.divisor.is_finite() || self.divisor == 0.0 {
            self.divisor = 1.0;
        }
        if !self.bias.is_finite() {
            self.bias = 0.0;
        }
        self.target.0 = self.target.0.clamp(0, self.order.0 as i32 - 1);
        self.target.1 = self.target.1.clamp(0, self.order.1 as i32 - 1);
        self
    }
}

/// Maximum `feTurbulence` octave count (mirrors the parser cap).
pub const MAX_TURBULENCE_OCTAVES: u32 = 16;

impl Turbulence {
    /// Clamp public fields into the documented domain (`octaves`
    /// 1..=16) with finite frequencies.
    pub fn sanitized(mut self) -> Self {
        self.octaves = self.octaves.clamp(1, MAX_TURBULENCE_OCTAVES);
        if !self.base_frequency.0.is_finite() {
            self.base_frequency.0 = 0.0;
        }
        if !self.base_frequency.1.is_finite() {
            self.base_frequency.1 = 0.0;
        }
        self
    }
}

impl Displacement {
    /// Clamp public fields into the documented domain (`scale`
    /// finite, channels 0..=3 = R/G/B/A).
    pub fn sanitized(mut self) -> Self {
        if !self.scale.is_finite() {
            self.scale = 0.0;
        }
        self.x_channel = self.x_channel.min(3);
        self.y_channel = self.y_channel.min(3);
        if let Some(DisplacementMap::Turbulence(t)) = self.map {
            self.map = Some(DisplacementMap::Turbulence(t.sanitized()));
        }
        self
    }
}

/// Turbulence flavor (F-060, audit #41; SVG `feTurbulence`
/// `type`): `Turbulence` sums absolute noise (ridged), `FractalNoise`
/// sums signed noise normalized to [0, 1].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum TurbType {
    /// Ridged absolute-value accumulation (SVG default).
    #[default]
    Turbulence,
    /// Smooth fractal accumulation.
    FractalNoise,
}

/// `feTurbulence` parameters (F-060): value-noise fBm replacing the
/// layer surface (the shape's own alpha does not mask it; the layer
/// surface is the filter region in this engine's model).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Turbulence {
    /// Base frequencies `(fx, fy)` per pixel.
    pub base_frequency: (f32, f32),
    /// Octave count (clamped 1..=16 at parse).
    pub octaves: u32,
    /// Noise seed.
    pub seed: u32,
    /// Accumulation flavor.
    pub turb_type: TurbType,
}

/// `feDiffuseLighting` / `feSpecularLighting` parameters
/// (F-076, audit #41 remainder): the layer alpha is a heightmap;
/// normals come from alpha gradients scaled by `surface_scale`,
/// lit by `light` with `color` (diffuseColor/specularColor,
/// premultiplied by the source alpha at output).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Lighting {
    /// `true` = specular highlight model, `false` = diffuse.
    pub specular: bool,
    /// Height scale (SVG `surfaceScale`, default 1).
    pub surface_scale: f32,
    /// `diffuseConstant` / `specularConstant` (default 1).
    pub constant: f32,
    /// `specularExponent` (specular only; 1 for diffuse).
    pub exponent: f32,
    /// `kernelUnitLength` in surface pixels (clamped 1..=64).
    pub kernel_unit_length: f32,
    /// `diffuseColor` (default black) / `specularColor`
    /// (default white).
    pub color: Color,
    /// Light source geometry.
    pub light: LightSource,
}

/// SVG lighting primitives' light sources (F-076). Distant angles
/// are degrees (azimuth from +x toward +y, elevation above the
/// surface plane); point/spot coordinates are in layer-surface
/// pixels (z toward the viewer).
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum LightSource {
    /// `feDistantLight`.
    Distant { azimuth: f32, elevation: f32 },
    /// `fePointLight`.
    Point { x: f32, y: f32, z: f32 },
    /// `feSpotLight` (`exponent` + `limiting_cone_angle` in degrees).
    Spot {
        x: f32,
        y: f32,
        z: f32,
        points_at_x: f32,
        points_at_y: f32,
        points_at_z: f32,
        exponent: f32,
        limiting_cone_angle: f32,
    },
}

/// `feDisplacementMap` parameters (F-060): resample the layer at
/// `uv + scale * (channel - 0.5)` texels per axis. Channel indices:
/// 0 = R, 1 = G, 2 = B, 3 = A (SVG defaults A/A).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Displacement {
    /// Displacement scale in pixels.
    pub scale: f32,
    /// Source channel driving X displacement.
    pub x_channel: u8,
    /// Source channel driving Y displacement.
    pub y_channel: u8,
    /// Independent displacement map surface (F-118): when set,
    /// channels are read from this generated surface instead of
    /// the layer itself. `None` = the layer's own channels.
    /// Distinct *rendered* map surfaces (images, arbitrary graph
    /// results) await named surfaces; the SVG parser resolves
    /// only turbulence maps here.
    pub map: Option<DisplacementMap>,
}

/// Displacement-map surface (F-118 generated; F-124 rendered).
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum DisplacementMap {
    /// `feTurbulence` noise field, generated per-pixel.
    Turbulence(Turbulence),
    /// A rendered surface slot (command-level reference assigned
    /// by the SVG split; backends sample that surface's channels).
    Surface(u16),
}

/// Shared layer filter-kind classification for the GPU filter
/// shaders (formerly duplicated verbatim in the Vulkan and WebGPU
/// recorders): 11 diffuse / 12 specular lighting, 7 turbulence,
/// 13 turbulence-map / 14 surface-map displacement, 8+morph for
/// plain displacement, and the morph/convolve family (plain morph
/// `k`, convolve `3` at `k=0` else `4+k`). Precedence is part of
/// the shader contract: lighting > turbulence > displacement >
/// morph/convolve.
/// Shader filter-kind selector for a layer. Exactly one spatial
/// filter family is honored by the GPU composite shaders, in the
/// priority order below (lighting > turbulence > displacement >
/// convolve combines with morphology). Callers must not combine
/// families in one layer (B7-filter-drop): software applies fields
/// sequentially, so a combined layer silently drops the lower
/// priority filters on GPU paths.
pub fn layer_filter_kind(
    lighting: Option<&Lighting>,
    has_turbulence: bool,
    displacement: Option<&Displacement>,
    morph_kind: u32,
    has_convolve: bool,
) -> u32 {
    let families = lighting.is_some() as u8
        + has_turbulence as u8
        + displacement.is_some() as u8
        + (morph_kind > 0 || has_convolve) as u8;
    debug_assert!(
        families <= 1,
        "layer_filter_kind: combined filter families drop silently on GPU paths"
    );
    if let Some(l) = lighting {
        return if l.specular { 12 } else { 11 };
    }
    if has_turbulence {
        return 7;
    }
    if let Some(d) = displacement {
        return match d.map {
            Some(DisplacementMap::Surface(_)) => 14,
            Some(DisplacementMap::Turbulence(_)) => 13,
            None => 8 + morph_kind,
        };
    }
    match (morph_kind, has_convolve) {
        (0, true) => 3,
        (k, true) => 4 + k,
        (k, false) => k,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn convolve_sanitized_clamps_public_fields() {
        let c = Convolve {
            kernel: [f32::NAN; 49],
            order: (99, 0),
            divisor: 0.0,
            bias: f32::INFINITY,
            preserve_alpha: false,
            target: (500, -7),
        }
        .sanitized();
        assert_eq!(c.order, (7, 1));
        assert!(c.kernel.iter().all(|k| *k == 0.0));
        assert_eq!(c.divisor, 1.0);
        assert_eq!(c.bias, 0.0);
        assert_eq!(c.target, (6, 0));
        let c = Convolve {
            kernel: [1.0; 49],
            order: (3, 3),
            divisor: f32::NAN,
            bias: f32::NAN,
            preserve_alpha: true,
            target: (2, 2),
        }
        .sanitized();
        assert_eq!(c.kernel[0], 1.0);
        assert_eq!(c.order, (3, 3));
        assert_eq!(c.divisor, 1.0);
        assert_eq!(c.bias, 0.0);
        assert_eq!(c.target, (2, 2));
    }

    #[test]
    fn turbulence_and_displacement_sanitized_clamp_public_fields() {
        let t = Turbulence {
            base_frequency: (f32::NAN, f32::INFINITY),
            octaves: u32::MAX,
            seed: 7,
            turb_type: TurbType::FractalNoise,
        }
        .sanitized();
        assert_eq!(t.base_frequency, (0.0, 0.0));
        assert_eq!(t.octaves, MAX_TURBULENCE_OCTAVES);
        assert_eq!(t.seed, 7);

        let d = Displacement {
            scale: f32::INFINITY,
            x_channel: 250,
            y_channel: 9,
            map: Some(DisplacementMap::Turbulence(Turbulence {
                base_frequency: (1.0, 2.0),
                octaves: 0,
                seed: 0,
                turb_type: TurbType::Turbulence,
            })),
        }
        .sanitized();
        assert_eq!(d.scale, 0.0);
        assert_eq!((d.x_channel, d.y_channel), (3, 3));
        match d.map {
            Some(DisplacementMap::Turbulence(t)) => {
                assert_eq!(t.octaves, 1);
                assert_eq!(t.base_frequency, (1.0, 2.0));
            }
            other => panic!("unexpected map {other:?}"),
        }
    }
}
