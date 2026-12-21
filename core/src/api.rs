//! Stable public API surface of `bitras-core` (G21).
//!
//! External consumers (notably `bitras-iced` and downstream apps)
//! should import from here rather than reaching into submodules: the
//! facade keeps import paths stable while internals reorganize.
//!
//! SemVer policy (B-012): the facade is additive within a minor line.
//! New exports and new variants on non-exhaustive enums may appear
//! in a patch/minor release; renames or removals wait for the next
//! breaking release and carry a deprecation period where practical.
//! Types whose variants are expected to grow are marked
//! `#[non_exhaustive]` at their definition; downstream matches must
//! carry a wildcard arm.

pub use crate::adaptive::{level_for_raster_us, FrameStats, QualityLevel, STATS_WINDOW};
pub use crate::backend::{BackendSurface, RenderBackend};
pub use crate::color::{
    Color, Gradient, GradientSpread, GradientStop, InterpSpace, LinearGradient, RadialGradient,
    SweepGradient,
};
pub use crate::command::RenderCommand;
pub use crate::geometry::{DashPattern, Path2D, PathCommand, Rect, StrokeCap, StrokeJoin};
pub use crate::image_store::{clear_image_store, register_image, ImageScope, ImageStoreError};
pub use crate::resources::handle::{FontDescriptor, ImageHandle};
pub use crate::scene::{
    BlendMode, ClipCombine, ClipPath, ClipRule, Fill, ImageFilter, ImageNode, ImageRepeat,
    MaskFilter, MaskStyle, Material, Node, NodeKind, PathNode, RectNode, Scene, Shadow, SvgNode,
    TextAlign, TextDirection, TextNode, TextSpan, TextWrap, VerticalAlign,
};
pub use crate::svg::{SvgDocument, SvgError, MAX_SVG_BYTES};
pub use crate::wcag::{contrast_ratio, flatten_over, luminance, AAA_NORMAL, AA_LARGE, AA_NORMAL};

#[cfg(test)]
mod tests {
    /// B-012: the facade must compile for the documented building blocks,
    /// so a consumer never needs a submodule path for them.
    #[test]
    fn facade_covers_scene_building_blocks() {
        use super::*;

        fn assert_exported<T>() {}
        assert_exported::<RectNode>();
        assert_exported::<TextNode>();
        assert_exported::<ImageNode>();
        assert_exported::<SvgNode>();
        assert_exported::<PathNode>();
        assert_exported::<Fill>();
        assert_exported::<BlendMode>();
        assert_exported::<TextDirection>();
        assert_exported::<SvgDocument>();
        assert_exported::<Material>();
        assert_exported::<Gradient>();
        assert_exported::<Shadow>();
        assert_exported::<ClipRule>();
    }
}
