#[cfg(not(any(
    feature = "software",
    feature = "opengl",
    feature = "vulkan",
    feature = "webgpu",
    feature = "vello-cpu"
)))]
compile_error!(
    "bitras-iced needs at least one backend: `software` (default), `opengl`, `vulkan`, `webgpu`, or `vello-cpu`"
);

mod canvas;
mod compositor;
mod conversions;
mod editor;
mod editor_trait;
pub mod font;
mod geometry;
mod image_render;
#[cfg(feature = "opengl")]
mod opengl_context;
mod paragraph;
#[cfg(any(feature = "opengl", feature = "vulkan", feature = "webgpu"))]
mod raw_handles;
mod renderer;
mod svg;
pub mod theme;
#[cfg(feature = "vulkan")]
mod vulkan_context;
mod webgpu_context;
mod widget_view;

pub use canvas::{fill_to_node, path_to_path2d, stroke_to_node, CanvasRecorder};
pub use conversions::bitras_color_to_iced;
#[cfg(feature = "opengl")]
pub use opengl_context::{create_gl_backend, EglGlHost};
#[cfg(any(feature = "opengl", feature = "vulkan", feature = "webgpu"))]
pub use raw_handles::{RawDisplayHandles, RawPlatform};

// Shell-corner source of truth lives in core (see DECISIONS D-008); re-exported
// here so app code talks to the engine through this facade only.
pub use bitras_core::geometry::{
    corner_radius, effective_corner_radius, resolve_shell_corner_radius, rounded_rect_slices,
    shell_corner_radius, SliceRect, SHELL_CORNER_RADIUS,
};
// Corner-mode contract (Transparent vs OpaqueFrame) for every consumer.
pub use bitras_core::corner_mode::{corner_mode, CornerMode};
// Semantic theme roles: palette (dark/light) + derivation lives in
// the integration (F-216, eval D-47), not in bitras-core.
pub use theme::{Palette, ThemeMode};

#[allow(deprecated)]
pub use compositor::FrameStats;
pub use compositor::{invalidate_damage, BitrasCompositor, BitrasSurface, CompositorFrameStats};
pub use editor::BitrasEditor;
pub use image_render::{take_image_failures, ImageFailure};
pub use paragraph::{measure_text, BitrasParagraph};
pub use renderer::{BitrasRenderer, ScreenshotError};
// Retained widget tree as an iced widget: layout, events and painting stay in
// bitras-core; iced only supplies bounds, input and messages.
pub use bitras_core::widget;
pub use widget_view::{SurfaceState, WidgetView};
// Native window policy values flow through the iced surface: WidgetView
// publishes its hit region, the host applies it to the real window.
pub use bitras_native_window::{InputRegion, InputRegionSink};

// Thread contract (verified, locked at compile time): BitrasRenderer is Send
// (all fields Send) and may move across iced worker threads; BitrasCompositor
// is !Send (owns softbuffer::Context) and must stay on the window thread --
// documented here because stable Rust cannot assert non-Send.
const _: fn() = || {
    fn assert_send<T: Send>() {}
    assert_send::<BitrasRenderer>();
};
