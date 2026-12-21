//! Bitras core: scene/command model, geometry/resources and the backend
//! contracts shared by every renderer.
//!
//! # Support layers (0.3.x)
//!
//! Host-facing helpers live in this crate alongside the rendering core so the
//! 0.3.x line keeps a single, dependency-light `bitras_core` entry point. The
//! layers are documented so consumers can depend on only the part they need
//! without relying on incidental cohesion:
//!
//! - **Rendering core** (`command`, `render_graph`, `scene`, `geometry`,
//!   `color`, `resources`, `backend`, `gradient`, `shadow`, `blur`, `clipping`,
//!   `dither`, `lighting`, `physical_glass`, `sdf`, `svg`, `tessellate`,
//!   `color_space`, `image_store`): shared engine types and traits; stable
//!   across 0.3.x.
//! - **Host utilities** (`background`, `chart`, `input_shape`, `wcag`): opt-in
//!   helpers for window/UI hosts; no extra dependencies and no automatic work
//!   unless called.
//! - **Widget layer** (`widget`): retained-mode tree (layout, parts/looks,
//!   events, window policy) built on the scene types.
//! - **Diagnostics/helpers** (`adaptive`, `api`, `corner_mode`, `log`):
//!   small support types.
//!
//! Splitting host utilities or widgets into a separate crate would remove
//! public paths from `bitras_core`; that is a breaking API change deferred to
//! the next major/minor break (0.4), not a 0.3.x patch change.
pub mod adaptive;
pub mod api;
pub mod backend;
/// Opt-in animated background builders (library-only host utility).
pub mod background;
pub mod blur;
/// Chart/sparkline path builders (library-only host utility).
pub mod chart;
/// Pure clipping geometry (rounded-rect 1px slices) -- leaf, no deps.
pub mod clipping;
pub mod color;
pub mod color_space;
pub mod command;
pub mod corner_mode;
pub mod dither;
pub mod geometry;
/// Gradient -> vertex-colour triangle mesh, shared by the GPU backends.
pub mod gradient;
pub mod image_store;
/// Input-region extraction helpers for hosts (library-only).
pub mod input_shape;
pub mod lighting;
pub mod log;
pub mod physical_glass;
pub mod render_graph;
pub mod resources;
pub mod scene;
pub mod sdf;
/// Soft-shadow -> vertex-colour triangle mesh, shared by the GPU backends.
pub mod shadow;
pub mod svg;
/// Pure fill-rule classification for CPU tessellators -- no deps.
pub mod tessellate;
pub mod wcag;
/// Retained-mode widget tree (layout, parts/looks, events, window policy).
pub mod widget;

// D5: thread-safety contracts -- scene data crosses the F4 daemon boundary,
// so the two crossing types are pinned Send+Sync at compile time.
const _: fn() = || {
    fn assert_send_sync<T: Send + Sync>() {}
    assert_send_sync::<scene::Scene>();
    assert_send_sync::<command::RenderCommand>();
};
