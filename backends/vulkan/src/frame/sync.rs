//! Synchronization + small recording helpers for the Vulkan frame pass.
//!
//! Child of [`super`]: barriers with explicit stage/access masks, the
//! tracked-layout [`transition`] helper, texture copies, fullscreen
//! viewport/scissor, the ortho projection, and render-pass begins. Pure
//! command helpers -- no owned state, never panics.

use ash::vk;

/// One image layout transition with explicit stage/access masks.
#[allow(clippy::too_many_arguments)]
pub(crate) fn barrier(
    device: &ash::Device,
    cmd: vk::CommandBuffer,
    img: vk::Image,
    old: vk::ImageLayout,
    new: vk::ImageLayout,
    src_stage: vk::PipelineStageFlags,
    dst_stage: vk::PipelineStageFlags,
    src_access: vk::AccessFlags,
    dst_access: vk::AccessFlags,
) {
    // SAFETY: caller guarantees `img` is live, `cmd` is recording, and the
    // old/new layouts bracket the actual upcoming usage.
    unsafe {
        device.cmd_pipeline_barrier(
            cmd,
            src_stage,
            dst_stage,
            vk::DependencyFlags::empty(),
            &[],
            &[],
            &[vk::ImageMemoryBarrier::default()
                .old_layout(old)
                .new_layout(new)
                .src_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
                .dst_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
                .image(img)
                .subresource_range(vk::ImageSubresourceRange {
                    aspect_mask: vk::ImageAspectFlags::COLOR,
                    base_mip_level: 0,
                    level_count: 1,
                    base_array_layer: 0,
                    layer_count: 1,
                })
                .src_access_mask(src_access)
                .dst_access_mask(dst_access)],
        );
    }
}

/// Like [`barrier`], but for the stencil aspect of a depth/stencil image
/// (clip masks). The color-aspect barrier cannot be used: the aspect must
/// match the image format or the transition is invalid.
#[allow(clippy::too_many_arguments)]
fn barrier_stencil(
    device: &ash::Device,
    cmd: vk::CommandBuffer,
    img: vk::Image,
    old: vk::ImageLayout,
    new: vk::ImageLayout,
    src_stage: vk::PipelineStageFlags,
    dst_stage: vk::PipelineStageFlags,
    src_access: vk::AccessFlags,
    dst_access: vk::AccessFlags,
) {
    // SAFETY: same contract as `barrier`; aspect matches the stencil image.
    unsafe {
        device.cmd_pipeline_barrier(
            cmd,
            src_stage,
            dst_stage,
            vk::DependencyFlags::empty(),
            &[],
            &[],
            &[vk::ImageMemoryBarrier::default()
                .old_layout(old)
                .new_layout(new)
                .src_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
                .dst_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
                .image(img)
                .subresource_range(vk::ImageSubresourceRange {
                    // D24S8 images are transitioned as one depth+stencil
                    // subresource: separateDepthStencilLayouts is not
                    // enabled, so a stencil-only aspect mask leaves the
                    // depth aspect in an inconsistent layout (validation
                    // VUID-...-aspectMask violation).
                    aspect_mask: vk::ImageAspectFlags::DEPTH | vk::ImageAspectFlags::STENCIL,
                    base_mip_level: 0,
                    level_count: 1,
                    base_array_layer: 0,
                    layer_count: 1,
                })
                .src_access_mask(src_access)
                .dst_access_mask(dst_access)],
        );
    }
}

/// Move a stencil image between the only two layouts clip masks use:
/// `TRANSFER_DST` (clearing at frame start) and the render-pass attachment
/// layout. Tracks the layout in `cur` exactly like [`transition`].
pub(crate) fn transition_stencil(
    device: &ash::Device,
    cmd: vk::CommandBuffer,
    img: vk::Image,
    cur: &mut vk::ImageLayout,
    new: vk::ImageLayout,
) {
    use vk::AccessFlags as A;
    use vk::PipelineStageFlags as S;
    if *cur == new {
        return;
    }
    let (ss, ds, sa, da) = match (*cur, new) {
        (vk::ImageLayout::UNDEFINED, vk::ImageLayout::TRANSFER_DST_OPTIMAL) => {
            (S::TOP_OF_PIPE, S::TRANSFER, A::empty(), A::TRANSFER_WRITE)
        }
        (
            vk::ImageLayout::TRANSFER_DST_OPTIMAL,
            vk::ImageLayout::DEPTH_STENCIL_ATTACHMENT_OPTIMAL,
        ) => (
            S::TRANSFER,
            S::EARLY_FRAGMENT_TESTS | S::LATE_FRAGMENT_TESTS,
            A::TRANSFER_WRITE,
            A::DEPTH_STENCIL_ATTACHMENT_READ | A::DEPTH_STENCIL_ATTACHMENT_WRITE,
        ),
        (
            vk::ImageLayout::DEPTH_STENCIL_ATTACHMENT_OPTIMAL,
            vk::ImageLayout::TRANSFER_DST_OPTIMAL,
        ) => (
            S::EARLY_FRAGMENT_TESTS | S::LATE_FRAGMENT_TESTS,
            S::TRANSFER,
            A::DEPTH_STENCIL_ATTACHMENT_READ | A::DEPTH_STENCIL_ATTACHMENT_WRITE,
            A::TRANSFER_WRITE,
        ),
        (vk::ImageLayout::UNDEFINED, vk::ImageLayout::DEPTH_STENCIL_ATTACHMENT_OPTIMAL) => (
            S::TOP_OF_PIPE,
            S::EARLY_FRAGMENT_TESTS | S::LATE_FRAGMENT_TESTS,
            A::empty(),
            A::DEPTH_STENCIL_ATTACHMENT_READ | A::DEPTH_STENCIL_ATTACHMENT_WRITE,
        ),
        _ => {
            debug_assert!(
                false,
                "unhandled stencil layout transition {cur:?}->{new:?} (fell back to full barrier)"
            );
            (
                S::ALL_COMMANDS,
                S::ALL_COMMANDS,
                A::MEMORY_READ | A::MEMORY_WRITE,
                A::MEMORY_READ | A::MEMORY_WRITE,
            )
        }
    };
    barrier_stencil(device, cmd, img, *cur, new, ss, ds, sa, da);
    *cur = new;
}

/// Move `img` to `new`, recording a barrier unless already there, and update
/// the tracked layout. Centralizes every transition so a stale assumption
/// (sampling an image in the wrong layout) cannot recur -- that exact bug
/// crashed drivers without validation layers.
pub(crate) fn transition(
    device: &ash::Device,
    cmd: vk::CommandBuffer,
    img: vk::Image,
    cur: &mut vk::ImageLayout,
    new: vk::ImageLayout,
) {
    use vk::AccessFlags as A;
    use vk::PipelineStageFlags as S;
    if *cur == new {
        return;
    }
    let (ss, ds, sa, da) = match (*cur, new) {
        (vk::ImageLayout::UNDEFINED, vk::ImageLayout::TRANSFER_DST_OPTIMAL) => {
            (S::TOP_OF_PIPE, S::TRANSFER, A::empty(), A::TRANSFER_WRITE)
        }
        // Fresh image rendered into directly (B's first pass destination):
        // no prior contents, just make it writable.
        (vk::ImageLayout::UNDEFINED, vk::ImageLayout::COLOR_ATTACHMENT_OPTIMAL) => (
            S::TOP_OF_PIPE,
            S::COLOR_ATTACHMENT_OUTPUT,
            A::empty(),
            A::COLOR_ATTACHMENT_WRITE,
        ),
        (vk::ImageLayout::TRANSFER_DST_OPTIMAL, vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL) => (
            S::TRANSFER,
            S::FRAGMENT_SHADER,
            A::TRANSFER_WRITE,
            A::SHADER_READ,
        ),
        (vk::ImageLayout::TRANSFER_SRC_OPTIMAL, vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL) => (
            S::TRANSFER,
            S::FRAGMENT_SHADER,
            A::TRANSFER_READ,
            A::SHADER_READ,
        ),
        (vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL, vk::ImageLayout::TRANSFER_SRC_OPTIMAL) => (
            S::FRAGMENT_SHADER,
            S::TRANSFER,
            A::SHADER_READ,
            A::TRANSFER_READ,
        ),
        (vk::ImageLayout::TRANSFER_DST_OPTIMAL, vk::ImageLayout::COLOR_ATTACHMENT_OPTIMAL) => (
            S::TRANSFER,
            S::COLOR_ATTACHMENT_OUTPUT,
            A::TRANSFER_WRITE,
            A::COLOR_ATTACHMENT_WRITE,
        ),
        // Re-clear on frame 2+: the target persists as COLOR_ATTACHMENT
        // across frames (layouts are frame-persistent state, not reset).
        (vk::ImageLayout::COLOR_ATTACHMENT_OPTIMAL, vk::ImageLayout::TRANSFER_DST_OPTIMAL) => (
            S::COLOR_ATTACHMENT_OUTPUT,
            S::TRANSFER,
            A::COLOR_ATTACHMENT_WRITE,
            A::TRANSFER_WRITE,
        ),
        (vk::ImageLayout::COLOR_ATTACHMENT_OPTIMAL, vk::ImageLayout::TRANSFER_SRC_OPTIMAL) => (
            S::COLOR_ATTACHMENT_OUTPUT,
            S::TRANSFER,
            A::COLOR_ATTACHMENT_WRITE,
            A::TRANSFER_READ,
        ),
        (vk::ImageLayout::TRANSFER_SRC_OPTIMAL, vk::ImageLayout::COLOR_ATTACHMENT_OPTIMAL) => (
            S::TRANSFER,
            S::COLOR_ATTACHMENT_OUTPUT,
            A::TRANSFER_READ,
            A::COLOR_ATTACHMENT_WRITE,
        ),
        // Atlas freshly created: make it sampleable with no prior contents.
        (vk::ImageLayout::UNDEFINED, vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL) => (
            S::TOP_OF_PIPE,
            S::FRAGMENT_SHADER,
            A::empty(),
            A::SHADER_READ,
        ),
        (vk::ImageLayout::COLOR_ATTACHMENT_OPTIMAL, vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL) => (
            S::COLOR_ATTACHMENT_OUTPUT,
            S::FRAGMENT_SHADER,
            A::COLOR_ATTACHMENT_WRITE,
            A::SHADER_READ,
        ),
        (vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL, vk::ImageLayout::TRANSFER_DST_OPTIMAL) => (
            S::FRAGMENT_SHADER,
            S::TRANSFER,
            A::SHADER_READ,
            A::TRANSFER_WRITE,
        ),
        (vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL, vk::ImageLayout::COLOR_ATTACHMENT_OPTIMAL) => (
            S::FRAGMENT_SHADER,
            S::COLOR_ATTACHMENT_OUTPUT,
            A::SHADER_READ,
            A::COLOR_ATTACHMENT_WRITE,
        ),
        // F-158 WSI present copy: swapchain image cycles
        // PRESENT_SRC -> TRANSFER_DST (copy in) -> PRESENT_SRC.
        // The acquire semaphore already ordered availability; the
        // copy itself is the only transfer-stage access.
        (vk::ImageLayout::PRESENT_SRC_KHR, vk::ImageLayout::TRANSFER_DST_OPTIMAL) => {
            (S::TRANSFER, S::TRANSFER, A::empty(), A::TRANSFER_WRITE)
        }
        (vk::ImageLayout::TRANSFER_DST_OPTIMAL, vk::ImageLayout::PRESENT_SRC_KHR) => (
            S::TRANSFER,
            S::BOTTOM_OF_PIPE,
            A::TRANSFER_WRITE,
            A::empty(),
        ),
        // Unlisted pair: full barrier (always safe, never silent). The
        // debug_assert makes new paths visible instead of silently serializing.
        _ => {
            debug_assert!(
                false,
                "unhandled layout transition {cur:?}->{new:?} (fell back to full barrier)"
            );
            (
                S::ALL_COMMANDS,
                S::ALL_COMMANDS,
                A::MEMORY_READ | A::MEMORY_WRITE,
                A::MEMORY_READ | A::MEMORY_WRITE,
            )
        }
    };
    barrier(device, cmd, img, *cur, new, ss, ds, sa, da);
    *cur = new;
}

pub(crate) fn copy_image(
    device: &ash::Device,
    cmd: vk::CommandBuffer,
    src: vk::Image,
    dst: vk::Image,
    w: u32,
    h: u32,
) {
    // SAFETY: both images are in TRANSFER layouts (see callers).
    let region = vk::ImageCopy::default()
        .src_subresource(vk::ImageSubresourceLayers {
            aspect_mask: vk::ImageAspectFlags::COLOR,
            mip_level: 0,
            base_array_layer: 0,
            layer_count: 1,
        })
        .dst_subresource(vk::ImageSubresourceLayers {
            aspect_mask: vk::ImageAspectFlags::COLOR,
            mip_level: 0,
            base_array_layer: 0,
            layer_count: 1,
        })
        .extent(vk::Extent3D {
            width: w,
            height: h,
            depth: 1,
        });
    // SAFETY: this unsafe fn's caller guarantees cmd is recording with src/dst in TRANSFER_SRC/DST_OPTIMAL (barriered by the preceding transitions) and region extents fitting both images.
    unsafe {
        device.cmd_copy_image(
            cmd,
            src,
            vk::ImageLayout::TRANSFER_SRC_OPTIMAL,
            dst,
            vk::ImageLayout::TRANSFER_DST_OPTIMAL,
            std::slice::from_ref(&region),
        );
    }
}

/// F-158: 1:1 blit with format conversion (RGBA8 offscreen ->
/// BGRA8 swapchain). Unlike `vkCmdCopyImage`, blit converts texels
/// between formats by component semantics, so R/B land correctly
/// in a BGRA surface; LINEAR is required for cross-format blits
/// and is exact for aligned 1:1 regions.
pub(crate) fn blit_image(
    device: &ash::Device,
    cmd: vk::CommandBuffer,
    src: vk::Image,
    dst: vk::Image,
    w: u32,
    h: u32,
) {
    let sub = vk::ImageSubresourceLayers {
        aspect_mask: vk::ImageAspectFlags::COLOR,
        mip_level: 0,
        base_array_layer: 0,
        layer_count: 1,
    };
    let region = vk::ImageBlit::default()
        .src_subresource(sub)
        .src_offsets([
            vk::Offset3D { x: 0, y: 0, z: 0 },
            vk::Offset3D {
                x: w as i32,
                y: h as i32,
                z: 1,
            },
        ])
        .dst_subresource(sub)
        .dst_offsets([
            vk::Offset3D { x: 0, y: 0, z: 0 },
            vk::Offset3D {
                x: w as i32,
                y: h as i32,
                z: 1,
            },
        ]);
    // SAFETY: src in TRANSFER_SRC, dst in TRANSFER_DST (see callers);
    // both images carry TRANSFER usage bits (blits reuse them).
    unsafe {
        device.cmd_blit_image(
            cmd,
            src,
            vk::ImageLayout::TRANSFER_SRC_OPTIMAL,
            dst,
            vk::ImageLayout::TRANSFER_DST_OPTIMAL,
            std::slice::from_ref(&region),
            vk::Filter::LINEAR,
        );
    }
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn copy_buffer_to_image(
    device: &ash::Device,
    cmd: vk::CommandBuffer,
    buf: vk::Buffer,
    img: vk::Image,
    buf_offset: u64,
    row_len: u32,
    x: u32,
    y: u32,
    w: u32,
    h: u32,
) {
    let region = vk::BufferImageCopy::default()
        .buffer_offset(buf_offset)
        .buffer_row_length(row_len.max(1))
        .buffer_image_height(0)
        .image_subresource(vk::ImageSubresourceLayers {
            aspect_mask: vk::ImageAspectFlags::COLOR,
            mip_level: 0,
            base_array_layer: 0,
            layer_count: 1,
        })
        .image_offset(vk::Offset3D {
            x: x as i32,
            y: y as i32,
            z: 0,
        })
        .image_extent(vk::Extent3D {
            width: w.max(1),
            height: h.max(1),
            depth: 1,
        });
    // SAFETY: dst must be in TRANSFER_DST_OPTIMAL (see callers).
    unsafe {
        device.cmd_copy_buffer_to_image(
            cmd,
            buf,
            img,
            vk::ImageLayout::TRANSFER_DST_OPTIMAL,
            std::slice::from_ref(&region),
        );
    }
}

/// F-072: single-mip-level barrier for mip-chain generation.
#[allow(clippy::too_many_arguments)]
pub(crate) fn barrier_level(
    device: &ash::Device,
    cmd: vk::CommandBuffer,
    img: vk::Image,
    level: u32,
    old: vk::ImageLayout,
    new: vk::ImageLayout,
) {
    use vk::AccessFlags as A;
    use vk::PipelineStageFlags as S;
    let (ss, ds, sa, da) = match (old, new) {
        (vk::ImageLayout::UNDEFINED, vk::ImageLayout::TRANSFER_DST_OPTIMAL) => {
            (S::TOP_OF_PIPE, S::TRANSFER, A::empty(), A::TRANSFER_WRITE)
        }
        (vk::ImageLayout::TRANSFER_DST_OPTIMAL, vk::ImageLayout::TRANSFER_SRC_OPTIMAL) => (
            S::TRANSFER,
            S::TRANSFER,
            A::TRANSFER_WRITE,
            A::TRANSFER_READ,
        ),
        (vk::ImageLayout::TRANSFER_SRC_OPTIMAL, vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL) => (
            S::TRANSFER,
            S::FRAGMENT_SHADER,
            A::TRANSFER_READ,
            A::SHADER_READ,
        ),
        (vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL, vk::ImageLayout::TRANSFER_SRC_OPTIMAL) => (
            S::FRAGMENT_SHADER,
            S::TRANSFER,
            A::SHADER_READ,
            A::TRANSFER_READ,
        ),
        (vk::ImageLayout::TRANSFER_DST_OPTIMAL, vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL) => (
            S::TRANSFER,
            S::FRAGMENT_SHADER,
            A::TRANSFER_WRITE,
            A::SHADER_READ,
        ),
        _ => (S::TOP_OF_PIPE, S::TRANSFER, A::empty(), A::TRANSFER_WRITE),
    };
    let barrier = vk::ImageMemoryBarrier::default()
        .src_access_mask(sa)
        .dst_access_mask(da)
        .old_layout(old)
        .new_layout(new)
        .src_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
        .dst_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
        .image(img)
        .subresource_range(vk::ImageSubresourceRange {
            aspect_mask: vk::ImageAspectFlags::COLOR,
            base_mip_level: level,
            level_count: 1,
            base_array_layer: 0,
            layer_count: 1,
        });
    // SAFETY: caller guarantees the level is in `old` and the cmd is live.
    unsafe {
        device.cmd_pipeline_barrier(
            cmd,
            ss,
            ds,
            vk::DependencyFlags::empty(),
            &[],
            &[],
            &[barrier],
        );
    }
}

/// Per-mip-level transition for the physical frost pyramid (levels are
/// rendered as color attachments, then sampled). Mirrors [`transition`]
/// stage/access choices for the CA<->SHADER_READ pairs.
pub(crate) fn transition_mip(
    device: &ash::Device,
    cmd: vk::CommandBuffer,
    img: vk::Image,
    level: u32,
    cur: &mut vk::ImageLayout,
    new: vk::ImageLayout,
) {
    use vk::AccessFlags as A;
    use vk::PipelineStageFlags as S;
    if *cur == new {
        return;
    }
    let (ss, ds, sa, da) = match (*cur, new) {
        (vk::ImageLayout::UNDEFINED, vk::ImageLayout::COLOR_ATTACHMENT_OPTIMAL) => (
            S::TOP_OF_PIPE,
            S::COLOR_ATTACHMENT_OUTPUT,
            A::empty(),
            A::COLOR_ATTACHMENT_WRITE,
        ),
        (vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL, vk::ImageLayout::COLOR_ATTACHMENT_OPTIMAL) => (
            S::FRAGMENT_SHADER,
            S::COLOR_ATTACHMENT_OUTPUT,
            A::SHADER_READ,
            A::COLOR_ATTACHMENT_WRITE,
        ),
        (vk::ImageLayout::COLOR_ATTACHMENT_OPTIMAL, vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL) => (
            S::COLOR_ATTACHMENT_OUTPUT,
            S::FRAGMENT_SHADER,
            A::COLOR_ATTACHMENT_WRITE,
            A::SHADER_READ,
        ),
        _ => (
            S::ALL_COMMANDS,
            S::ALL_COMMANDS,
            A::MEMORY_READ | A::MEMORY_WRITE,
            A::MEMORY_READ | A::MEMORY_WRITE,
        ),
    };
    let barrier = vk::ImageMemoryBarrier::default()
        .src_access_mask(sa)
        .dst_access_mask(da)
        .old_layout(*cur)
        .new_layout(new)
        .src_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
        .dst_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
        .image(img)
        .subresource_range(vk::ImageSubresourceRange {
            aspect_mask: vk::ImageAspectFlags::COLOR,
            base_mip_level: level,
            level_count: 1,
            base_array_layer: 0,
            layer_count: 1,
        });
    // SAFETY: caller guarantees the level is in `*cur` and cmd is live.
    unsafe {
        device.cmd_pipeline_barrier(
            cmd,
            ss,
            ds,
            vk::DependencyFlags::empty(),
            &[],
            &[],
            &[barrier],
        );
    }
    *cur = new;
}

/// F-072: blit one mip level into the next (LINEAR downsample).
#[allow(clippy::too_many_arguments)]
pub(crate) fn blit_mip_level(
    device: &ash::Device,
    cmd: vk::CommandBuffer,
    img: vk::Image,
    level: u32,
    src_w: u32,
    src_h: u32,
    dst_w: u32,
    dst_h: u32,
) {
    let region = vk::ImageBlit::default()
        .src_subresource(vk::ImageSubresourceLayers {
            aspect_mask: vk::ImageAspectFlags::COLOR,
            mip_level: level,
            base_array_layer: 0,
            layer_count: 1,
        })
        .src_offsets([
            vk::Offset3D { x: 0, y: 0, z: 0 },
            vk::Offset3D {
                x: src_w.max(1) as i32,
                y: src_h.max(1) as i32,
                z: 1,
            },
        ])
        .dst_subresource(vk::ImageSubresourceLayers {
            aspect_mask: vk::ImageAspectFlags::COLOR,
            mip_level: level + 1,
            base_array_layer: 0,
            layer_count: 1,
        })
        .dst_offsets([
            vk::Offset3D { x: 0, y: 0, z: 0 },
            vk::Offset3D {
                x: dst_w.max(1) as i32,
                y: dst_h.max(1) as i32,
                z: 1,
            },
        ]);
    // SAFETY: src in TRANSFER_SRC, dst in TRANSFER_DST (see caller).
    unsafe {
        device.cmd_blit_image(
            cmd,
            img,
            vk::ImageLayout::TRANSFER_SRC_OPTIMAL,
            img,
            vk::ImageLayout::TRANSFER_DST_OPTIMAL,
            &[region],
            vk::Filter::LINEAR,
        );
    }
}

pub(crate) fn full_viewport_scissor(
    device: &ash::Device,
    cmd: vk::CommandBuffer,
    w: u32,
    h: u32,
    damage: Option<(u32, u32, u32, u32)>,
) {
    // SAFETY: dynamic viewport/scissor are declared in every pipeline.
    unsafe {
        device.cmd_set_viewport(
            cmd,
            0,
            &[vk::Viewport {
                x: 0.0,
                y: 0.0,
                width: w as f32,
                height: h as f32,
                min_depth: 0.0,
                max_depth: 1.0,
            }],
        );
        let (sx, sy, sw, sh) = damage.unwrap_or((0, 0, w, h));
        device.cmd_set_scissor(
            cmd,
            0,
            &[vk::Rect2D {
                offset: vk::Offset2D {
                    x: sx as i32,
                    y: sy as i32,
                },
                extent: vk::Extent2D {
                    width: sw,
                    height: sh,
                },
            }],
        );
    }
}

/// Pixel-space ortho projection (y-down), column-major for the uniform slot.
pub(crate) fn ortho(w: f32, h: f32) -> [f32; 16] {
    // Vulkan NDC: y goes DOWN (+1 = bottom).  Screen coords (y=0 = top) must
    // map to NDC y=-1 (top of framebuffer).  Formula: clip_y = 2*y/h - 1.
    [
        2.0 / w,
        0.0,
        0.0,
        0.0,
        0.0,
        2.0 / h,
        0.0,
        0.0,
        0.0,
        0.0,
        1.0,
        0.0,
        -1.0,
        -1.0,
        0.0,
        1.0,
    ]
}

pub(crate) fn begin_on(
    device: &ash::Device,
    cmd: vk::CommandBuffer,
    rp: vk::RenderPass,
    fb: vk::Framebuffer,
    w: u32,
    h: u32,
) {
    // SAFETY: framebuffer is compatible with the pass (built together);
    // the attachment is already in COLOR_ATTACHMENT_OPTIMAL via barriers.
    unsafe {
        device.cmd_begin_render_pass(
            cmd,
            &vk::RenderPassBeginInfo::default()
                .render_pass(rp)
                .framebuffer(fb)
                .render_area(vk::Rect2D {
                    offset: vk::Offset2D { x: 0, y: 0 },
                    extent: vk::Extent2D {
                        width: w,
                        height: h,
                    },
                }),
            vk::SubpassContents::INLINE,
        );
    }
}
