//! Layer-target texture/view ownership (split from
//! `pipeline.rs`, WP-19 pure move).

use super::*;

impl LayerTarget {
    pub fn new(device: &wgpu::Device, w: u32, h: u32, ox: f32, oy: f32) -> Self {
        let max_dim = device.limits().max_texture_dimension_2d.max(1);
        let w = w.clamp(1, max_dim);
        let h = h.clamp(1, max_dim);
        let (color_tex, view) = make_target(device, "bitras-layer", w, h);
        let (stencil_tex, stencil_view) = make_stencil(device, "bitras-layer-stencil", w, h);
        Self {
            color_tex,
            view,
            stencil_tex,
            stencil_view,
            w,
            h,
            ox,
            oy,
        }
    }
}
