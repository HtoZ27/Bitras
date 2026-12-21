//! WGSL shaders for the Vulkan backend + runtime SPIR-V compilation.
//!
//! The sources mirror `webgpu/src/shaders.rs` (same group/binding layout:
//! group 0 = uniform slot, texture, sampler) and are compiled at pipe build
//! time with `naga` `wgsl-in` -> `spv-out` -- the exact path wgpu itself uses,
//! proven on software and discrete drivers alike. (An earlier GLSL version
//! died to two `naga` 30.0.1 `glsl-in` gaps: no `push_constant`, no combined
//! `sampler2D`; WGSL sidesteps both.)
//!
//! ash needs SPIR-V words; [`compile_wgsl`] is pure CPU (no GPU needed), so a
//! shader typo fails fast and deterministically in unit tests.

/// Fullscreen-triangle vertex shader; `v_uv` (0,0) is the top-left texel.
pub const FULLSCREEN_VERT_WGSL: &str = concat!(
    r###"
struct VsOut {
    @builtin(position) pos: vec4<f32>,
    @location(0) uv: vec2<f32>,
};
@vertex
"###,
    include_str!("../../../wgsl/fragments/fullscreen.wgsl"),
);

/// Kawase 9-tap blur; slot block is `vec2 texel + float offset` (16 bytes
/// with padding). Slots live in a dynamic uniform buffer (see `frame.rs`).
pub const KAWASE_FRAG_WGSL: &str = concat!(
    r###"
struct PassUniforms {
    texel: vec2<f32>,
    offset: f32,
};
@group(0) @binding(0) var<uniform> u_params: PassUniforms;
@group(0) @binding(1) var u_src: texture_2d<f32>;
@group(0) @binding(2) var u_src_sampler: sampler;

@fragment
"###,
    include_str!("../../../wgsl/fragments/kawase_pass.wgsl"),
);

/// SDF rounded-box + tint + grade composite; slot block is 80 bytes
/// (`rect`, `tint`, `params=(legacy radius, texel_x, texel_y, grade)`,
/// `surface`, `radius=[TL,TR,BR,BL]`).
pub const COMP_FRAG_WGSL: &str = concat!(
    r###"
struct CompUniforms {
    rect: vec4<f32>,
    tint: vec4<f32>,
    params: vec4<f32>,
    surface: vec4<f32>,
    radius: vec4<f32>,
};
@group(0) @binding(0) var<uniform> u: CompUniforms;
@group(0) @binding(1) var u_src: texture_2d<f32>;
@group(0) @binding(2) var u_smp: sampler;

"###,
    include_str!("../../../wgsl/fragments/sd_rounded_box.wgsl"),
    r###"
@fragment
"###,
    r###"fn composite(@location(0) uv: vec2<f32>) -> @location(0) vec4<f32> {
    // G5: the fullscreen triangle emits uv.y=1 at the top row while `rect`
    // is y-down screen space -- unmirror px so each screen corner gets its own
    // radius (content sampling keeps `uv`: the ping-ponged source is flipped
    // the same way, so content stays put; only the SDF cut was mirrored).
    let px = vec2(uv.x * u.surface.x, (1.0 - uv.y) * u.surface.y);
    let center = u.rect.xy + u.rect.zw * 0.5;
    let d = sd_rounded_box(px - center, u.rect.zw * 0.5, u.radius);
    let aa = fwidth(d) * 1.5 + 1e-4;
    let alpha = 1.0 - smoothstep(-aa, aa, d);
    if (alpha <= 0.003) { discard; }
    let back = textureSample(u_src, u_smp, uv);
    let g = u.params.w;
    let graded = back.rgb * (1.0 + 0.06 * g) + vec3(0.012, 0.006, 0.0) * g;
    var rgb = graded * (1.0 - u.tint.a) + u.tint.rgb * u.tint.a;
    // Glass over nothing is only its tint: fold the backdrop alpha in
    // (software/OpenGL use `tint.a + backdrop.a * (1 - tint.a)`), otherwise a
    // translucent tint becomes opaque on a transparent frame.
    var out_a = u.tint.a + back.a * (1.0 - u.tint.a);
    // Fresnel rim: soft 3px bevel inside the edge (Raven `1 + d/bevel`); the
    // light also raises alpha so the rim survives over a transparent frame.
    let line = clamp(1.0 + d / 3.0, 0.0, 1.0);
    let e = 0.35 * u.surface.z * alpha * line;
    rgb = rgb + (vec3<f32>(1.0) - rgb) * e;
    out_a = out_a + (1.0 - out_a) * e;
    return vec4(rgb, out_a * alpha);
}
"###,
);

/// Lit-glass composite: same SDF/tint pipeline as [`COMP_FRAG_WGSL`]
/// plus a packed fluence grid (binding 3), glass optics, and
/// Beer-Lambert absorption. Uniforms are 144 bytes:
/// `rect`, `tint`, `params`, `surface`, `radius`, `opt0`, `opt1`,
/// `opt2`, `mode_pad` -- the first 80 bytes mirror `CompUniforms`, the
/// rest carry the lit-glass terms from `core::lighting`. `surface.z`
/// remains the fresnel flag (always 1 here); `opt2.w` selects legacy
/// distance rim (0) vs photometric normal Fresnel (1).
pub const LIT_COMP_FRAG_WGSL: &str = concat!(
    r###"
struct LitCompUniforms {
    rect: vec4<f32>,
    tint: vec4<f32>,
    params: vec4<f32>,
    surface: vec4<f32>,
    radius: vec4<f32>,
    opt0: vec4<f32>,
    opt1: vec4<f32>,
    opt2: vec4<f32>,
    mode_pad: vec4<f32>,
};
@group(0) @binding(0) var<uniform> u: LitCompUniforms;
@group(0) @binding(1) var u_src: texture_2d<f32>;
@group(0) @binding(2) var u_smp: sampler;
@group(0) @binding(3) var u_fluence: texture_2d<f32>;

"###,
    include_str!("../../../wgsl/fragments/sd_rounded_box.wgsl"),
    r###"
@fragment
"###,
    r###"fn composite(@location(0) uv: vec2<f32>) -> @location(0) vec4<f32> {
    // G5 unmirror (see COMP_FRAG_WGSL): px is y-down screen space.
    let px = vec2(uv.x * u.surface.x, (1.0 - uv.y) * u.surface.y);
    let center = u.rect.xy + u.rect.zw * 0.5;
    let d = sd_rounded_box(px - center, u.rect.zw * 0.5, u.radius);
    let aa = fwidth(d) * 1.5 + 1e-4;
    let alpha = 1.0 - smoothstep(-aa, aa, d);
    if (alpha <= 0.003) { discard; }
    let photometric = u.opt2.w > 0.5;
    let panel_uv = (px - u.rect.xy) / max(u.rect.zw, vec2<f32>(1.0));
    let fluence = clamp(textureSample(u_fluence, u_smp, clamp(panel_uv, vec2<f32>(0.0), vec2<f32>(1.0))).r * 4.0, 0.0, 4.0);
    var normal = vec3<f32>(0.0, 0.0, 1.0);
    let bevel = u.opt0.y;
    if (photometric && bevel > 0.5 && d > -bevel) {
        let p = px - center;
        let g2 = normalize(p + vec2<f32>(1e-5));
        let edge_t = clamp(d / bevel, -1.0, 0.0);
        let tilt = radians(u.opt1.z) * (1.0 + edge_t);
        normal = normalize(vec3<f32>(g2 * sin(tilt), cos(tilt)));
    }
    // `normal` is computed in y-down screen space while `uv` is the
    // Vulkan fullscreen pass's y-up content space (G5), so the y term
    // flips sign when converting a screen-space offset to a uv offset.
    let n_uv = vec2<f32>(normal.x, -normal.y);
    var sample_uv = uv;
    if (photometric) {
        let edge_w = select(3.0, bevel * (1.0 + u.opt1.x), bevel > 0.5);
        let edge_factor = clamp(1.0 + d / max(edge_w, 1e-4), 0.0, 1.0);
        let shift_px = u.opt0.x * 0.08 * edge_factor;
        let texel = vec2<f32>(1.0 / max(u.surface.x, 1.0), 1.0 / max(u.surface.y, 1.0));
        sample_uv = clamp(uv + n_uv * shift_px * texel, vec2<f32>(0.0), vec2<f32>(1.0));
    }
    var back = textureSample(u_src, u_smp, sample_uv);
    if (photometric && abs(u.opt0.w) > 1e-6) {
        let spread = u.opt0.w * 40.0;
        let texel = vec2<f32>(1.0 / max(u.surface.x, 1.0), 1.0 / max(u.surface.y, 1.0));
        let b0 = textureSample(u_src, u_smp, clamp(sample_uv - n_uv * spread * texel, vec2<f32>(0.0), vec2<f32>(1.0)));
        let b2 = textureSample(u_src, u_smp, clamp(sample_uv + n_uv * spread * texel, vec2<f32>(0.0), vec2<f32>(1.0)));
        back = vec4<f32>(b0.r, back.g, b2.b, back.a);
    }
    var absorbed = back.rgb;
    if (photometric) {
        let travel = u.opt0.x * (1.0 + 0.5 * u.opt1.x);
        absorbed *= exp(-u.opt2.rgb * travel);
    }
    var rgb = absorbed * (1.0 - u.tint.a) + u.tint.rgb * u.tint.a;
    var out_a = u.tint.a + back.a * (1.0 - u.tint.a);
    var rim = 0.0;
    if (photometric) {
        let n = u.opt0.z;
        let f0 = pow((n - 1.0) / (n + 1.0), 2.0);
        let fresnel = f0 + (1.0 - f0) * pow(1.0 - clamp(normal.z, 0.0, 1.0), 5.0);
        rim = clamp(u.opt1.y * fluence * fresnel * 4.0, 0.0, 1.0);
    } else {
        let edge_w = select(3.0, bevel * (1.0 + u.opt1.x), bevel > 0.5);
        let line = clamp(1.0 + d / max(edge_w, 1e-4), 0.0, 1.0);
        rim = clamp(u.opt1.y * fluence * line, 0.0, 1.0);
    }
    let e = rim * u.surface.z * alpha;
    rgb = rgb + (vec3<f32>(1.0) - rgb) * e;
    out_a = out_a + (1.0 - out_a) * e;
    if (photometric) {
        rgb = mix(rgb, vec3<f32>(1.0), u.opt1.x * alpha * 0.25);
    }
    return vec4(rgb, out_a * alpha);
}
"###,
);

/// Full physical slab composite (Vulkan twin of the WebGPU
/// `PHYS_WGSL`): single slab, 64-entry uniform light array, backdrop
/// (binding 1), frost pyramid (2), fluence (3), sampler (4).
/// G5: `p` is unmirrored from the y-up fullscreen uv into y-down
/// screen pixels; all texture reads use y-down fractions so they land
/// on the same texels the image-copy backdrop / flipped downsample
/// store.
pub const PHYS_FRAG_WGSL: &str = r#"
struct GLight { pos: vec4<f32>, color: vec4<f32>, };
struct PhysU {
    size: vec4<f32>,
    misc: vec4<f32>,
    shadow: vec4<f32>,
    a: vec4<f32>,
    b: vec4<f32>,
    r: vec4<f32>,
    p0: vec4<f32>,
    p1: vec4<f32>,
    tint: vec4<f32>,
    lights: array<vec4<f32>, 128>,
};
struct Glass {
    a: vec4<f32>,
    b: vec4<f32>,
    r: vec4<f32>,
    p0: vec4<f32>,
    p1: vec4<f32>,
    tint: vec4<f32>,
};
@group(0) @binding(0) var<uniform> u: PhysU;
@group(0) @binding(1) var backdrop: texture_2d<f32>;
@group(0) @binding(2) var pyramid: texture_2d<f32>;
@group(0) @binding(3) var fluence: texture_2d<f32>;
@group(0) @binding(4) var samp: sampler;
const PI: f32 = 3.14159265;
fn slab() -> Glass {
    return Glass(u.a, u.b, u.r, u.p0, u.p1, u.tint);
}
const CONTINUOUS_K: f32 = 1.52866483;
fn sd_continuous(p: vec2<f32>, half: vec2<f32>, r: f32) -> f32 {
    let e = CONTINUOUS_K * r;
    let q = half - abs(p);
    let v = vec2<f32>(e) - q;
    if (v.x <= 0.0 || v.y <= 0.0) { return max(-q.x, -q.y); }
    let uu = atan2(v.y, v.x) * (4.0 / PI) - 1.0;
    let u2 = uu * uu;
    return length(v) - e * (1.14602295 + u2 * (-0.37573161 + u2 * (0.30796609 - 0.07724354 * u2)));
}
fn sd_rrect(p: vec2<f32>, half: vec2<f32>, r0: f32) -> f32 {
    if (r0 < 0.0) { return sd_continuous(p, half, min(-r0, min(half.x, half.y))); }
    let r = min(r0, min(half.x, half.y));
    let q = abs(p) - half + vec2<f32>(r);
    return min(max(q.x, q.y), 0.0) + length(max(q, vec2<f32>(0.0))) - r;
}
fn smin(a: f32, b: f32, k: f32) -> f32 {
    if (k <= 0.0) { return min(a, b); }
    let h = max(k - abs(a - b), 0.0) / k;
    return min(a, b) - h * h * k * 0.25;
}
fn sdf(g: Glass, p: vec2<f32>) -> f32 {
    let da = sd_rrect(p - (g.a.xy + g.a.zw * 0.5), g.a.zw * 0.5, g.r.x);
    if (g.b.z <= 0.0) { return da; }
    let db = sd_rrect(p - (g.b.xy + g.b.zw * 0.5), g.b.zw * 0.5, g.r.y);
    return mix(smin(da, db, g.r.z), db, g.r.w);
}
fn dome(g: Glass, p: vec2<f32>) -> f32 {
    let half = g.a.zw * 0.5;
    let ri = min(half.x, half.y);
    let dc = sd_rrect(p - (g.a.xy + half), half, ri);
    let x = clamp(-dc / ri, 0.0, 1.0);
    return g.p0.w * g.p1.w * x * x * (3.0 - 2.0 * x) * (1.0 - g.r.w);
}
fn height_d(g: Glass, p: vec2<f32>, d: f32) -> f32 {
    let thick = g.p0.x * g.p1.w;
    let bevel = max(g.p0.y, 1.0);
    let x = clamp(-d / bevel, 0.0, 1.0);
    let prof = sqrt(max(1.0 - (1.0 - x) * (1.0 - x), 0.0));
    return g.p0.z + thick * (0.04 + 0.96 * prof) + dome(g, p);
}
fn height(g: Glass, p: vec2<f32>) -> f32 { return height_d(g, p, sdf(g, p)); }
fn normal_at(g: Glass, p: vec2<f32>) -> vec3<f32> {
    let e = 0.5;
    let hx = height(g, p + vec2<f32>(e, 0.0)) - height(g, p - vec2<f32>(e, 0.0));
    let hy = height(g, p + vec2<f32>(0.0, e)) - height(g, p - vec2<f32>(0.0, e));
    return normalize(vec3<f32>(-hx / (2.0 * e), -hy / (2.0 * e), 1.0));
}
fn fresnel(cos_i: f32, n1: f32, n2: f32) -> f32 {
    let ci = clamp(cos_i, 0.0, 1.0);
    let s2 = (n1 / n2) * (n1 / n2) * (1.0 - ci * ci);
    if (s2 >= 1.0) { return 1.0; }
    let ct = sqrt(1.0 - s2);
    let rs = (n1 * ci - n2 * ct) / (n1 * ci + n2 * ct);
    let rp = (n1 * ct - n2 * ci) / (n1 * ct + n2 * ci);
    return 0.5 * (rs * rs + rp * rp);
}
fn env(d: vec3<f32>) -> vec3<f32> {
    let up = clamp(d.z, 0.0, 1.0);
    var c = mix(vec3<f32>(0.006, 0.007, 0.011), vec3<f32>(0.030, 0.034, 0.046), up);
    let boxd = normalize(vec3<f32>(-0.42, -0.58, 0.70));
    c = c + vec3<f32>(0.85, 0.88, 0.95) * smoothstep(0.80, 0.97, dot(d, boxd)) * 4.0;
    let strip = normalize(vec3<f32>(0.80, 0.10, 0.59));
    c = c + vec3<f32>(0.55, 0.62, 0.80) * smoothstep(0.93, 0.99, dot(d, strip)) * 2.0;
    return c * u.misc.y;
}
fn bspline(uv: vec2<f32>, lod: f32) -> vec3<f32> {
    let dim = vec2<f32>(textureDimensions(pyramid, i32(lod)));
    let st = uv * dim - 0.5;
    let i = floor(st);
    let f = st - i;
    let w0 = (1.0 - f) * (1.0 - f) * (1.0 - f) / 6.0;
    let w1 = (4.0 - 6.0 * f * f + 3.0 * f * f * f) / 6.0;
    let w2 = (1.0 + 3.0 * f + 3.0 * f * f - 3.0 * f * f * f) / 6.0;
    let w3 = f * f * f / 6.0;
    let g0 = w0 + w1;
    let g1 = w2 + w3;
    let h0 = (i + vec2<f32>(-1.0) + w1 / g0 + 0.5) / dim;
    let h1 = (i + vec2<f32>(1.0) + w3 / g1 + 0.5) / dim;
    let a = textureSampleLevel(pyramid, samp, vec2<f32>(h0.x, h0.y), lod).rgb;
    let b = textureSampleLevel(pyramid, samp, vec2<f32>(h1.x, h0.y), lod).rgb;
    let c = textureSampleLevel(pyramid, samp, vec2<f32>(h0.x, h1.y), lod).rgb;
    let d = textureSampleLevel(pyramid, samp, vec2<f32>(h1.x, h1.y), lod).rgb;
    return g0.y * (g0.x * a + g1.x * b) + g1.y * (g0.x * c + g1.x * d);
}
fn ui_at(p: vec2<f32>, radius: f32) -> vec3<f32> {
    let uv = p / u.size.xy;
    let sharp = textureSampleLevel(backdrop, samp, uv, 0.0).rgb;
    if (radius <= 1.0) { return sharp; }
    let lod = clamp(log2(radius) - 1.0, 0.0, u.misc.x - 1.0);
    let l0 = floor(lod);
    let blur = mix(bspline(uv, l0), bspline(uv, min(l0 + 1.0, u.misc.x - 1.0)), lod - l0);
    return mix(sharp, blur, smoothstep(1.0, 3.0, radius));
}
fn fluence_at(q: vec2<f32>) -> vec3<f32> {
    let uv = clamp((q - u.a.xy) / max(u.a.zw, vec2<f32>(1.0)), vec2<f32>(0.0), vec2<f32>(1.0));
    return textureSampleLevel(fluence, samp, uv, 0.0).rgb * 4.0;
}
fn glass_shadow(g: Glass, p: vec2<f32>, d: f32) -> f32 {
    let blur = u.shadow.z;
    let ds = sdf(g, p - u.shadow.xy * g.p1.w);
    let s = 1.0 - smoothstep(-blur, blur * 1.6, ds);
    let contact = 1.0 - smoothstep(0.0, 10.0, d);
    return clamp((s * 0.7 + contact * 0.3) * u.misc.z * g.p1.w, 0.0, 0.9);
}
fn floor_at(g: Glass, q: vec2<f32>, radius: f32) -> vec3<f32> {
    var c = ui_at(q, radius);
    let dq = sdf(g, q);
    let sh = glass_shadow(g, q, dq);
    let flu = fluence_at(q);
    let bevel = max(g.p0.y, 1.0);
    let ring = exp(-pow((-dq - bevel * 0.45) / (bevel * 0.22), 2.0)) * select(0.0, 1.0, dq < 0.0);
    c = c * (1.0 - sh) + (flu * 0.55 + vec3<f32>(0.01)) * ring * u.misc.w * g.p1.w;
    return c;
}
struct Path {
    q: vec2<f32>,
    dir: vec3<f32>,
    len: f32,
    t_out: f32,
    floor: bool,
};
fn trace(g: Glass, p: vec2<f32>, n: vec3<f32>, zt: f32, ior: f32) -> Path {
    var o: Path;
    let v = vec3<f32>(0.0, 0.0, -1.0);
    let r1 = refract(v, n, 1.0 / ior);
    let s = (zt - g.p0.z) / max(-r1.z, 1e-3);
    let pb = p + r1.xy * s;
    let up = vec3<f32>(0.0, 0.0, 1.0);
    let ci = -r1.z;
    let r2 = refract(r1, up, ior);
    if (dot(r2, r2) > 0.0) {
        o.floor = true;
        o.q = pb + r2.xy * (g.p0.z / max(-r2.z, 0.05));
        o.len = s;
        o.t_out = 1.0 - fresnel(ci, ior, 1.0);
        return o;
    }
    let r1b = reflect(r1, up);
    var t = (zt - g.p0.z) / max(r1b.z, 1e-3);
    for (var k = 0; k < 4; k = k + 1) {
        t = (height(g, pb + r1b.xy * t) - g.p0.z) / max(r1b.z, 1e-3);
    }
    let pe = pb + r1b.xy * t;
    let ne = normal_at(g, pe);
    let r3 = refract(r1b, -ne, ior);
    o.floor = false;
    o.len = s + t;
    if (dot(r3, r3) > 0.0) {
        o.dir = r3;
        o.t_out = 1.0 - fresnel(dot(r1b, ne), ior, 1.0);
    } else {
        o.dir = reflect(r1b, ne);
        o.t_out = 0.25;
    }
    return o;
}
fn spectrum(i: i32) -> vec3<f32> {
    var w = array<vec3<f32>, 8>(
        vec3<f32>(0.20, 0.00, 0.62),
        vec3<f32>(0.12, 0.02, 1.00),
        vec3<f32>(0.00, 0.22, 0.86),
        vec3<f32>(0.00, 0.62, 0.30),
        vec3<f32>(0.18, 0.92, 0.00),
        vec3<f32>(0.70, 0.62, 0.00),
        vec3<f32>(1.00, 0.20, 0.00),
        vec3<f32>(0.62, 0.00, 0.00),
    );
    return w[i];
}
fn ggx(nh: f32, a: f32) -> f32 {
    let a2 = a * a;
    let d = nh * nh * (a2 - 1.0) + 1.0;
    return a2 / (PI * d * d);
}
fn shade(g: Glass, p: vec2<f32>, spec_var: f32, fp: f32) -> vec4<f32> {
    let d = sdf(g, p);
    let cov = clamp(0.5 - d, 0.0, 1.0);
    if (cov <= 0.0) { return vec4<f32>(0.0); }
    let zt = height_d(g, p, d);
    let n = normal_at(g, p);
    let ior = g.p1.x;
    let disp = g.p1.y;
    let frost = g.p1.z;
    var trans = vec3<f32>(0.0);
    if (abs(disp) < 1e-5) {
        let a = trace(g, p, n, zt, ior);
        var c: vec3<f32>;
        if (a.floor) {
            c = floor_at(g, a.q, max(frost * (6.0 + a.len * 0.35), fp));
        } else {
            c = env(normalize(a.dir));
        }
        trans = c * exp(-g.tint.rgb * a.len) * a.t_out;
    } else {
        let B = disp / (1.0 / (0.4 * 0.4) - 1.0 / (0.7 * 0.7));
        let A = ior - B / (0.55 * 0.55);
        let n_lo = A + B / (0.7 * 0.7);
        let n_hi = A + B / (0.4 * 0.4);
        let a = trace(g, p, n, zt, n_lo);
        let b = trace(g, p, n, zt, n_hi);
        var wsum = vec3<f32>(0.0);
        for (var i = 0; i < 8; i = i + 1) {
            let k = f32(i) / 7.0;
            let w = spectrum(i);
            var c: vec3<f32>;
            var len: f32;
            var tout: f32;
            if (a.floor && b.floor) {
                let q = mix(b.q, a.q, k);
                len = mix(b.len, a.len, k);
                tout = mix(b.t_out, a.t_out, k);
                c = floor_at(g, q, max(frost * (6.0 + len * 0.35), fp));
            } else if (!a.floor && !b.floor) {
                let dir = normalize(mix(b.dir, a.dir, k));
                len = mix(b.len, a.len, k);
                tout = mix(b.t_out, a.t_out, k);
                c = env(dir);
            } else {
                var pa = b;
                if (k > 0.5) { pa = a; }
                len = pa.len;
                tout = pa.t_out;
                if (pa.floor) {
                    c = floor_at(g, pa.q, max(frost * (6.0 + len * 0.35), fp));
                } else {
                    c = env(pa.dir);
                }
            }
            let beer = exp(-g.tint.rgb * len);
            trans = trans + w * c * beer * tout;
            wsum = wsum + w;
        }
        trans = trans / wsum;
    }
    let v_up = vec3<f32>(0.0, 0.0, 1.0);
    let F = fresnel(n.z, 1.0, ior);
    let rr = reflect(vec3<f32>(0.0, 0.0, -1.0), n);
    let reach = min(zt * length(rr.xy) / max(-rr.z, 1e-3), zt * 4.0);
    let below = ui_at(p + normalize(rr.xy + vec2<f32>(1e-5)) * reach, 4.0 + reach * 0.08);
    let refl = mix(env(rr), below, smoothstep(0.05, -0.15, rr.z));
    let flu = fluence_at(p);
    var col = trans * (1.0 - F) + refl * F;
    col = col + flu * frost * 0.10;
    let P = vec3<f32>(p, zt);
    let rough = mix(0.035, 0.32, frost);
    var spec = vec3<f32>(0.0);
    let nl = i32(u.size.w);
    for (var i = 0; i < nl; i = i + 1) {
        let Lpos = u.lights[i * 2];
        let Lcol = u.lights[i * 2 + 1];
        let D = Lpos.xyz - P;
        let dist = length(D);
        let l = D / max(dist, 1e-3);
        let ndl = max(dot(n, l), 0.0);
        if (ndl <= 0.0) { continue; }
        let h = normalize(l + v_up);
        let a0 = sqrt(rough * rough + spec_var);
        let al = clamp(a0 + Lpos.w / (2.0 * dist), 0.02, 1.0);
        let energy = (a0 * a0) / (al * al);
        let fh = fresnel(max(dot(l, h), 0.0), 1.0, ior);
        let fall = 1.0 / (1.0 + dist * dist / (Lpos.w * Lpos.w + 1.0));
        spec = spec + Lcol.rgb * ggx(max(dot(n, h), 0.0), al) * energy * fh * ndl * fall;
    }
    col = col + spec;
    let bevel = max(g.p0.y, 1.0);
    let rim = pow(1.0 - clamp(-d / bevel, 0.0, 1.0), 2.0);
    col = col + flu * rim * g.tint.w;
    return vec4<f32>(col, cov);
}
@fragment
fn phys_fs(@location(0) uv: vec2<f32>) -> @location(0) vec4<f32> {
    let p = vec2<f32>(uv.x * u.size.x, (1.0 - uv.y) * u.size.y);
    let base = textureLoad(backdrop, vec2<i32>(p), 0).rgb;
    let reach = u.shadow.z * 2.5 + length(u.shadow.xy) + 12.0;
    var col = base;
    let g = slab();
    let d = sdf(g, p);
    var nv = vec3<f32>(0.0, 0.0, 1.0);
    var q0 = p;
    if (g.p1.w > 0.0 && d < 8.0) {
        nv = normal_at(g, p);
        let tr = trace(g, p, nv, height(g, p), g.p1.x);
        q0 = select(p + tr.dir.xy * 400.0, tr.q, tr.floor);
    }
    let dn = dpdx(nv);
    let dm = dpdy(nv);
    let spec_var = min(2.0 * 0.25 * (dot(dn, dn) + dot(dm, dm)), 0.18);
    let fpx = max(length(dpdx(q0)), length(dpdy(q0)));
    let fp = clamp(fpx * 0.5 - 0.5, 0.0, 24.0);
    if (g.p1.w > 0.0 && d <= reach) {
        let outside = col * (1.0 - glass_shadow(g, p, d));
        let bevel = max(g.p0.y, 1.0);
        if (d > 1.0) {
            col = outside;
        } else if (-d < bevel + 1.0) {
            let o = array<vec2<f32>, 4>(vec2<f32>(-0.125, -0.375), vec2<f32>(0.375, -0.125), vec2<f32>(0.125, 0.375), vec2<f32>(-0.375, 0.125));
            var acc = vec4<f32>(0.0);
            for (var k = 0; k < 4; k = k + 1) {
                let s = shade(g, p + o[k], spec_var, fp);
                acc = acc + vec4<f32>(s.rgb * s.a, s.a);
            }
            acc = acc * 0.25;
            col = outside * (1.0 - acc.a) + acc.rgb;
        } else {
            let s = shade(g, p, spec_var, fp);
            col = mix(outside, s.rgb, s.a);
        }
    }
    return vec4<f32>(col, 1.0);
}
"#;

/// 13-tap pyramid downsample (Vulkan twin; uv.y flipped so level 0
/// row 0 is the backdrop's top row).
pub const PHYS_DOWN_FRAG_WGSL: &str = r#"
@group(0) @binding(0) var src: texture_2d<f32>;
@group(0) @binding(1) var ssamp: sampler;
@fragment
fn phys_down(@location(0) uv_in: vec2<f32>) -> @location(0) vec4<f32> {
    let uv = vec2<f32>(uv_in.x, 1.0 - uv_in.y);
    let t = 1.0 / vec2<f32>(textureDimensions(src, 0));
    let a = textureSampleLevel(src, ssamp, uv + t * vec2<f32>(-2.0, -2.0), 0.0).rgb;
    let b = textureSampleLevel(src, ssamp, uv + t * vec2<f32>(0.0, -2.0), 0.0).rgb;
    let c = textureSampleLevel(src, ssamp, uv + t * vec2<f32>(2.0, -2.0), 0.0).rgb;
    let d = textureSampleLevel(src, ssamp, uv + t * vec2<f32>(-2.0, 0.0), 0.0).rgb;
    let e = textureSampleLevel(src, ssamp, uv, 0.0).rgb;
    let f = textureSampleLevel(src, ssamp, uv + t * vec2<f32>(2.0, 0.0), 0.0).rgb;
    let g = textureSampleLevel(src, ssamp, uv + t * vec2<f32>(-2.0, 2.0), 0.0).rgb;
    let h = textureSampleLevel(src, ssamp, uv + t * vec2<f32>(0.0, 2.0), 0.0).rgb;
    let i = textureSampleLevel(src, ssamp, uv + t * vec2<f32>(2.0, 2.0), 0.0).rgb;
    let j = textureSampleLevel(src, ssamp, uv + t * vec2<f32>(-1.0, -1.0), 0.0).rgb;
    let k = textureSampleLevel(src, ssamp, uv + t * vec2<f32>(1.0, -1.0), 0.0).rgb;
    let l = textureSampleLevel(src, ssamp, uv + t * vec2<f32>(-1.0, 1.0), 0.0).rgb;
    let m = textureSampleLevel(src, ssamp, uv + t * vec2<f32>(1.0, 1.0), 0.0).rgb;
    let o = e * 0.125 + (a + c + g + i) * 0.03125 + (b + d + f + h) * 0.0625 + (j + k + l + m) * 0.125;
    return vec4<f32>(o, 1.0);
}
"#;

/// Layer blit (F-038): premultiplied layer texture x opacity (push
/// constant), optional luminance-mask multiply from the aux texture.
/// Blend factors live in the pipeline state (Porter-Duff ops).
pub const BLIT_FRAG_WGSL: &str = concat!(
    r###"
struct Push {
    mode: u32,
    opacity: f32,
    use_mask: f32,
    filter_kind: u32,
    radius: vec2<f32>,
    texel: vec2<f32>,
    conv: vec4<f32>,
    conv2: vec4<f32>,
    kernel: array<vec4<f32>, 13>,
};
@group(0) @binding(1) var u_src: texture_2d<f32>;
@group(0) @binding(2) var u_aux: texture_2d<f32>;
@group(0) @binding(3) var u_smp: sampler;
@group(0) @binding(0) var<uniform> pc: Push;

// F-054: morphology neighborhood sample (kind 1 = erode/min,
// 2 = dilate/max) over u_src; kind 0 = plain sample.
"###,
    include_str!("../../../wgsl/fragments/base_sample.wgsl"),
    include_str!("../../../wgsl/fragments/hash2.wgsl"),
    include_str!("../../../wgsl/fragments/vnoise.wgsl"),
    include_str!("../../../wgsl/fragments/turb_channel.wgsl"),
    include_str!("../../../wgsl/fragments/chan.wgsl"),
    r###"// F-076: diffuse (kind 11) / specular (kind 12) lighting; params
// packed in pc.kernel (see frame/record.rs).
"###,
    r###"fn lighting(uv: vec2<f32>) -> vec4<f32> {
    let ku = clamp(pc.kernel[0].w, 1.0, 64.0);
    let axm = textureSample(u_src, u_smp, uv - vec2<f32>(ku * pc.texel.x, 0.0)).a;
    let axp = textureSample(u_src, u_smp, uv + vec2<f32>(ku * pc.texel.x, 0.0)).a;
    let aym = textureSample(u_src, u_smp, uv - vec2<f32>(0.0, ku * pc.texel.y)).a;
    let ayp = textureSample(u_src, u_smp, uv + vec2<f32>(0.0, ku * pc.texel.y)).a;
    let n = normalize(vec3<f32>(
        -(axp - axm) / (2.0 * ku) * pc.kernel[0].x,
        -(ayp - aym) / (2.0 * ku) * pc.kernel[0].x,
        1.0,
    ));
    let px = uv / pc.texel;
    var L = vec3<f32>(0.0);
    var atten = 1.0;
    let lt = pc.kernel[2].x;
    if (lt < 0.5) {
        let az = pc.kernel[2].y;
        let el = pc.kernel[2].z;
        L = vec3<f32>(cos(el) * cos(az), cos(el) * sin(az), sin(el));
    } else {
        let lp = pc.kernel[2].yzw;
        L = normalize(lp - vec3<f32>(px, 0.0));
        if (lt > 1.5) {
            let sdir = normalize(pc.kernel[3].xyz - lp);
            let ca = dot(-L, sdir);
            atten = select(0.0, pow(max(ca, 0.0), pc.kernel[4].x), ca >= cos(pc.kernel[3].w));
        }
    }
    var inten = 0.0;
    if (pc.filter_kind == 12u) {
        let H = normalize(L + vec3<f32>(0.0, 0.0, 1.0));
        inten = pc.kernel[0].y * pow(max(dot(n, H), 0.0), pc.kernel[0].z) * atten;
    } else {
        inten = pc.kernel[0].y * max(dot(n, L), 0.0) * atten;
    }
    let aout = textureSample(u_src, u_smp, uv).a * pc.kernel[1].w;
    let rgb = pc.kernel[1].xyz * max(inten, 0.0) * aout;
    return vec4<f32>(rgb, aout);
}
"###,
    r###"fn filtered(uv: vec2<f32>) -> vec4<f32> {
    if (pc.filter_kind == 11u || pc.filter_kind == 12u) {
        return lighting(uv);
    }
    if (pc.filter_kind == 7u) {
        let px = uv / pc.texel;
        return vec4<f32>(
            turb_channel(px, 0u),
            turb_channel(px, 1u),
            turb_channel(px, 2u),
            turb_channel(px, 3u),
        );
    }
    if (pc.filter_kind == 14u) {
        // F-124: displacement by a rendered surface map (u_aux).
        let mc = textureSample(u_aux, u_smp, uv);
        let xc = chan(mc, u32(pc.conv.y + 0.5));
        let yc = chan(mc, u32(pc.conv.z + 0.5));
        let off = vec2<f32>(xc - 0.5, yc - 0.5) * pc.conv.x * pc.texel;
        return base_sample(uv + off);
    }
    if (pc.filter_kind == 13u) {
        // F-118: displacement by a generated turbulence map
        // (kernel[0] = freq.xy, seed bits, octaves; conv.w = type).
        let px = uv / pc.texel;
        var mapc = vec4<f32>(0.0);
        let seed = bitcast<u32>(pc.kernel[0].z);
        let octaves = u32(pc.kernel[0].w + 0.5);
        for (var ch = 0u; ch < 4u; ch++) {
            var fractal = 0.0;
            var ridged = 0.0;
            var norm = 0.0;
            var amp = 0.5;
            var fp = px * pc.kernel[0].xy;
            for (var oct = 0u; oct < octaves; oct++) {
                let n = vnoise(fp, seed + oct * 101u, ch);
                fractal += amp * n;
                ridged += amp * abs(2.0 * n - 1.0);
                norm += amp;
                fp *= 2.0;
                amp *= 0.5;
            }
            if (norm > 0.0) {
                mapc[ch] = clamp(select(ridged / norm, fractal / norm, pc.conv.w > 0.5), 0.0, 1.0);
            }
        }
        let xc = chan(mapc, u32(pc.conv.y + 0.5));
        let yc = chan(mapc, u32(pc.conv.z + 0.5));
        let off = vec2<f32>(xc - 0.5, yc - 0.5) * pc.conv.x * pc.texel;
        return base_sample(uv + off);
    }
    if (pc.filter_kind >= 8u && pc.filter_kind <= 10u) {
        let c = base_sample(uv);
        let xc = chan(c, u32(pc.conv.y + 0.5));
        let yc = chan(c, u32(pc.conv.z + 0.5));
        let off = vec2<f32>(xc - 0.5, yc - 0.5) * pc.conv.x * pc.texel;
        return base_sample(uv + off);
    }
    if (pc.filter_kind < 3u) {
        return base_sample(uv);
    }
    var acc = vec4<f32>(0.0);
    let kw = i32(pc.conv2.z + 0.5);
    let kh = i32(pc.conv2.w + 0.5);
    for (var j = 0; j < kh; j++) {
        for (var i = 0; i < kw; i++) {
            let idx = j * kw + i;
            let kv = pc.kernel[idx / 4][idx % 4];
            let off = vec2<f32>(f32(i) - pc.conv2.x, f32(j) - pc.conv2.y) * pc.texel;
            acc += base_sample(uv + off) * kv;
        }
    }
    var r = clamp(acc / pc.conv.x + vec4<f32>(pc.conv.y), vec4<f32>(0.0), vec4<f32>(1.0));
    if (pc.conv.z > 0.5) {
        r.a = base_sample(uv).a;
    }
    return r;
}
"###,
    r###"
@fragment
"###,
    r###"fn blit_pass(@location(0) uv_in: vec2<f32>) -> @location(0) vec4<f32> {
    // Vulkan NDC is y-down but the fullscreen vertex emits GL-style
    // uv (v=1 at the top); framebuffer textures here are stored
    // top-row-first, so flip to sample the matching row.
    let uv = vec2(uv_in.x, 1.0 - uv_in.y);
    var s = filtered(uv);
    if (pc.use_mask > 0.5) {
        let m = textureSample(u_aux, u_smp, uv);
        // F-052: mode 2 = alpha mask, mode 1 = luminance x alpha.
        let lum = select(dot(m.rgb, vec3(0.2125, 0.7154, 0.0721)), m.a, pc.use_mask > 1.5);
        s *= lum;
    }
    return vec4(s.rgb * pc.opacity, s.a * pc.opacity);
}
"###,
);

/// Separable blend composite (F-038): W3C blend formula against the
/// destination copy (binding 1), outputting the final premultiplied
/// color with replace blending. Mode indices: 0 multiply, 1 screen,
/// 2 overlay, 3 darken, 4 lighten, 5 color-dodge, 6 color-burn,
/// 7 hard-light, 8 soft-light, 9 difference, 10 exclusion, 11 hue,
/// 12 saturation, 13 color, 14 luminosity.
pub const SEP_FRAG_WGSL: &str = concat!(
    r###"
struct Push {
    mode: u32,
    opacity: f32,
    use_mask: f32,
    filter_kind: u32,
    radius: vec2<f32>,
    texel: vec2<f32>,
    conv: vec4<f32>,
    conv2: vec4<f32>,
    kernel: array<vec4<f32>, 13>,
};
@group(0) @binding(1) var u_src: texture_2d<f32>;
@group(0) @binding(2) var u_dst: texture_2d<f32>;
@group(0) @binding(3) var u_mask: texture_2d<f32>;
@group(0) @binding(4) var u_smp: sampler;
@group(0) @binding(0) var<uniform> pc: Push;

"###,
    include_str!("../../../wgsl/fragments/lum.wgsl"),
    include_str!("../../../wgsl/fragments/sat.wgsl"),
    include_str!("../../../wgsl/fragments/clip_color.wgsl"),
    include_str!("../../../wgsl/fragments/set_lum.wgsl"),
    include_str!("../../../wgsl/fragments/set_sat_component.wgsl"),
    r###"fn set_sat(c0: vec3<f32>, s: f32) -> vec3<f32> {
    // W3C SetSaturation via sorted components.
    var c = c0;
    let mx = max(c.r, max(c.g, c.b));
    let mn = min(c.r, min(c.g, c.b));
    if (mx > mn) {
        let mid = c.r + c.g + c.b - mx - mn;
        c.r = set_sat_component(c.r, mx, mn, mid, s);
        c.g = set_sat_component(c.g, mx, mn, mid, s);
        c.b = set_sat_component(c.b, mx, mn, mid, s);
    } else {
        c = vec3(0.0);
    }
    return c;
}
"###,
    include_str!("../../../wgsl/fragments/soft_light_d.wgsl"),
    include_str!("../../../wgsl/fragments/blend_fn.wgsl"),
    r###"
// F-054: morphology neighborhood sample (kind 1 = erode/min,
// 2 = dilate/max) over u_src; kind 0 = plain sample.
"###,
    include_str!("../../../wgsl/fragments/base_sample.wgsl"),
    include_str!("../../../wgsl/fragments/hash2.wgsl"),
    include_str!("../../../wgsl/fragments/vnoise.wgsl"),
    include_str!("../../../wgsl/fragments/turb_channel.wgsl"),
    include_str!("../../../wgsl/fragments/chan.wgsl"),
    r###"// F-076: diffuse (kind 11) / specular (kind 12) lighting; params
// packed in pc.kernel (see frame/record.rs).
"###,
    r###"fn lighting(uv: vec2<f32>) -> vec4<f32> {
    let ku = clamp(pc.kernel[0].w, 1.0, 64.0);
    let axm = textureSample(u_src, u_smp, uv - vec2<f32>(ku * pc.texel.x, 0.0)).a;
    let axp = textureSample(u_src, u_smp, uv + vec2<f32>(ku * pc.texel.x, 0.0)).a;
    let aym = textureSample(u_src, u_smp, uv - vec2<f32>(0.0, ku * pc.texel.y)).a;
    let ayp = textureSample(u_src, u_smp, uv + vec2<f32>(0.0, ku * pc.texel.y)).a;
    let n = normalize(vec3<f32>(
        -(axp - axm) / (2.0 * ku) * pc.kernel[0].x,
        -(ayp - aym) / (2.0 * ku) * pc.kernel[0].x,
        1.0,
    ));
    let px = uv / pc.texel;
    var L = vec3<f32>(0.0);
    var atten = 1.0;
    let lt = pc.kernel[2].x;
    if (lt < 0.5) {
        let az = pc.kernel[2].y;
        let el = pc.kernel[2].z;
        L = vec3<f32>(cos(el) * cos(az), cos(el) * sin(az), sin(el));
    } else {
        let lp = pc.kernel[2].yzw;
        L = normalize(lp - vec3<f32>(px, 0.0));
        if (lt > 1.5) {
            let sdir = normalize(pc.kernel[3].xyz - lp);
            let ca = dot(-L, sdir);
            atten = select(0.0, pow(max(ca, 0.0), pc.kernel[4].x), ca >= cos(pc.kernel[3].w));
        }
    }
    var inten = 0.0;
    if (pc.filter_kind == 12u) {
        let H = normalize(L + vec3<f32>(0.0, 0.0, 1.0));
        inten = pc.kernel[0].y * pow(max(dot(n, H), 0.0), pc.kernel[0].z) * atten;
    } else {
        inten = pc.kernel[0].y * max(dot(n, L), 0.0) * atten;
    }
    let aout = textureSample(u_src, u_smp, uv).a * pc.kernel[1].w;
    let rgb = pc.kernel[1].xyz * max(inten, 0.0) * aout;
    return vec4<f32>(rgb, aout);
}
"###,
    r###"fn filtered(uv: vec2<f32>) -> vec4<f32> {
    if (pc.filter_kind == 11u || pc.filter_kind == 12u) {
        return lighting(uv);
    }
    if (pc.filter_kind == 7u) {
        let px = uv / pc.texel;
        return vec4<f32>(
            turb_channel(px, 0u),
            turb_channel(px, 1u),
            turb_channel(px, 2u),
            turb_channel(px, 3u),
        );
    }
    if (pc.filter_kind == 14u) {
        // F-124: displacement by a rendered surface map (u_mask).
        let mc = textureSample(u_mask, u_smp, uv);
        let xc = chan(mc, u32(pc.conv.y + 0.5));
        let yc = chan(mc, u32(pc.conv.z + 0.5));
        let off = vec2<f32>(xc - 0.5, yc - 0.5) * pc.conv.x * pc.texel;
        return base_sample(uv + off);
    }
    if (pc.filter_kind == 13u) {
        // F-118: displacement by a generated turbulence map
        // (kernel[0] = freq.xy, seed bits, octaves; conv.w = type).
        let px = uv / pc.texel;
        var mapc = vec4<f32>(0.0);
        let seed = bitcast<u32>(pc.kernel[0].z);
        let octaves = u32(pc.kernel[0].w + 0.5);
        for (var ch = 0u; ch < 4u; ch++) {
            var fractal = 0.0;
            var ridged = 0.0;
            var norm = 0.0;
            var amp = 0.5;
            var fp = px * pc.kernel[0].xy;
            for (var oct = 0u; oct < octaves; oct++) {
                let n = vnoise(fp, seed + oct * 101u, ch);
                fractal += amp * n;
                ridged += amp * abs(2.0 * n - 1.0);
                norm += amp;
                fp *= 2.0;
                amp *= 0.5;
            }
            if (norm > 0.0) {
                mapc[ch] = clamp(select(ridged / norm, fractal / norm, pc.conv.w > 0.5), 0.0, 1.0);
            }
        }
        let xc = chan(mapc, u32(pc.conv.y + 0.5));
        let yc = chan(mapc, u32(pc.conv.z + 0.5));
        let off = vec2<f32>(xc - 0.5, yc - 0.5) * pc.conv.x * pc.texel;
        return base_sample(uv + off);
    }
    if (pc.filter_kind >= 8u && pc.filter_kind <= 10u) {
        let c = base_sample(uv);
        let xc = chan(c, u32(pc.conv.y + 0.5));
        let yc = chan(c, u32(pc.conv.z + 0.5));
        let off = vec2<f32>(xc - 0.5, yc - 0.5) * pc.conv.x * pc.texel;
        return base_sample(uv + off);
    }
    if (pc.filter_kind < 3u) {
        return base_sample(uv);
    }
    var acc = vec4<f32>(0.0);
    let kw = i32(pc.conv2.z + 0.5);
    let kh = i32(pc.conv2.w + 0.5);
    for (var j = 0; j < kh; j++) {
        for (var i = 0; i < kw; i++) {
            let idx = j * kw + i;
            let kv = pc.kernel[idx / 4][idx % 4];
            let off = vec2<f32>(f32(i) - pc.conv2.x, f32(j) - pc.conv2.y) * pc.texel;
            acc += base_sample(uv + off) * kv;
        }
    }
    var r = clamp(acc / pc.conv.x + vec4<f32>(pc.conv.y), vec4<f32>(0.0), vec4<f32>(1.0));
    if (pc.conv.z > 0.5) {
        r.a = base_sample(uv).a;
    }
    return r;
}
"###,
    r###"
@fragment
"###,
    r###"fn sep_pass(@location(0) uv_in: vec2<f32>) -> @location(0) vec4<f32> {
    let uv = vec2(uv_in.x, 1.0 - uv_in.y);
    var s = filtered(uv);
    if (pc.use_mask > 0.5) {
        let m = textureSample(u_mask, u_smp, uv);
        // F-052: mode 2 = alpha mask, mode 1 = luminance x alpha.
        let lum = select(dot(m.rgb, vec3(0.2125, 0.7154, 0.0721)), m.a, pc.use_mask > 1.5);
        s *= lum;
    }
    s *= pc.opacity;
    let d = textureSample(u_dst, u_smp, uv);
    // F-078: arithmetic blender (premultiplied, all channels);
    // coefficients ride kernel[0] (k1,k2,k3,k4).
    if (pc.mode == 15u) {
        let k = pc.kernel[0];
        return clamp(k.x * s * d + k.y * s + k.z * d + k.w, vec4<f32>(0.0), vec4<f32>(1.0));
    }
    let sa = s.a;
    let da = d.a;
    let cs = select(vec3(0.0), s.rgb / max(sa, 1e-5), sa > 0.0);
    let cb = select(vec3(0.0), d.rgb / max(da, 1e-5), da > 0.0);
    let b = blend_fn(pc.mode, cb, cs);
    let ao = sa + da - sa * da;
    let co = sa * (1.0 - da) * cs + sa * da * b + (1.0 - sa) * da * cb;
    return vec4(co * ao, ao);
}
"###,
);

/// Mask-style pass (F-107): restyle blurred alpha (binding 1)
/// against sharp alpha (binding 3). `pc.mode` = style code
/// (1 Outer, 2 Inner, 3 Solid). Binding 2 is unused (dummy).
pub const STYLE_FRAG_WGSL: &str = r#"
struct Push {
    mode: u32,
    opacity: f32,
    use_mask: f32,
    filter_kind: u32,
    radius: vec2<f32>,
    texel: vec2<f32>,
    conv: vec4<f32>,
    conv2: vec4<f32>,
    kernel: array<vec4<f32>, 13>,
};
@group(0) @binding(1) var u_src: texture_2d<f32>;
@group(0) @binding(2) var u_dst: texture_2d<f32>;
@group(0) @binding(3) var u_mask: texture_2d<f32>;
@group(0) @binding(4) var u_smp: sampler;
@group(0) @binding(0) var<uniform> pc: Push;

@fragment
fn style_pass(@location(0) uv_in: vec2<f32>) -> @location(0) vec4<f32> {
    let uv = vec2(uv_in.x, 1.0 - uv_in.y);
    _ = textureSample(u_dst, u_smp, uv);
    let b = textureSample(u_src, u_smp, uv);
    let s = textureSample(u_mask, u_smp, uv).a;
    var styled = b.a;
    if (pc.mode == 1u || pc.mode == 3u) {
        if (s > 0.0) { styled = 1.0; }
    } else if (pc.mode == 2u) {
        if (!(s > 0.0)) { styled = 0.0; }
    }
    let rgb = select(vec3(0.0), clamp(b.rgb * (styled / b.a), vec3(0.0), vec3(1.0)), b.a > 0.0);
    return vec4(rgb, styled);
}
"#;

/// Color vertex stage: pixel-space position + projection uniform (64 bytes).
/// Location 3 carries the backend's `type` attribute; the pipeline declares
/// it so the input layout matches, the shader intentionally ignores it.
pub const COLOR_VERT_WGSL: &str = r#"
struct VertexOutput {
    @builtin(position) position: vec4<f32>,
    @location(0) color: vec4<f32>,
    @location(1) uv: vec2<f32>,
};

struct Uniforms {
    projection: mat4x4<f32>,
};

@group(0) @binding(0) var<uniform> uniforms: Uniforms;

@vertex
fn vs_main(
    @location(0) position: vec2<f32>,
    @location(1) color: vec4<f32>,
    @location(2) uv: vec2<f32>,
) -> VertexOutput {
    var output: VertexOutput;
    output.position = uniforms.projection * vec4<f32>(position, 0.0, 1.0);
    output.color = color;
    output.uv = uv;
    return output;
}
"#;

/// Color fragment stage: flat vertex color (alpha-blended by the pipeline).
pub const COLOR_FRAG_WGSL: &str = r#"
struct FragmentInput {
    @builtin(position) pos: vec4<f32>,
    @location(0) color: vec4<f32>,
    @location(1) uv: vec2<f32>,
};

fn bayer8(px: vec2<f32>) -> f32 {
    let m = array<u32, 64>(
        0u,32u,8u,40u,2u,34u,10u,42u, 48u,16u,56u,24u,50u,18u,58u,26u,
        12u,44u,4u,36u,14u,46u,6u,38u, 60u,28u,52u,20u,62u,30u,54u,22u,
        3u,35u,11u,43u,1u,33u,9u,41u, 51u,19u,59u,27u,49u,17u,57u,25u,
        15u,47u,7u,39u,13u,45u,5u,37u, 63u,31u,55u,23u,61u,29u,53u,21u);
    let ix = u32(px.x) & 7u;
    let iy = u32(px.y) & 7u;
    return (f32(m[iy * 8u + ix]) + 0.5) / 64.0;
}

@fragment
fn fs_main(input: FragmentInput) -> @location(0) vec4<f32> {
    var c = input.color;
    if (input.uv.x > 0.5) {
        let b = bayer8(input.pos.xy);
        c = vec4<f32>(clamp(c.rgb + vec3<f32>(b - 0.5) / 255.0, vec3<f32>(0.0), vec3<f32>(1.0)), c.a);
    }
    return c;
}
"#;

/// Text fragment stage: sample glyph atlas, tint by vertex color.
/// Bindings 2 (atlas image) and 3 (sampler) match the text descriptor set
/// layout; binding 0 is the projection uniform used only by the vertex stage.
pub const TEXT_FRAG_WGSL: &str = r#"
struct FragmentInput {
    @location(0) color: vec4<f32>,
    @location(1) uv: vec2<f32>,
};

@group(0) @binding(2) var u_atlas: texture_2d<f32>;
@group(0) @binding(3) var u_atlas_sampler: sampler;

@fragment
fn fs_main(input: FragmentInput) -> @location(0) vec4<f32> {
    let t = textureSample(u_atlas, u_atlas_sampler, input.uv);
    return vec4<f32>(input.color.rgb * t.rgb, input.color.a * t.a);
}
"#;

/// F-084: SDF text fragment -- atlas alpha stores signed distance
/// (0.5 at the edge); derivative-width smoothstep (pixi
/// `calculateMSDFAlpha` form) keeps glyph edges crisp at any scale.
pub const TEXT_SDF_FRAG_WGSL: &str = r#"
struct FragmentInput {
    @location(0) color: vec4<f32>,
    @location(1) uv: vec2<f32>,
};

@group(0) @binding(2) var u_atlas: texture_2d<f32>;
@group(0) @binding(3) var u_atlas_sampler: sampler;

@fragment
fn fs_main(input: FragmentInput) -> @location(0) vec4<f32> {
    let t = textureSample(u_atlas, u_atlas_sampler, input.uv);
    let aa = dpdx(t.a) + dpdy(t.a);
    let cov = smoothstep(0.5 - aa, 0.5 + aa, t.a);
    return vec4<f32>(input.color.rgb * t.rgb * cov, input.color.a * cov);
}
"#;

/// Image fragment stage: sample the image store texture, scale by the vertex
/// alpha (DrawImage opacity). Image-store pixels are premultiplied RGBA, so
/// the shader outputs premultiplied colour and the image pipeline blends with
/// `ONE / ONE_MINUS_SRC_ALPHA` -- matching tiny-skia's `PixmapPaint`.
pub const IMAGE_FRAG_WGSL: &str = r#"
struct FragmentInput {
    @location(0) color: vec4<f32>,
    @location(1) uv: vec2<f32>,
};

@group(0) @binding(1) var u_image: texture_2d<f32>;
@group(0) @binding(2) var u_image_sampler: sampler;

@fragment
fn fs_main(input: FragmentInput) -> @location(0) vec4<f32> {
    let a = input.color.a;
    // F-077: vertex rgb packs bicubic texel (1/w, 1/h) + flag (b=1).
    if (input.color.b > 0.5) {
        let ts = input.color.rg;
        let p = input.uv / ts - 0.5;
        let ip = floor(p);
        let fp = p - ip;
        let x2 = fp.x * fp.x;
        let y2 = fp.y * fp.y;
        let wx = vec4<f32>(
            -0.5 * fp.x + x2 - 0.5 * fp.x * x2,
            1.0 - 2.5 * x2 + 1.5 * x2 * fp.x,
            0.5 * fp.x + 2.0 * x2 - 1.5 * x2 * fp.x,
            -0.5 * x2 + 0.5 * x2 * fp.x,
        );
        let wy = vec4<f32>(
            -0.5 * fp.y + y2 - 0.5 * fp.y * y2,
            1.0 - 2.5 * y2 + 1.5 * y2 * fp.y,
            0.5 * fp.y + 2.0 * y2 - 1.5 * y2 * fp.y,
            -0.5 * y2 + 0.5 * y2 * fp.y,
        );
        var acc = vec4<f32>(0.0);
        for (var j = 0; j < 4; j++) {
            for (var i = 0; i < 4; i++) {
                let tc = (ip + vec2<f32>(f32(i) - 1.0, f32(j) - 1.0) + 0.5) * ts;
                acc += textureSample(u_image, u_image_sampler, tc) * wx[i] * wy[j];
            }
        }
        let t = clamp(acc, vec4<f32>(0.0), vec4<f32>(1.0));
        return vec4<f32>(t.rgb * a, t.a * a);
    }
    let t = textureSample(u_image, u_image_sampler, input.uv);
    return vec4<f32>(t.rgb * a, t.a * a);
}
"#;

/// Compile one WGSL stage to SPIR-V words via naga (pure CPU, no GPU needed).
/// `lang_version` follows the physical device (same mapping wgpu uses:
/// Vulkan 1.0->(1,0), 1.1->(1,3), 1.2->(1,5), 1.3+->(1,6)) -- the default
/// (1,0) segfaults some drivers at pipeline creation.
pub fn compile_wgsl(entry: &str, src: &str, lang_version: (u8, u8)) -> Result<Vec<u32>, String> {
    let module = naga::front::wgsl::parse_str(src).map_err(|e| format!("{e:?}"))?;
    let info = naga::valid::Validator::new(
        naga::valid::ValidationFlags::all(),
        naga::valid::Capabilities::all(),
    )
    .validate(&module)
    .map_err(|e| format!("{e:?}"))?;
    // Entry point lookup needs the stage; find it from the validated module.
    let stage = module
        .entry_points
        .iter()
        .find(|ep| ep.name == entry)
        .map(|ep| ep.stage)
        .ok_or_else(|| format!("entry point {entry} not found"))?;
    let pipeline_options = naga::back::spv::PipelineOptions {
        shader_stage: stage,
        entry_point: entry.to_string(),
    };
    // Flags mirror wgpu-hal (NOT Options::default): notably WITHOUT
    // ADJUST_COORDINATE_SPACE, whose extra transform segfaults some drivers
    // at pipeline creation (observed on Lavapipe 25.2.8).
    let spv_options = naga::back::spv::Options {
        lang_version,
        flags: naga::back::spv::WriterFlags::LABEL_VARYINGS
            | naga::back::spv::WriterFlags::FORCE_POINT_SIZE,
        ..Default::default()
    };
    naga::back::spv::write_vec(&module, &info, &spv_options, Some(&pipeline_options))
        .map_err(|e| format!("{e:?}"))
}
