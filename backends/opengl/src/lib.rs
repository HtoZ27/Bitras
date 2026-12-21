//! OpenGL rendering backend for BITRAS Render.
//!
//! Implements [`RenderBackend`] using OpenGL (via `glow`).
//! Renders into an FBO so the compositor can read pixels back.

mod clip;
mod fills;
mod glass;
mod images;
mod layers;
mod paths;
mod setup;
mod shaders;
mod shadow;
mod svg;
mod text;

use glow::HasContext;

use shaders::push_textured_quad;

use bitras_core::backend::{BackendSurface, FrameTiming, RenderBackend};
use bitras_core::color::{Color, Gradient};
use bitras_core::command::RenderCommand;
use bitras_core::geometry::{Path2D, PathCommand, Rect};
use bitras_core::image_store;
use bitras_core::scene::{ClipRule, Shadow, TextAlign, TextDirection, VerticalAlign};
use bitras_core::svg::{SvgDocument, SvgElement, SvgTransform};

use std::collections::{HashMap, VecDeque};
use std::rc::Rc;
use std::time::Instant;

use shaders::{emit_image_quad, emit_rect_verts, ortho_projection_offset, push_vert, VERT_STRIDE};
use shadow::ShadowPipeline;
use text::TextState;

// ---------------------------------------------------------------------------
// OpenGLBackend
// ---------------------------------------------------------------------------

/// Maximum stops uploaded to the radial-gradient shader (`u_rg_stops`
/// / `u_rg_offsets` arrays in [`shaders::FRAG_SRC`]). Wider gradients
/// fall back to the shared vertex-colour mesh, matching Vulkan/WebGPU.
const MAX_GL_SHADER_STOPS: usize = 32;

/// OpenGL rendering backend.
///
/// Renders all [`RenderCommand`]s into an FBO. The compositor reads pixels
/// back via [`pixels()`](Self::pixels).
/// One reusable offscreen target for isolated layers (F-032).
/// F-119: DrawSvg raster cache budgets (LRU, front = least recent).
const SVG_RASTER_CACHE_MAX_ENTRIES: usize = 16;
const SVG_RASTER_CACHE_MAX_BYTES: u64 = 128 << 20;
/// F-119: blurred-backdrop (glass) cache budgets.
const GLASS_CACHE_MAX_ENTRIES: usize = 8;
const GLASS_CACHE_MAX_BYTES: u64 = 128 << 20;
/// Byte budget for the legacy per-image texture cache (mipmapped/oversize
/// images). Large enough to hold one maximum-size store image together with
/// its mip chain, so an oversized single entry is never immediately evicted.
const IMAGE_TEXTURE_CACHE_MAX_BYTES: usize = 384 << 20;

/// RGBA8 byte length of a `width x height` surface when it fits `usize`.
fn surface_byte_len(width: u32, height: u32) -> Option<usize> {
    (width as usize)
        .checked_mul(height as usize)?
        .checked_mul(4)
}

struct LayerScratch {
    /// Owning context handle; lets `Drop` delete the GL objects exactly once
    /// wherever a scratch goes out of scope (resize, pool truncation, teardown).
    gl: Rc<glow::Context>,
    fbo: glow::Framebuffer,
    tex: glow::Texture,
    stencil: glow::Renderbuffer,
    w: u32,
    h: u32,
    /// D-31: surface-space origin of texel (0, 0) when this scratch was
    /// created (layer origin inside a content-sized layer, else 0).
    ox: f32,
    oy: f32,
}

impl Drop for LayerScratch {
    fn drop(&mut self) {
        // SAFETY: `gl` is the live context this scratch was created on; each
        // handle is owned solely by this struct and deleted exactly once.
        unsafe {
            self.gl.delete_framebuffer(self.fbo);
            self.gl.delete_renderbuffer(self.stencil);
            self.gl.delete_texture(self.tex);
        }
    }
}

/// Isolated-layer stack entry (F-032/F-054): (scratch, saved clip
/// depth, opacity, blend, blur, offset, morphology).
type LayerEntry = (
    LayerScratch,
    u8,
    f32,
    bitras_core::scene::BlendMode,
    f32,
    [f32; 2],
    Option<bitras_core::scene::Morphology>,
    Option<bitras_core::scene::Convolve>,
    Option<bitras_core::scene::Turbulence>,
    Option<bitras_core::scene::Displacement>,
    Option<bitras_core::scene::Lighting>,
    bitras_core::scene::MaskStyle,
    // D-31: (lw, lh, ox, oy) of the target this entry draws into.
    // Full-surface entries carry (surface w/h, 0, 0).
    (u32, u32, f32, f32),
    // D-31: surface dims + proj offset to restore at pop.
    (u32, u32, f32, f32),
);

pub struct OpenGLBackend {
    /// B-010: shared so an offscreen screenshot backend can drive the same
    /// current GL context without recreating EGL.
    gl: Rc<glow::Context>,

    // GL resources -- main pipeline
    program: glow::Program,
    vao: glow::VertexArray,
    vbo: glow::Buffer,
    white_tex: glow::Texture,
    fbo: glow::Framebuffer,
    fbo_tex: glow::Texture,
    /// G1: reusable bottom-up GL readback scratch (read paths take `&self`).
    readback_scratch: std::cell::RefCell<Vec<u8>>,
    /// Depth-stencil renderbuffer backing `fbo`. Clip paths are implemented
    /// with the stencil buffer; without this attachment `SetClipPath` was a
    /// silent no-op on this backend.
    fbo_stencil: glow::Renderbuffer,
    /// Nested stencil-clip depth (0 = no stencil clip). Stencil clips no
    /// longer consume one bit per level: bit 7 (`0x80`) is the single
    /// clip bit and bits 0..6 hold winding, so depth only tracks whether
    /// a clip is active for save/restore sites.
    clip_depth: u8,
    /// F-028 partial damage: when set by `begin_frame_damage`, `execute`
    /// scissors rasterization to this union bbox (GL scissor is GL state,
    /// unaffected by stencil clip resets).
    damage_bbox: Option<Rect>,
    /// Damage bbox active for the current execute pass (moved out of
    /// `damage_bbox` at execute start so the clip scissor can compose
    /// with it); cleared in `end_frame`.
    active_damage: Option<Rect>,
    /// Axis-aligned rect clips (device px, top-left origin) applied via
    /// hardware scissor instead of stencil bits (stage-1 hybrid clip:
    /// rects intersect on the CPU and never consume stencil depth;
    /// path clips keep the stencil stack). LIFO snapshots parallel
    /// the layer/mask save sites.
    clip_rects: Vec<(i32, i32, i32, i32)>,
    clip_rect_snapshots: Vec<Vec<(i32, i32, i32, i32)>>,
    surface_rects: Vec<Vec<(i32, i32, i32, i32)>>,
    /// F-158 stage-2c: tessellated clip winding fans keyed by the exact
    /// path commands. The same fan triangles serve both fill rules:
    /// non-zero accumulates signed winding with INCR/DECR and even-odd
    /// reads the parity of that winding in the low bit. Static UI
    /// re-issues identical clips every frame; the flatten per level
    /// dominated deep path-clip cost (clip bench: ellipse8 815us vs
    /// rect16 83us). LRU (front = least recent), entry/byte budgeted;
    /// keys compare by value, so a hit is exact -- never a hash collision.
    clip_tess_cache: Vec<(Vec<PathCommand>, ClipFan)>,
    /// F-110: running FNV hash of commands executed so far this
    /// frame (maintained only when the stream contains glass or
    /// backdrop-filter ops); the glass cache key prefix.
    cmd_hash: u64,
    /// F-110/F-119: retained blurred-backdrop textures
    /// (region-sized), keyed by (cmd_hash, region, radius,
    /// surface size); LRU (front = least recent), byte-budgeted.
    glass_cache: Vec<(u64, (u32, u32), glow::Texture, glow::Framebuffer)>,
    glass_cache_hits: u64,
    /// F-111: DrawSvg raster cache (doc, rect-bits key, scratch).
    svg_raster_cache: Vec<(
        std::sync::Arc<bitras_core::svg::SvgDocument>,
        [u32; 4],
        LayerScratch,
    )>,
    svg_raster_hits: u64,
    /// F-032 isolated-layer scratch FBOs (recycled pool) and the active
    /// layer stack: (scratch, saved clip depth, opacity).
    layer_pool: Vec<LayerScratch>,
    /// F-033: one-shot blend-factor override for the next flush_inner
    /// (layer composite); cleared after the draw.
    blend_override: Option<(u32, u32, u32, u32)>,
    layer_stack: Vec<LayerEntry>,
    /// F-096: composite-target stack (main FBO at the bottom);
    /// nested layer pops composite into their parent scratch, not
    /// always the main FBO. Balanced with layer_stack pushes/pops.
    layer_targets: Vec<glow::Framebuffer>,
    /// D-31: origin of the current layer target in surface coords;
    /// (0, 0) on the full surface. Applied via `ortho_projection_offset`.
    proj_offset: (f32, f32),
    /// F-034 mask surfaces: scratches swapped out by PushMask and the
    /// finished mask waiting for its PopLayer composite.
    mask_stack: Vec<(LayerScratch, u8, bool)>,
    pending_mask: Option<(LayerScratch, bool)>,
    /// D5: active text/image/SVG matrix stack pushed by the batcher.
    transform_stack: Vec<[f32; 16]>,

    // Surface
    width: u32,
    height: u32,
    /// `min(GL_MAX_TEXTURE_SIZE, GL_MAX_RENDERBUFFER_SIZE)` queried once at
    /// construction; resize rejects extents above it.
    max_surface_dim: u32,

    // Per-frame vertex buffer
    vertices: Vec<f32>,

    // Phase-3 FrameTiming accumulators (per frame; reset in begin_frame)
    rect_us: u64,
    border_us: u64,
    text_shape_us: u64,
    clip_commands: usize,
    /// Image-store counter snapshots for per-frame deltas (F-149).
    prev_registrations: u64,
    prev_store_evictions: u64,

    // Subsystems
    text: TextState,
    shadow: ShadowPipeline,
    glass_program: glow::Program,
    lit_glass_program: glow::Program,
    /// Full physical slab programs (separate from the stylized lit
    /// path so default pixels stay byte-identical).
    phys_glass_program: glow::Program,
    phys_down_program: glow::Program,
    /// Full-frame sharp backdrop copy for physical glass:
    /// (width, height, texture), recreated on size change.
    phys_backdrop_tex: Option<(u32, u32, glow::Texture)>,
    /// Mipmapped RGBA16F frost pyramid + per-level FBOs, keyed by
    /// frame size in `phys_pyramid_key`.
    phys_pyramid_tex: Option<glow::Texture>,
    phys_pyramid_fbos: Vec<glow::Framebuffer>,
    phys_pyramid_key: (u32, u32),
    /// Scratch texture for the current lit-glass fluence grid (R8,
    /// recreated per panel when the grid size changes).
    lit_fluence_tex: Option<glow::Texture>,
    mask_program: glow::Program,
    kawase_program: glow::Program,
    filter_program: glow::Program,
    /// F-078 arithmetic layer composite.
    arith_program: glow::Program,
    /// F-117 separable layer composite.
    sep_program: glow::Program,
    /// F-123: compiled custom-shader programs by wrapped-source
    /// hash (None = known-invalid, draw skipped).
    custom_programs: HashMap<u64, Option<(glow::Program, glow::Buffer, glow::Buffer)>>,
    /// F-123: attribute-less VAO for custom-shader triangles.
    custom_vao: glow::VertexArray,
    /// F-124: named-surface pool (slot -> scratch FBO, full-size).
    surface_pool: Vec<Option<LayerScratch>>,
    /// F-124: saved clip depths per active surface (target stack
    /// itself lives in `layer_targets`).
    surface_depths: Vec<u8>,

    // Image texture cache
    /// id -> (texture, last-used tick, accounted bytes); LRU-evicted under
    /// [`IMAGE_TEXTURE_CACHE_MAX_BYTES`] and pruned when the store drops ids.
    image_textures: HashMap<u64, (glow::Texture, u64, usize)>,
    image_texture_tick: u64,
    image_texture_bytes: usize,
    /// F-086 (#62): shared image atlas (2048^2) for non-MipMap draws;
    /// oversize/MipMap images keep the per-image texture path above.
    /// F-129 (#70): multi-atlas pool -- slot -> (texture, packer,
    /// last-used tick). Slots are stable (no index remapping on
    /// eviction); tick order gives LRU victim selection.
    image_atlases: Vec<Option<(glow::Texture, bitras_core::image_store::ShelfPacker, u64)>>,
    image_atlas_map: HashMap<u64, (usize, u32, u32, u32, u32)>,
    image_atlas_tick: u64,

    /// Bounded cache of tessellated rounded-rect geometry (breadth-limit to
    /// ~64 shapes). Key hashes (w, h, radii); points are stored relative to
    /// the rect origin so every key of identical size/radii is tessellated
    /// once, not once per key per frame.
    rounded_cache: HashMap<(u32, u32, [u32; 4]), RoundedMesh>,
    /// B-014: insertion order for `rounded_cache`; the oldest mesh is evicted
    /// one at a time instead of flushing all cached tessellations.
    rounded_order: VecDeque<(u32, u32, [u32; 4])>,
}

/// Origin-relative rounded-rect tessellation: outline `points` + earcut indices.
type RoundedMesh = (Vec<(f32, f32)>, Vec<u32>);

/// Winding fans for one clip path: front-facing triangles first, then
/// back-facing ones (vertex split index `split`). Non-zero supplies the
/// signed winding by drawing the front range with `INCR_WRAP` and the
/// back range with `DECR_WRAP`; even-odd only needs the parity, so it
/// XORs the low bit with the whole fan.
struct ClipFan {
    verts: Vec<f32>,
    split: usize,
}

/// Reserved stencil bit: set where the current path clip allows drawing.
const CLIP_BIT: u32 = 0x80;
/// Stencil bits used for fill/clip winding (bits 0..6).
const WINDING_MASK: u32 = 0x7F;

/// F-033: Porter-Duff blend factors for layer compositing (premultiplied
/// source). Separable modes have no fixed-function form and composite
/// via the sep shader pass, masked layers included (F-117/F-134);
/// these factors serve Portland-Duff modes, the masked-arithmetic
/// fallback (warned once), and sep scratch exhaustion.
fn pd_blend_factors(m: bitras_core::scene::BlendMode) -> (u32, u32, u32, u32) {
    use bitras_core::scene::BlendMode as B;
    use glow::{ONE, ONE_MINUS_DST_ALPHA, ONE_MINUS_SRC_ALPHA, SRC_ALPHA, ZERO};
    // (src_rgb, dst_rgb, src_a, dst_a); alpha channel mirrors RGB factors.
    match m {
        B::Src => (ONE, ZERO, ONE, ZERO),
        B::Dst => (ZERO, ONE, ZERO, ONE),
        B::SrcIn => (glow::DST_ALPHA, ZERO, glow::DST_ALPHA, ZERO),
        B::DstIn => (ZERO, SRC_ALPHA, ZERO, SRC_ALPHA),
        B::SrcOut => (ONE_MINUS_DST_ALPHA, ZERO, ONE_MINUS_DST_ALPHA, ZERO),
        B::DstOut => (ZERO, ONE_MINUS_SRC_ALPHA, ZERO, ONE_MINUS_SRC_ALPHA),
        B::SrcAtop => (
            glow::DST_ALPHA,
            ONE_MINUS_SRC_ALPHA,
            glow::DST_ALPHA,
            ONE_MINUS_SRC_ALPHA,
        ),
        B::DstAtop => (
            ONE_MINUS_DST_ALPHA,
            SRC_ALPHA,
            ONE_MINUS_DST_ALPHA,
            SRC_ALPHA,
        ),
        B::Xor => (
            ONE_MINUS_DST_ALPHA,
            ONE_MINUS_SRC_ALPHA,
            ONE_MINUS_DST_ALPHA,
            ONE_MINUS_SRC_ALPHA,
        ),
        B::Plus => (ONE, ONE, ONE, ONE),
        // SourceOver (+ separable/arithmetic only when the shader
        // pass is unavailable; see sep_composite callers).
        _ => (ONE, ONE_MINUS_SRC_ALPHA, ONE, ONE_MINUS_SRC_ALPHA),
    }
}

/// F-117: separable shader mode index (mirrors the Vulkan/WebGPU
/// sep pipeline) or None for Porter-Duff modes.
fn sep_mode_index(m: bitras_core::scene::BlendMode) -> Option<i32> {
    use bitras_core::scene::BlendMode as B;
    Some(match m {
        B::Multiply => 0,
        B::Screen => 1,
        B::Overlay => 2,
        B::Darken => 3,
        B::Lighten => 4,
        B::ColorDodge => 5,
        B::ColorBurn => 6,
        B::HardLight => 7,
        B::SoftLight => 8,
        B::Difference => 9,
        B::Exclusion => 10,
        B::Hue => 11,
        B::Saturation => 12,
        B::Color => 13,
        B::Luminosity => 14,
        _ => return None,
    })
}

impl RenderBackend for OpenGLBackend {
    fn begin_frame(&mut self) {
        self.reset_frame_state();
        // SAFETY: live GL context; prune only deletes owned cached textures.
        unsafe { self.prune_image_caches() };
        if self.text.atlas_repack_pending {
            self.text.atlas_repack_pending = false;
            self.text.reset_atlases(&self.gl);
        }
        // SAFETY: Valid GL context is current; FBO is initialized.
        unsafe {
            self.bind_surface();
            self.gl.clear_color(0.0, 0.0, 0.0, 0.0);
            // Stencil must be cleared too: clip paths live in the FBO, and a
            // stale mask would clip the new frame to the previous frame's
            // path. Reset the write mask first -- a frame that ended while a
            // clip was active left it at 0x00, which would mask the clear.
            self.gl.stencil_mask(0xFF);
            self.gl.disable(glow::STENCIL_TEST);
            self.gl
                .clear(glow::COLOR_BUFFER_BIT | glow::STENCIL_BUFFER_BIT);
            self.enable_blend();
        }
    }

    fn begin_frame_opaque(&mut self) {
        // The caller's first command covers the whole surface opaquely, so the
        // color clear is redundant (a full-surface GPU pass saved). The
        // stencil still has to be reset for the clip paths.
        self.reset_frame_state();
        // SAFETY: live GL context; prune only deletes owned cached textures.
        unsafe { self.prune_image_caches() };
        if self.text.atlas_repack_pending {
            self.text.atlas_repack_pending = false;
            self.text.reset_atlases(&self.gl);
        }
        // SAFETY: Valid GL context is current; FBO is initialized.
        unsafe {
            self.bind_surface();
            self.gl.stencil_mask(0xFF);
            self.gl.disable(glow::STENCIL_TEST);
            self.gl.clear(glow::STENCIL_BUFFER_BIT);
            self.enable_blend();
        }
    }

    fn end_frame(&mut self) {
        // SAFETY: Valid GL context is current; flushing and unbinding FBO.
        unsafe {
            // At most one material's geometry is left pending (just-in-time
            // flushes in execute() keep the invariant); flush both to be safe.
            self.flush();
            self.flush_text();
            self.gl.disable(glow::BLEND);
            self.gl.disable(glow::SCISSOR_TEST);
            self.gl.bind_framebuffer(glow::FRAMEBUFFER, None);
            self.active_damage = None;
        }
    }

    fn execute(&mut self, commands: &[RenderCommand]) {
        // F-110: maintain the running command hash only when this
        // stream contains glass/backdrop ops (their cache keys
        // prefix-hash the commands drawn before them).
        let track_hash = commands.iter().any(|c| {
            matches!(
                c,
                RenderCommand::DrawGlass { .. }
                    | RenderCommand::DrawLitGlass { .. }
                    | RenderCommand::BackdropFilter { .. }
            )
        });
        self.cmd_hash = if track_hash { 0xcbf29ce484222325 } else { 0 };
        // F-028 partial damage: confine rasterization to the damage bbox
        // for this pass (previous frame's pixels outside survive in the
        // FBO). Scissor is independent of the stencil clip stack above.
        self.active_damage = self.damage_bbox.take();
        // SAFETY: Valid GL context is current.
        unsafe {
            self.apply_scissor();
        }
        // Damage culling: skip emitting commands whose bounds miss
        // the damage bbox (state commands with no bounds always run).
        // The glass prefix hash still advances over culled commands.
        let damage_bounds: Option<Vec<Option<Rect>>> = self
            .active_damage
            .is_some()
            .then(|| bitras_core::render_graph::command_bounds(commands));
        for (idx, cmd) in commands.iter().enumerate() {
            if let Some(bounds) = &damage_bounds {
                if let Some(r) = bounds[idx] {
                    let bb = self.active_damage.expect("damage bounds imply bbox");
                    let (x0, y0) = (bb.x, bb.y);
                    let (x1, y1) = (bb.x + bb.width, bb.y + bb.height);
                    if !(matches!(
                        cmd,
                        RenderCommand::DrawTextRunOnPath { .. }
                            | RenderCommand::DrawSvg { .. }
                            | RenderCommand::DrawGlass { .. }
                            | RenderCommand::DrawLitGlass { .. }
                            | RenderCommand::BackdropFilter { .. }
                            | RenderCommand::DrawShadow { .. }
                    ) || (r.x - 4.0 < x1
                        && r.x + r.width + 4.0 > x0
                        && r.y - 4.0 < y1
                        && r.y + r.height + 4.0 > y0))
                    {
                        if track_hash {
                            self.cmd_hash =
                                bitras_core::command::hash_render_command(self.cmd_hash, cmd);
                        }
                        continue;
                    }
                }
            }
            match cmd {
                RenderCommand::FillRect {
                    rect,
                    color,
                    border_radius,
                } => {
                    // SAFETY: Valid GL context is current.
                    let t0 = Instant::now();
                    unsafe {
                        self.flush_pending_text();
                        self.render_fill_rect(rect, color, *border_radius);
                    }
                    self.rect_us += t0.elapsed().as_micros() as u64;
                }
                RenderCommand::FillGradient {
                    rect,
                    gradient,
                    border_radius,
                } => {
                    // SAFETY: Valid GL context is current.
                    let t0 = Instant::now();
                    unsafe {
                        self.flush_pending_text();
                        self.render_fill_gradient(rect, gradient, *border_radius);
                    }
                    self.rect_us += t0.elapsed().as_micros() as u64;
                }
                RenderCommand::FillGradientTransformed {
                    rect,
                    gradient,
                    border_radius,
                    transform,
                } => {
                    // SAFETY: Valid GL context is current.
                    let t0 = Instant::now();
                    unsafe {
                        self.flush_pending_text();
                        self.render_fill_gradient_transformed(
                            rect,
                            gradient,
                            *border_radius,
                            transform,
                        );
                    }
                    self.rect_us += t0.elapsed().as_micros() as u64;
                }
                RenderCommand::StrokeRect {
                    rect,
                    color,
                    width,
                    border_radius,
                } => {
                    // SAFETY: Valid GL context is current.
                    let t0 = Instant::now();
                    unsafe {
                        self.flush_pending_text();
                        self.render_stroke_rect(rect, color, *width, *border_radius);
                    }
                    self.border_us += t0.elapsed().as_micros() as u64;
                }
                RenderCommand::DrawShadow { rect, shadow } => {
                    // SAFETY: Valid GL context is current.
                    unsafe {
                        self.flush_pending_text();
                        self.render_shadow(rect, shadow);
                    }
                }

                // F-124: named-surface boundary/draw.
                RenderCommand::PushSurface { slot } => {
                    // SAFETY: Valid GL context is current.
                    unsafe {
                        self.push_surface(*slot);
                    }
                }
                RenderCommand::PopSurface => {
                    // SAFETY: Valid GL context is current.
                    unsafe {
                        self.pop_surface();
                    }
                }
                RenderCommand::DrawSurface { slot } => {
                    // SAFETY: Valid GL context is current.
                    unsafe {
                        self.draw_surface(*slot);
                    }
                }
                // F-123: user WGSL custom shader (naga-validated
                // at first draw; invalid modules skip).
                RenderCommand::DrawCustomShader {
                    rect,
                    wgsl,
                    uniforms,
                } => {
                    // SAFETY: Valid GL context is current.
                    unsafe {
                        self.flush_pending_text();
                        self.draw_custom_shader(rect, wgsl, uniforms);
                    }
                }
                RenderCommand::DrawGlass {
                    rect,
                    blur_radius,
                    tint,
                    border_radius,
                } => {
                    // SAFETY: Valid GL context is current.
                    unsafe {
                        self.flush_pending_text();
                        self.render_glass(rect, *blur_radius, tint, *border_radius);
                    }
                }
                RenderCommand::DrawLitGlass {
                    rect,
                    blur_radius,
                    tint,
                    border_radius,
                    optics,
                    fluence_grid,
                    glass_lights,
                } => {
                    // SAFETY: Valid GL context is current.
                    unsafe {
                        self.flush_pending_text();
                        self.render_lit_glass(
                            rect,
                            *blur_radius,
                            tint,
                            *border_radius,
                            optics,
                            fluence_grid.as_ref(),
                            glass_lights,
                        );
                    }
                }
                // F-064: backdrop filter = glass pipeline with
                // transparent tint and zero fresnel edge.
                RenderCommand::BackdropFilter {
                    rect,
                    blur_radius,
                    border_radius,
                } => {
                    // SAFETY: Valid GL context is current.
                    unsafe {
                        self.flush_pending_text();
                        self.render_glass_edge(
                            rect,
                            *blur_radius,
                            &bitras_core::color::Color::rgba(0.0, 0.0, 0.0, 0.0),
                            *border_radius,
                            0.0,
                        );
                    }
                }
                RenderCommand::DrawImage {
                    rect,
                    handle,
                    opacity,
                    rotation,
                    filter,
                    uv_rect,
                } => {
                    // SAFETY: Valid GL context is current.
                    unsafe {
                        self.flush_pending_text();
                        self.render_image(rect, handle, *opacity, *rotation, *filter, *uv_rect);
                    }
                }
                RenderCommand::DrawTextRun {
                    text,
                    rect,
                    font,
                    font_size,
                    color,
                    horizontal_align,
                    vertical_align,
                    direction,
                    line_height,
                    wrapping,
                    letter_spacing,
                    ellipsize,
                    spans,
                    fill_gradient,
                    sdf,
                    hinting,
                    pattern_fill,
                } => {
                    // SAFETY: Valid GL context is current; fill geometry
                    // preceding this text must hit the screen first.
                    self.flush_pending_fills();
                    let t0 = Instant::now();
                    self.render_text_run(
                        text,
                        *rect,
                        font,
                        *font_size,
                        *color,
                        *horizontal_align,
                        *vertical_align,
                        *direction,
                        *line_height,
                        *wrapping,
                        *letter_spacing,
                        *ellipsize,
                        spans,
                        self.active_transform(),
                        fill_gradient.as_ref(),
                        *sdf,
                        *hinting,
                        *pattern_fill,
                        None,
                    );
                    self.text_shape_us += t0.elapsed().as_micros() as u64;
                }
                // F-131: text on a path (per-glyph arc placement).
                RenderCommand::DrawTextRunOnPath {
                    text,
                    rect,
                    font,
                    font_size,
                    color,
                    path,
                    start_offset,
                    right_side,
                } => {
                    self.flush_pending_fills();
                    let t0 = Instant::now();
                    self.render_text_run(
                        text,
                        *rect,
                        font,
                        *font_size,
                        *color,
                        bitras_core::scene::TextAlign::Left,
                        bitras_core::scene::VerticalAlign::Baseline,
                        bitras_core::scene::TextDirection::Auto,
                        None,
                        bitras_core::scene::TextWrap::None,
                        0.0,
                        bitras_core::scene::EllipsizeMode::Off,
                        &[],
                        self.active_transform(),
                        None,
                        false,
                        bitras_core::scene::TextHinting::Default,
                        None,
                        Some((path, *start_offset, *right_side)),
                    );
                    self.text_shape_us += t0.elapsed().as_micros() as u64;
                }
                RenderCommand::FillPath { path, color, rule } => {
                    // SAFETY: Valid GL context is current.
                    let t0 = Instant::now();
                    let path = Self::with_active_transform(path, self.active_transform());
                    unsafe {
                        self.flush_pending_text();
                        self.render_fill_path(&path, color, *rule);
                    }
                    self.rect_us += t0.elapsed().as_micros() as u64;
                }
                RenderCommand::StrokePath { path, stroke } => {
                    // Tessellation stays in local space (width,
                    // dash and miter semantics); the active
                    // transform is applied to emitted outline
                    // points inside `render_stroke_path`, matching
                    // the software/vello stroke-under-transform
                    // behavior.
                    // SAFETY: Valid GL context is current.
                    let t0 = Instant::now();
                    unsafe {
                        self.flush_pending_text();
                        self.render_stroke_path(path, stroke);
                    }
                    self.border_us += t0.elapsed().as_micros() as u64;
                }
                RenderCommand::DrawSvg {
                    rect,
                    document,
                    rotation,
                } => {
                    // WP-04 root clip: exact stencil polygon when
                    // no ancestor clip is active (restore is a
                    // full reset to the known-clean state);
                    // otherwise the destination bbox scissor,
                    // which nests with any active clip (exact for
                    // axis-aligned rects; the scratch-cache path
                    // is already rect-bounded). Queued vertices
                    // rasterize at flush, so flush while the
                    // temp clip is active, then restore it.
                    let active = self.active_transform();
                    let clip_path = Self::svg_destination_path(rect, *rotation, active);
                    let use_stencil = clip_path.as_ref().is_some_and(|path| {
                        Self::axis_aligned_rect(path).is_none()
                            && self.clip_depth == 0
                            && self.clip_rects.is_empty()
                    });
                    let scissor = if use_stencil {
                        None
                    } else {
                        Self::svg_scissor_bbox(rect, *rotation, active)
                    };
                    // SAFETY: Valid GL context is current.
                    unsafe {
                        self.flush_pending_text();
                        if use_stencil {
                            // `set_clip_path_op` flushes pending
                            // geometry under the previous state.
                            if let Some(path) = clip_path.as_ref() {
                                self.set_clip_path_op(
                                    path,
                                    bitras_core::scene::ClipRule::NonZero,
                                    bitras_core::scene::ClipCombine::Intersect,
                                );
                            }
                            self.draw_svg_cached(rect, document, *rotation);
                            self.flush();
                            self.reset_clip_path();
                        } else {
                            // Pending geometry from earlier
                            // commands must rasterize under the
                            // previous clip state, before the SVG
                            // scissor narrows it.
                            self.flush();
                            if let Some(bbox) = scissor {
                                self.clip_rects.push(bbox);
                                self.apply_scissor();
                            }
                            self.draw_svg_cached(rect, document, *rotation);
                            if scissor.is_some() {
                                self.flush();
                                self.clip_rects.pop();
                                self.apply_scissor();
                            }
                        }
                    }
                }
                RenderCommand::PushTransform { matrix } => {
                    let composed = match self.active_transform() {
                        Some(parent) => Self::compose_transform(parent, *matrix),
                        None => *matrix,
                    };
                    self.transform_stack.push(composed);
                }
                RenderCommand::PushLayer {
                    opacity,
                    blend,
                    blur,
                    offset,
                    morphology,
                    convolve,
                    turbulence,
                    displacement,
                    lighting,
                    mask_style,
                    rect,
                } => {
                    // SAFETY: Valid GL context is current.
                    unsafe {
                        self.push_layer(
                            *opacity,
                            *blend,
                            *blur,
                            *offset,
                            *morphology,
                            convolve.map(|c| c.sanitized()),
                            turbulence.map(|t| t.sanitized()),
                            displacement.map(|d| d.sanitized()),
                            *lighting,
                            *mask_style,
                            *rect,
                        );
                    }
                }
                RenderCommand::PopLayer => {
                    // SAFETY: Valid GL context is current.
                    unsafe {
                        self.pop_layer();
                    }
                }
                RenderCommand::PushMask { alpha } => {
                    // SAFETY: Valid GL context is current.
                    unsafe {
                        self.push_mask(*alpha);
                    }
                }
                RenderCommand::PopMask => {
                    // SAFETY: Valid GL context is current.
                    unsafe {
                        self.pop_mask();
                    }
                }
                RenderCommand::PopTransform => {
                    self.transform_stack.pop();
                }
                RenderCommand::SetClipPath { path, rule, op } => {
                    // SAFETY: Valid GL context is current. Clip state changes
                    // apply from here on; any prior geometry (fills AND text)
                    // must already be on screen.
                    unsafe {
                        self.flush_pending_text();
                        self.set_clip_path_op(path, *rule, *op);
                    }
                    self.clip_commands += 1;
                }
                RenderCommand::ResetClipPath => {
                    // SAFETY: Valid GL context is current.
                    unsafe {
                        self.flush_pending_text();
                        self.reset_clip_path();
                    }
                    self.clip_commands += 1;
                }
            }
            if track_hash {
                self.cmd_hash = bitras_core::command::hash_render_command(self.cmd_hash, cmd);
            }
        }
        // NOTE: the scissor stays enabled until end_frame's flushes are
        // done -- queued vertices only rasterize there. end_frame disables
        // SCISSOR_TEST after flushing.
    }

    fn resize(&mut self, width: u32, height: u32) {
        if width == self.width && height == self.height {
            return;
        }
        if width > self.max_surface_dim || height > self.max_surface_dim {
            bitras_core::bitras_warn!(
                "bitras opengl: resize rejected {}x{} (device max {})",
                width,
                height,
                self.max_surface_dim
            );
            return;
        }
        if surface_byte_len(width, height).is_none() {
            bitras_core::bitras_warn!("bitras opengl: resize rejected: frame bytes overflow");
            return;
        }
        let old = (self.width, self.height);
        self.width = width;
        self.height = height;
        // F-032: pooled layer scratches are sized to the old surface; their
        // `Drop` deletes the GL objects.
        self.layer_pool.clear();
        self.svg_raster_cache.clear();
        self.surface_pool.clear();
        self.surface_depths.clear();
        self.surface_rects.clear();
        for (_, _, tex, fbo) in self.glass_cache.drain(..) {
            // SAFETY: handles owned by the drained cache entry on the live
            // context.
            unsafe {
                self.gl.delete_texture(tex);
                self.gl.delete_framebuffer(fbo);
            }
        }
        debug_assert!(self.layer_stack.is_empty());
        self.layer_stack.clear();
        self.mask_stack.clear();
        self.pending_mask = None;
        self.layer_targets.clear();
        self.layer_targets.push(self.fbo);
        // SAFETY: live context; setup_fbo reallocates the main FBO textures.
        let res = unsafe { self.setup_fbo() };
        if let Err(e) = res {
            // Keep the previous dimensions and restore a consistent FBO.
            self.width = old.0;
            self.height = old.1;
            // SAFETY: live context.
            if let Err(e2) = unsafe { self.setup_fbo() } {
                bitras_core::bitras_warn!("bitras opengl: restoring FBO after failed resize: {e2}");
            }
            bitras_core::bitras_warn!("bitras opengl: resize FBO incomplete: {e}");
        }
    }

    fn surface_size(&self) -> (u32, u32) {
        (self.width, self.height)
    }

    fn pixels(&self) -> (u32, u32, Vec<u8>) {
        (self.width, self.height, self.pixels())
    }
}

// G12: OpenGL already fits the compositor's surface contract -- the only piece
// that futures need to provide is a making-current glow context (EGL/glutin) to
// construct the backend. Fonts are composed per text run inside the text
// subsystem, drawing from the single process-wide font system (M1 box). Since
// M1, `load_font_data` registers into that box so third-party faces reach GL
// (GL reads everything else it needs from the font descriptor each run).
impl BackendSurface for OpenGLBackend {
    fn name(&self) -> &'static str {
        "BITRAS Render (OpenGL)"
    }

    fn load_font_data(&mut self, data: &[u8]) {
        let _ = bitras_fonts::load_font_data(data.to_vec());
    }

    fn take_frame_timing(&mut self) -> FrameTiming {
        // Phase-3 root fix: GL previously reported all zeros. Accumulators are
        // reset in begin_frame; this drains them into a real FrameTiming.
        let reg_now = bitras_core::image_store::registrations_total();
        let evi_now = bitras_core::image_store::store_evictions_total();
        let registrations_delta = reg_now.saturating_sub(self.prev_registrations);
        let store_evictions_delta = evi_now.saturating_sub(self.prev_store_evictions);
        self.prev_registrations = reg_now;
        self.prev_store_evictions = evi_now;
        let layout_hits = std::mem::take(&mut self.text.layout_cache_hits);
        let layout_misses = std::mem::take(&mut self.text.layout_cache_misses);
        let swash_calls = std::mem::take(&mut self.text.swash_calls);
        FrameTiming {
            rect_us: std::mem::take(&mut self.rect_us),
            border_us: std::mem::take(&mut self.border_us),
            text_shape_us: std::mem::take(&mut self.text_shape_us),
            swash_us: std::mem::take(&mut self.text.swash_us),
            blit_us: std::mem::take(&mut self.text.blit_us),
            glyph_count: std::mem::take(&mut self.text.glyph_count),
            swash_calls,
            cache_hits: std::mem::take(&mut self.text.cache_hits),
            cache_misses: std::mem::take(&mut self.text.cache_misses),
            layout_cache_hits: layout_hits,
            layout_cache_misses: layout_misses,
            shape_calls: std::mem::take(&mut self.text.shape_calls),
            shape_hits: layout_hits,
            layout_calls: layout_hits + layout_misses,
            layout_hits,
            raster_calls: swash_calls as u64,
            blit_calls: std::mem::take(&mut self.text.blit_calls),
            atlas_drops: std::mem::take(&mut self.text.atlas_drops),
            cache_evictions: std::mem::take(&mut self.text.cache_evictions),
            registrations: registrations_delta,
            store_evictions: store_evictions_delta,
            glyph_cache_entries: self.text.glyph_cache.len(),
            clip_commands: std::mem::take(&mut self.clip_commands),
            ..FrameTiming::default()
        }
    }

    fn copy_framebuffer(&self, dst: &mut [u8]) -> bool {
        if surface_byte_len(self.width, self.height) != Some(dst.len()) {
            return false;
        }
        // G1: read straight into the caller's buffer (no intermediate Vec).
        // SAFETY: FBO read helper requires current context and exact size.
        unsafe { self.read_pixels_into(dst, glow::RGBA) };
        true
    }

    fn copy_framebuffer_bgra(&self, dst: &mut [u8]) -> bool {
        if surface_byte_len(self.width, self.height) != Some(dst.len()) {
            return false;
        }
        // GL can emit BGRA directly, so the present path needs neither the
        // intermediate RGBA buffer nor a second R<->B pass.
        // SAFETY: FBO is bound by the helper; `dst` is exactly one frame.
        unsafe { self.read_pixels_into(dst, glow::BGRA) };
        true
    }

    /// F-028 partial damage: skip the color clear (`begin_frame_opaque`
    /// still clears stencil + frame state) and scissor the execute pass
    /// to the damage union bbox.
    fn begin_frame_damage(&mut self, damage: &[Rect]) -> bool {
        self.begin_frame_opaque();
        let mut bbox: Option<Rect> = None;
        for r in damage {
            if r.width <= 0.0 || r.height <= 0.0 {
                continue;
            }
            bbox = Some(match bbox {
                None => *r,
                Some(b) => {
                    let x0 = b.x.min(r.x);
                    let y0 = b.y.min(r.y);
                    let x1 = (b.x + b.width).max(r.x + r.width);
                    let y1 = (b.y + b.height).max(r.y + r.height);
                    Rect::new(x0, y0, x1 - x0, y1 - y0)
                }
            });
        }
        match bbox {
            Some(bb) => {
                self.damage_bbox = Some(bb);
                true
            }
            None => false,
        }
    }

    /// Translucent-background damage (iced parity): zero the damage
    /// bbox to transparent before the repaint so translucent content
    /// composites over transparency instead of stale pixels. The
    /// scissor clear uses the same effective rect as execute's
    /// damage scissor. Outside damage keeps the previous frame.
    fn begin_frame_damage_with_background(
        &mut self,
        damage: &[Rect],
        background_translucent: bool,
    ) -> bool {
        let honored = self.begin_frame_damage(damage);
        if honored && background_translucent {
            // SAFETY: valid GL context is current and the main FBO
            // is bound by begin_frame_opaque above.
            unsafe {
                self.active_damage = self.damage_bbox;
                self.apply_scissor();
                self.gl.clear_color(0.0, 0.0, 0.0, 0.0);
                self.gl.clear(glow::COLOR_BUFFER_BIT);
                self.active_damage = None;
                self.gl.disable(glow::SCISSOR_TEST);
            }
        }
        honored
    }

    fn copy_framebuffer_bgra_region(
        &self,
        dst: &mut [u8],
        surface_w: u32,
        surface_h: u32,
        rect: Rect,
    ) -> bool {
        if surface_byte_len(self.width, self.height) != Some(dst.len())
            || surface_w != self.width
            || surface_h != self.height
        {
            return self.copy_framebuffer_bgra(dst);
        }
        let w = self.width as usize;
        let h = self.height as usize;
        let x0 = (rect.x.floor().max(0.0)) as usize;
        let y0 = (rect.y.floor().max(0.0)) as usize;
        let x1 = ((rect.x + rect.width).ceil().max(0.0) as usize).min(w);
        let y1 = ((rect.y + rect.height).ceil().max(0.0) as usize).min(h);
        if x1 <= x0 || y1 <= y0 {
            return true;
        }
        let rw = (x1 - x0) as i32;
        let rh = (y1 - y0) as i32;
        // GL origin is bottom-left: the region's first GL row is surface_h
        // minus the region's bottom edge.
        let gl_y = self.height as i32 - y1 as i32;
        let bytes = (rw as usize) * (rh as usize) * 4;
        let mut scratch = self.readback_scratch.borrow_mut();
        if scratch.len() != bytes {
            scratch.resize(bytes, 0);
        }
        let tmp: &mut [u8] = &mut scratch[..bytes];
        // SAFETY: FBO bound by the helper pattern below; tmp sized exactly.
        unsafe {
            self.gl.bind_framebuffer(glow::FRAMEBUFFER, Some(self.fbo));
            self.gl.read_pixels(
                x0 as i32,
                gl_y,
                rw,
                rh,
                glow::BGRA,
                glow::UNSIGNED_BYTE,
                glow::PixelPackData::Slice(Some(tmp)),
            );
        }
        // GL rows are bottom-up; dst rows are top-down at full stride.
        for row in 0..rh as usize {
            let src_row = (rh as usize - 1 - row) * rw as usize * 4;
            let dst_row = ((y0 + row) * w + x0) * 4;
            dst[dst_row..dst_row + rw as usize * 4]
                .copy_from_slice(&tmp[src_row..src_row + rw as usize * 4]);
        }
        true
    }

    fn encode_frame_png(&self) -> Option<Vec<u8>> {
        // `pixels()` already returns a top-left-origin visual buffer.
        let (w, h) = (self.width as usize, self.height as usize);
        let px = self.pixels();
        let mut out = Vec::new();
        {
            let mut enc_builder = png::Encoder::new(&mut out, w as u32, h as u32);
            enc_builder.set_color(png::ColorType::Rgba);
            enc_builder.set_depth(png::BitDepth::Eight);
            let mut writer = enc_builder.write_header().ok()?;
            writer.write_image_data(&px).ok()?;
        }
        Some(out)
    }

    /// F-151: GPU present -- blit the frame FBO straight into the current EGL
    /// window surface's default framebuffer. No CPU readback and no row flip:
    /// both framebuffers use GL's bottom-up layout, and the shader projection
    /// already puts scene row 0 at the top of the viewport.
    fn blit_to_default_framebuffer(&self, width: u32, height: u32) -> bool {
        if width == 0 || height == 0 || self.width == 0 || self.height == 0 {
            return false;
        }
        // SAFETY: Valid GL context is current; `self.fbo` is complete and its
        // color attachment matches the backend surface size.
        unsafe {
            self.gl
                .bind_framebuffer(glow::READ_FRAMEBUFFER, Some(self.fbo));
            self.gl.bind_framebuffer(glow::DRAW_FRAMEBUFFER, None);
            self.gl.blit_framebuffer(
                0,
                0,
                self.width as i32,
                self.height as i32,
                0,
                0,
                width as i32,
                height as i32,
                glow::COLOR_BUFFER_BIT,
                glow::NEAREST,
            );
            self.gl.bind_framebuffer(glow::FRAMEBUFFER, None);
            // D-6: report a failed blit so the compositor falls back to the
            // copy path instead of swapping an unwritten default framebuffer.
            self.gl.get_error() == glow::NO_ERROR
        }
    }

    fn new_offscreen(&self, width: u32, height: u32) -> Option<Box<dyn BackendSurface>> {
        // B-010: a second backend over the same current GL context, with its
        // own FBO/programs. It is dropped (and deletes them) after the
        // compositor reads the screenshot; the live surface is untouched and
        // the next begin_frame rebinds its own FBO/viewport.
        Self::new_shared(Rc::clone(&self.gl), width, height)
            .ok()
            .map(|backend| Box::new(backend) as Box<dyn BackendSurface>)
    }
}

impl Drop for OpenGLBackend {
    fn drop(&mut self) {
        // SAFETY: Drop deletes only handles owned by self, exactly once; the EGL context outlives the backend (host teardown order in the compositor).
        unsafe {
            self.gl.delete_program(self.program);
            self.gl.delete_program(self.shadow.blur_program);
            self.gl.delete_program(self.shadow.comp_program);
            self.gl.delete_program(self.glass_program);
            self.gl.delete_program(self.lit_glass_program);
            self.gl.delete_program(self.phys_glass_program);
            self.gl.delete_program(self.phys_down_program);
            if let Some((_, _, tex)) = self.phys_backdrop_tex.take() {
                self.gl.delete_texture(tex);
            }
            if let Some(tex) = self.phys_pyramid_tex.take() {
                self.gl.delete_texture(tex);
            }
            for fb in self.phys_pyramid_fbos.drain(..) {
                self.gl.delete_framebuffer(fb);
            }
            if let Some(tex) = self.lit_fluence_tex.take() {
                self.gl.delete_texture(tex);
            }
            self.gl.delete_program(self.mask_program);
            self.gl.delete_program(self.kawase_program);
            self.gl.delete_program(self.filter_program);
            self.gl.delete_program(self.arith_program);
            self.gl.delete_program(self.sep_program);
            for (_, entry) in self.custom_programs.drain() {
                if let Some((prog, user_ub, frame_ub)) = entry {
                    self.gl.delete_program(prog);
                    self.gl.delete_buffer(user_ub);
                    self.gl.delete_buffer(frame_ub);
                }
            }
            self.gl.delete_vertex_array(self.custom_vao);
            self.gl.delete_vertex_array(self.vao);
            self.gl.delete_buffer(self.vbo);
            self.gl.delete_texture(self.white_tex);
            self.gl.delete_texture(self.fbo_tex);
            self.gl.delete_renderbuffer(self.fbo_stencil);
            self.gl.delete_texture(self.shadow.blur_tex_a);
            self.gl.delete_texture(self.shadow.blur_tex_b);
            self.gl.delete_framebuffer(self.fbo);
            self.gl.delete_framebuffer(self.shadow.blur_fbo);
            if let Some(tex) = self.text.atlas.tex.take() {
                self.gl.delete_texture(tex);
            }
            if let Some(tex) = self.text.color_atlas.tex.take() {
                self.gl.delete_texture(tex);
            }
            for entry in self.image_atlases.drain(..).flatten() {
                self.gl.delete_texture(entry.0);
            }
            self.image_atlas_map.clear();
            for (tex, _, _) in self.image_textures.drain().map(|(_, v)| v) {
                self.gl.delete_texture(tex);
            }
            self.image_texture_bytes = 0;
            for (_, _, scratch) in self.svg_raster_cache.drain(..) {
                drop(scratch);
            }
            for slot in self.surface_pool.drain(..).flatten() {
                drop(slot);
            }
            self.surface_depths.clear();
            self.surface_rects.clear();
            for (_, _, tex, fbo) in self.glass_cache.drain(..) {
                self.gl.delete_texture(tex);
                self.gl.delete_framebuffer(fbo);
            }
            self.layer_pool.clear();
            self.layer_stack.clear();
            self.mask_stack.clear();
            self.pending_mask = None;
        }
    }
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests;
