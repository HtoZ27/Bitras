//! Screenshot capture for `BitrasRenderer` (split from
//! `renderer.rs`, WP-19 pure move).

use super::*;

impl BitrasRenderer {
    /// Render the retained scene to a PNG with an explicit failure
    /// contract. This is the same work as
    /// [`renderer::Headless::screenshot`], but a failed allocation,
    /// readback, or encode is reported instead of returning an empty
    /// vector that looks like a valid empty image.
    pub fn try_screenshot(
        &mut self,
        size: Size<u32>,
        scale_factor: f32,
        background_color: Color,
    ) -> Result<Vec<u8>, ScreenshotError> {
        // F-150 audit: previously always returned an empty Vec,
        // silently failing downstream snapshot consumers. Render
        // the accumulated scene on a temporary software backend
        // (the retained scene is already in screen space) over
        // the requested background.
        #[cfg(feature = "software")]
        {
            use bitras_core::backend::RenderBackend as _;
            let w = ((size.width as f32 * scale_factor).round() as u32).max(1);
            let h = ((size.height as f32 * scale_factor).round() as u32).max(1);
            let bg = bitras_core::color::Color::rgba(
                background_color.r,
                background_color.g,
                background_color.b,
                background_color.a,
            );
            let mut scene = Scene::new();
            scene.nodes.extend(self.scene.nodes.iter().cloned());
            let mut commands = bitras_core::render_graph::build(&scene);
            // D-4: the retained scene is logical; the image is physical.
            // Scale the command stream like the present path does
            // (compositor.rs `scale_commands`) so HiDPI screenshots fill
            // the image instead of occupying its top-left quadrant.
            bitras_core::command::scale_commands(&mut commands, scale_factor);
            commands.insert(
                0,
                bitras_core::command::RenderCommand::fill_rect(
                    BitrasRect::new(0.0, 0.0, w as f32, h as f32),
                    bg,
                ),
            );
            let Some(mut backend) = bitras_software::SoftwareBackend::new(w, h) else {
                return Err(ScreenshotError::BackendUnavailable {
                    width: w,
                    height: h,
                });
            };
            backend.begin_frame();
            backend.execute(&commands);
            backend.end_frame();
            backend
                .pixmap()
                .encode_png()
                .map_err(|_| ScreenshotError::EncodeFailed {
                    width: w,
                    height: h,
                })
        }
        // GPU-only builds have no CPU encoder here; the compositor's
        // screenshot path (backend offscreen + copy_framebuffer) is the
        // supported route for OpenGL/Vulkan there.
        #[cfg(not(feature = "software"))]
        {
            let _ = (size, scale_factor, background_color);
            Err(ScreenshotError::SoftwareFeatureRequired)
        }
    }
}
