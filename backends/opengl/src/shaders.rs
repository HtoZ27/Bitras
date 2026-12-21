//! GLSL shader sources and vertex utilities for OpenGL backend.

#[cfg(test)]
use bitras_core::color::GradientStop;
use bitras_core::geometry::Rect;

// ---------------------------------------------------------------------------
// Shader sources
// ---------------------------------------------------------------------------

pub const VERT_SRC: &str = r#"
#version 330 core
layout(location = 0) in vec2 a_pos;
layout(location = 1) in vec2 a_uv;
layout(location = 2) in vec4 a_color;

out vec2 v_uv;
out vec4 v_color;

uniform mat4 u_proj;

void main() {
    v_uv = a_uv;
    v_color = a_color;
    gl_Position = u_proj * vec4(a_pos, 0.0, 1.0);
}
"#;

pub const FRAG_SRC: &str = r#"
#version 330 core
in vec2 v_uv;
in vec4 v_color;
out vec4 frag_color;

uniform sampler2D u_tex;
uniform int u_img_filter;      // F-077: 0 = texture(), 1 = Catmull-Rom bicubic
uniform vec2 u_img_texel;      // F-077: 1/image size for bicubic taps
uniform int u_mode;            // 0 = textured (default), 1 = radial gradient
uniform vec2 u_rg_center;      // gradient center in pixel coords
uniform float u_rg_radius;     // gradient radius in pixels
uniform vec2 u_rg_focal;       // focal (start) center (F-061)
uniform float u_rg_fradius;    // focal radius (0 = concentric)
uniform int u_rg_interp;       // 0 srgb 1 oklab 2 lab 3 lch 4 hsl 5 hwb (F-062)
uniform vec4 u_rg_stops[32];    // stop colors (RGBA)
uniform float u_rg_offsets[32]; // stop offsets [0..1]
uniform int u_rg_stop_count;   // number of valid stops
uniform int u_dither;          // F-109: 1 = Bayer8 ordered dither on output RGB
uniform int u_rg_spread;       // 0 = Pad, 1 = Repeat, 2 = Reflect (F-020), 3 = Decal (F-042)


vec3 srgb_to_lin(vec3 c) {
    vec3 lo = c / 12.92;
    vec3 hi = pow((c + 0.055) / 1.055, vec3(2.4));
    return mix(hi, lo, lessThanEqual(c, vec3(0.04045)));
}
vec3 lin_to_srgb(vec3 c) {
    vec3 lo = 12.92 * c;
    vec3 hi = 1.055 * pow(max(c, vec3(0.0)), vec3(1.0 / 2.4)) - 0.055;
    return mix(hi, lo, lessThanEqual(c, vec3(0.0031308)));
}
vec3 srgb_to_oklab(vec3 c) {
    vec3 lin = srgb_to_lin(c);
    vec3 lms = vec3(
        dot(lin, vec3(0.4122214708, 0.5363325363, 0.0514459929)),
        dot(lin, vec3(0.2119034982, 0.6806995451, 0.1073969566)),
        dot(lin, vec3(0.0883024619, 0.2817188376, 0.6299787005)));
    lms = pow(lms, vec3(1.0 / 3.0));
    return vec3(
        dot(lms, vec3(0.2104542553, 0.7936177850, -0.0040720468)),
        dot(lms, vec3(1.9779984951, -2.4285922050, 0.4505937099)),
        dot(lms, vec3(0.0259040371, 0.7827717662, -0.8086757660)));
}
vec3 oklab_to_srgb(vec3 lab) {
    vec3 lms = vec3(
        lab.x + 0.3963377774 * lab.y + 0.2158037573 * lab.z,
        lab.x - 0.1055613458 * lab.y - 0.0638541728 * lab.z,
        lab.x - 0.0894841775 * lab.y - 1.2914855480 * lab.z);
    vec3 lin = vec3(
        dot(lms * lms * lms, vec3(4.0767416621, -3.3077115913, 0.2309699292)),
        dot(lms * lms * lms, vec3(-1.2684380046, 2.6097574011, -0.3413193965)),
        dot(lms * lms * lms, vec3(-0.0041960863, -0.7034186147, 1.7076147010)));
    return lin_to_srgb(lin);
}
vec3 xyz_f(vec3 t) {
    vec3 hi = pow(max(t, vec3(0.0)), vec3(1.0 / 3.0));
    vec3 lo = 7.787 * t + vec3(16.0 / 116.0);
    return mix(lo, hi, greaterThan(t, vec3(0.008856)));
}
vec3 xyz_finv(vec3 t) {
    vec3 tc = t * t * t;
    vec3 lo = (t - vec3(16.0 / 116.0)) / 7.787;
    return mix(lo, tc, greaterThan(tc, vec3(0.008856)));
}
vec3 srgb_to_lab(vec3 c) {
    vec3 lin = srgb_to_lin(c);
    vec3 xyz = vec3(
        dot(lin, vec3(0.4123907993, 0.3575843395, 0.1804807884)),
        dot(lin, vec3(0.2126390059, 0.7151686788, 0.0721923152)),
        dot(lin, vec3(0.0193308187, 0.1191947798, 0.9505321522)));
    vec3 f = xyz_f(xyz / vec3(0.95047, 1.0, 1.08883));
    return vec3(116.0 * f.y - 16.0, 500.0 * (f.x - f.y), 200.0 * (f.y - f.z));
}
vec3 lab_to_srgb(vec3 lab) {
    float fy = (lab.x + 16.0) / 116.0;
    vec3 f = vec3(fy + lab.y / 500.0, fy, fy - lab.z / 200.0);
    vec3 xyz = xyz_finv(f) * vec3(0.95047, 1.0, 1.08883);
    vec3 lin = vec3(
        dot(xyz, vec3(3.2409699419, -1.5373831776, -0.4986107603)),
        dot(xyz, vec3(-0.9692436363, 1.8759675015, 0.0415175237)),
        dot(xyz, vec3(0.0556300797, -0.2039769589, 1.0569715142)));
    return lin_to_srgb(lin);
}
vec3 rgb_to_hsl(vec3 c) {
    float mx = max(max(c.r, c.g), c.b);
    float mn = min(min(c.r, c.g), c.b);
    float l = (mx + mn) * 0.5;
    float d = mx - mn;
    if (d < 1e-12) { return vec3(-1.0, 0.0, l); }
    float s = (l > 0.5) ? d / (2.0 - mx - mn) : d / (mx + mn);
    float h;
    if (mx == c.r) { h = mod((c.g - c.b) / d + 6.0, 6.0); }
    else if (mx == c.g) { h = (c.b - c.r) / d + 2.0; }
    else { h = (c.r - c.g) / d + 4.0; }
    return vec3(h * 60.0, s, l);
}
float hue2rgb(float p, float q, float t) {
    t = fract(t);
    if (t < 1.0 / 6.0) { return p + (q - p) * 6.0 * t; }
    if (t < 0.5) { return q; }
    if (t < 2.0 / 3.0) { return p + (q - p) * (2.0 / 3.0 - t) * 6.0; }
    return p;
}
vec3 hsl_to_rgb(vec3 hsl) {
    float h = (hsl.x >= 0.0 ? fract(hsl.x / 360.0) : 0.0);
    float s = clamp(hsl.y, 0.0, 1.0);
    float l = clamp(hsl.z, 0.0, 1.0);
    if (s <= 0.0) { return vec3(l); }
    float q = (l < 0.5) ? l * (1.0 + s) : l + s - l * s;
    float p = 2.0 * l - q;
    return vec3(hue2rgb(p, q, h + 1.0 / 3.0), hue2rgb(p, q, h), hue2rgb(p, q, h - 1.0 / 3.0));
}
vec3 srgb_to_hwb(vec3 c) {
    vec3 hsl = rgb_to_hsl(c);
    return vec3(hsl.x, min(min(c.r, c.g), c.b), 1.0 - max(max(c.r, c.g), c.b));
}
vec3 hwb_to_rgb(vec3 hwb) {
    if (hwb.y + hwb.z >= 1.0) {
        float gray = hwb.y / max(hwb.y + hwb.z, 1e-12);
        return vec3(gray);
    }
    vec3 base = hsl_to_rgb(vec3(hwb.x, 1.0, 0.5));
    return base * (1.0 - hwb.y - hwb.z) + vec3(hwb.y);
}
float hue_adj(float h1, float h2) {
    if (h2 - h1 > 180.0) { return h2 - 360.0; }
    if (h2 - h1 < -180.0) { return h2 + 360.0; }
    return h2;
}
vec3 to_space(vec3 c, int sp) {
    if (sp == 1) { return srgb_to_oklab(c); }
    if (sp == 2) { return srgb_to_lab(c); }
    if (sp == 4) { return rgb_to_hsl(c); }
    if (sp == 5) { return srgb_to_hwb(c); }
    if (sp == 3) {
        vec3 lab = srgb_to_lab(c);
        float ch = sqrt(lab.y * lab.y + lab.z * lab.z);
        float h = (ch < 1e-4) ? -1.0 : mod(degrees(atan(lab.z, lab.y)), 360.0);
        return vec3(lab.x, ch, h);
    }
    return c;
}
vec3 from_space(vec3 v, int sp) {
    if (sp == 1) { return oklab_to_srgb(v); }
    if (sp == 2) { return lab_to_srgb(v); }
    if (sp == 4) { return hsl_to_rgb(v); }
    if (sp == 5) { return hwb_to_rgb(v); }
    if (sp == 3) {
        float hr = radians(v.z >= 0.0 ? v.z : 0.0);
        return lab_to_srgb(vec3(v.x, v.y * cos(hr), v.y * sin(hr)));
    }
    return v;
}
vec4 mix_stops(vec4 c0, vec4 c1, float t, int sp) {
    if (sp == 0) {
        vec4 p0 = vec4(c0.rgb * c0.a, c0.a);
        vec4 p1 = vec4(c1.rgb * c1.a, c1.a);
        vec4 pm = mix(p0, p1, t);
        return (pm.a > 1e-6) ? vec4(pm.rgb / pm.a, pm.a) : vec4(0.0);
    }
    vec3 p0v = to_space(c0.rgb, sp);
    vec3 p1v = to_space(c1.rgb, sp);
    if (sp >= 3) {
        float h0 = p0v.z;
        float h1 = p1v.z;
        if (h0 < 0.0 && h1 < 0.0) { h0 = 0.0; h1 = 0.0; }
        else if (h0 < 0.0) { h0 = h1; }
        else if (h1 < 0.0) { h1 = h0; }
        p1v.z = hue_adj(h0, h1);
        p0v.z = h0;
    }
    float a = mix(c0.a, c1.a, t);
    if (a <= 1e-12) { return vec4(0.0); }
    vec3 m0 = p0v * c0.a;
    vec3 m1 = p1v * c1.a;
    float h_t = t;
    vec3 mixed;
    if (sp >= 3) {
        mixed = vec3(
            mix(m0.x, m1.x, h_t) / a,
            mix(m0.y, m1.y, h_t) / a,
            mix(p0v.z, p1v.z, h_t));
    } else {
        mixed = mix(m0, m1, h_t) / vec3(a);
    }
    return vec4(from_space(mixed, sp), a);
}

float bayer8(vec2 p) {
    int x = int(mod(p.x, 8.0));
    int y = int(mod(p.y, 8.0));
    int m[64] = int[](
        0,32,8,40,2,34,10,42, 48,16,56,24,50,18,58,26,
        12,44,4,36,14,46,6,38, 60,28,52,20,62,30,54,22,
        3,35,11,43,1,33,9,41, 51,19,59,27,49,17,57,25,
        15,47,7,39,13,45,5,37, 63,31,55,23,61,29,53,21);
    return (float(m[y * 8 + x]) + 0.5) / 64.0;
}

void main() {
    if (u_mode == 1) {
        // Radial parameter: mirrors core radial_t / tiny-skia's
        // two-point conical classification (simple / hard-ring /
        // concentric / strip / focal) and stage order, including
        // masked regions (transparent) and negative parameters
        // inside a well-behaved focal start circle. GLSL leaves
        // NaN/Inf behaviour of clamp/floor/sqrt/division undefined,
        // so every non-finite case is resolved explicitly below.
        float DT = 1.0 / 32768.0;
        float NT = 1.0 / 4096.0;
        float r0 = u_rg_fradius;
        vec2 F = u_rg_focal;
        if (r0 <= 0.0) { r0 = 0.0; F = u_rg_center; }
        float r1 = u_rg_radius;
        vec2 C = u_rg_center;
        vec2 dvec = C - F;
        float dlen = length(dvec);
        float dist = 0.0;
        bool masked = false;
        bool hard_ring = false;
        bool bad_geom = (r1 != r1) || (abs(r1) > 3.4028235e38) || (r1 < 0.0)
            || (r0 > 0.0 && ((r0 != r0) || (abs(r0) > 3.4028235e38)
                || (F.x != F.x) || (F.y != F.y)
                || (abs(F.x) > 3.4028235e38) || (abs(F.y) > 3.4028235e38)))
            || (C.x != C.x) || (C.y != C.y)
            || (abs(C.x) > 3.4028235e38) || (abs(C.y) > 3.4028235e38)
            || (dlen != dlen) || (abs(dlen) > 3.4028235e38);
        if (bad_geom) {
            masked = true;
        } else if (dlen <= DT) {
            if (abs(r0 - r1) <= DT) {
                if (u_rg_spread == 0 && r1 > DT) {
                    hard_ring = true;
                    float ht = distance(v_uv, F) / r1;
                    dist = (ht != ht) ? 0.0 : ((ht < 1.0) ? 0.0 : 1.0);
                } else {
                    masked = true;
                }
            } else if (r0 <= DT) {
                dist = distance(v_uv, F) / r1;
            } else if (max(r0, r1) <= NT || abs(r0 - r1) <= NT) {
                masked = true;
            } else {
                dist = (distance(v_uv, C) - r0) / (r1 - r0);
            }
        } else if (dlen <= NT) {
            if (max(r0, r1) <= NT || abs(r0 - r1) <= NT) {
                masked = true;
            } else {
                dist = (distance(v_uv, C) - r0) / (r1 - r0);
            }
        } else if (abs(r0 - r1) <= NT) {
            // Strip: t = x + sqrt(scaled_r0^2 - y^2) in the unit frame.
            vec2 v = v_uv - F;
            float xu = dot(v, dvec) / (dlen * dlen);
            float yu = (dvec.x * v.y - dvec.y * v.x) / (dlen * dlen);
            float sr0 = r0 / dlen;
            float rad = sr0 * sr0 - yu * yu;
            if (rad < 0.0 || (rad != rad)) {
                masked = true;
            } else {
                dist = xu + sqrt(rad);
            }
        } else {
            // Focal: on-circle / well-behaved / smaller / greater
            // stages, swap + negate + compensate adjustments.
            vec2 v = v_uv - F;
            float xu = dot(v, dvec) / (dlen * dlen);
            float yu = (dvec.x * v.y - dvec.y * v.x) / (dlen * dlen);
            float r0n = r0 / dlen;
            float r1n = r1 / dlen;
            float f = r0n / (r0n - r1n);
            bool swapped = false;
            if (abs(f - 1.0) <= NT) {
                float tmp = r0n; r0n = r1n; r1n = tmp;
                xu = 1.0 - xu;
                f = 0.0;
                swapped = true;
            }
            float denom = 1.0 - f;
            if (denom == 0.0 || (f != f) || (abs(f) > 3.4028235e38)
                || (denom != denom) || (abs(denom) > 3.4028235e38)) {
                masked = true;
            } else {
                float rr1 = r1n / abs(denom);
                float sgn = (denom < 0.0) ? -1.0 : 1.0;
                float p0 = 1.0 / rr1;
                bool on_circle = abs(1.0 - rr1) <= NT;
                bool well = !on_circle && rr1 > 1.0;
                float raw = 0.0;
                bool raw_nan = false;
                if (on_circle) {
                    float X = 0.5 * sgn * (xu - f);
                    float Y = 0.5 * sgn * yu;
                    if (X == 0.0) {
                        if (Y == 0.0) {
                            raw_nan = true;
                        } else {
                            // Stand-in for +inf (GLSL division by
                            // zero is undefined); spread below maps
                            // it exactly like the core +inf rules.
                            raw = 3.4028235e38;
                        }
                    } else {
                        raw = X + Y * Y / X;
                    }
                } else {
                    float d1 = rr1 * rr1 - 1.0;
                    float X = rr1 / d1 * sgn * (xu - f);
                    float Y = sgn * yu / sqrt(abs(d1));
                    if (well) {
                        raw = sqrt(X * X + Y * Y) - X * p0;
                    } else {
                        float disc = X * X - Y * Y;
                        if (disc < 0.0) {
                            raw_nan = true;
                        } else if (swapped || denom < 0.0) {
                            raw = -sqrt(disc) - X * p0;
                        } else {
                            raw = sqrt(disc) - X * p0;
                        }
                    }
                }
                if (!well && (raw_nan || !(raw > 0.0))) {
                    masked = true;
                } else {
                    float t = raw;
                    if (denom < 0.0) { t = -t; }
                    if (abs(f) > NT) { t += f; }
                    if (swapped) { t = 1.0 - t; }
                    dist = t;
                }
            }
        }
        if (masked) { frag_color = vec4(0.0); return; }
        // Spread beyond the gradient radius (mirrors core::gradient::apply_spread).
        // F-042: Decal (3) is transparent outside [0, 1] on both sides.
        if (!hard_ring) {
            if (u_rg_spread == 3) {
                if (!(dist >= 0.0 && dist <= 1.0)) { frag_color = vec4(0.0); return; }
            } else if (dist != dist) {
                dist = 0.0;
            } else if (u_rg_spread == 1) {
                dist = (abs(dist) > 3.4028235e38) ? 0.0 : fract(dist);
            } else if (u_rg_spread == 2) {
                if (abs(dist) > 3.4028235e38) {
                    dist = 0.0;
                } else {
                    float m = mod(dist, 2.0);
                    dist = (m <= 1.0) ? m : 2.0 - m;
                }
            } else {
                dist = (dist > 1.0) ? 1.0 : ((dist < 0.0) ? 0.0 : dist);
            }
        }

        vec4 color = u_rg_stops[0];
        for (int i = 0; i < u_rg_stop_count - 1; i++) {
            if (dist >= u_rg_offsets[i] && dist <= u_rg_offsets[i + 1]) {
                float range = u_rg_offsets[i + 1] - u_rg_offsets[i];
                float t = (range > 0.0001) ? (dist - u_rg_offsets[i]) / range : 0.0;
                // F-059/F-062: premultiplied mixing in the selected
                // interpolation space (core parity).
                color = mix_stops(u_rg_stops[i], u_rg_stops[i + 1], t, u_rg_interp);
                break;
            }
        }
        if (u_rg_stop_count > 0 && dist >= u_rg_offsets[u_rg_stop_count - 1]) {
            color = u_rg_stops[u_rg_stop_count - 1];
        }
        frag_color = color;
    } else if (u_mode == 2) {
        // F-084: SDF glyph coverage -- atlas alpha stores signed
        // distance mapped to 0.5 at the edge; derivative-width
        // smoothstep keeps edges crisp at any scale.
        vec4 t = texture(u_tex, v_uv);
        float aa = fwidth(t.a);
        float cov = smoothstep(0.5 - aa, 0.5 + aa, t.a);
        frag_color = vec4(v_color.rgb * t.rgb * cov, v_color.a * cov);
    } else if (u_img_filter == 1) {
        // F-077: Catmull-Rom bicubic over u_tex (premultiplied),
        // tinted by vertex color like the plain textured path.
        vec2 ts = u_img_texel;
        vec2 p = v_uv / ts - 0.5;
        vec2 ip = floor(p);
        vec2 fp = p - ip;
        // Catmull-Rom weights per axis (w0..w3 for -1,0,1,2 taps).
        float x2 = fp.x * fp.x;
        float y2 = fp.y * fp.y;
        vec4 wx = vec4(-0.5 * fp.x + x2 - 0.5 * fp.x * x2,
                       1.0 - 2.5 * x2 + 1.5 * x2 * fp.x,
                       0.5 * fp.x + 2.0 * x2 - 1.5 * x2 * fp.x,
                       -0.5 * x2 + 0.5 * x2 * fp.x);
        vec4 wy = vec4(-0.5 * fp.y + y2 - 0.5 * fp.y * y2,
                       1.0 - 2.5 * y2 + 1.5 * y2 * fp.y,
                       0.5 * fp.y + 2.0 * y2 - 1.5 * y2 * fp.y,
                       -0.5 * y2 + 0.5 * y2 * fp.y);
        vec4 acc = vec4(0.0);
        for (int j = -1; j <= 2; j++) {
            for (int i = -1; i <= 2; i++) {
                vec2 tc = (ip + vec2(float(i), float(j)) + 0.5) * ts;
                acc += texture(u_tex, tc) * wx[i + 1] * wy[j + 1];
            }
        }
        frag_color = clamp(acc, 0.0, 1.0) * v_color;
    } else {
        // Default: textured * vertex color (solid fills + linear gradients)
        frag_color = texture(u_tex, v_uv) * v_color;
    }
    // F-109: ordered dither (RGB only, alpha untouched -- core parity).
    if (u_dither == 1 && u_mode != 2) {
        float b = bayer8(gl_FragCoord.xy);
        frag_color.rgb = clamp(frag_color.rgb + (b - 0.5) / 255.0, 0.0, 1.0);
    }
}
"#;

/// Mask composite (F-034): element texture times the mask's
/// luminance (premultiplied storage makes dot(rgb) = luminancexalpha),
/// tinted by the vertex color (premultiplied layer opacity).
pub const MASK_FRAG_SRC: &str = r#"
#version 330 core
in vec2 v_uv;
in vec4 v_color;
out vec4 frag_color;

uniform sampler2D u_tex;
uniform sampler2D u_mask;
uniform float u_mask_alpha;

void main() {
    vec4 e = texture(u_tex, v_uv);
    vec4 m = texture(u_mask, v_uv);
    // F-052: alpha mode multiplies by m.a; luminance mode by
    // dot(rgb) (premultiplied storage makes that luminance x alpha).
    float lum = (u_mask_alpha > 0.5)
        ? m.a
        : dot(m.rgb, vec3(0.2125, 0.7154, 0.0721));
    frag_color = vec4(e.rgb * lum, e.a * lum) * v_color;
}
"#;

/// Morphology filter pass (F-054): per-channel min (erode, mode 1) /
/// max (dilate, mode 2) over the (u_radius) neighborhood, convolve
/// (mode 3), turbulence (mode 4), displacement (mode 5),
/// turbulence-map displacement (mode 9, F-118), surface-map
/// displacement (mode 10, F-124), edge-clamped
/// by the sampler. Radius is clamped to 32px by the caller.
pub const FILTER_FRAG_SRC: &str = r#"
#version 330 core
in vec2 v_uv;
out vec4 frag_color;
uniform sampler2D u_src;
uniform sampler2D u_sharp;
uniform sampler2D u_map;
uniform int u_style;
uniform vec2 u_origin; // surface-space origin of texel (0,0)
uniform vec2 u_texel;
uniform vec2 u_radius;
uniform int u_mode;
uniform float u_kernel[49];
uniform vec2 u_kdims;
uniform vec2 u_target;
uniform float u_scale;
uniform float u_bias;
uniform int u_preserve;
uniform vec2 u_tfreq;
uniform int u_seed;
uniform int u_octaves;
uniform int u_ttype;
uniform vec4 u_disp;

float hash2(ivec2 p, uint seed, uint ch) {
    uint h = seed ^ (ch * 0x9E3779B9u);
    h ^= uint(p.x) * 0x85EBCA6Bu;
    h ^= uint(p.y) * 0xC2B2AE35u;
    h ^= h >> 13u;
    h *= 0x27D4EB2Fu;
    h ^= h >> 15u;
    return float(h) / 4294967296.0;
}
float vnoise(vec2 p, uint seed, uint ch) {
    ivec2 ip = ivec2(floor(p));
    vec2 fp = p - vec2(ip);
    vec2 u = fp * fp * (3.0 - 2.0 * fp);
    float a = hash2(ip, seed, ch);
    float b = hash2(ip + ivec2(1, 0), seed, ch);
    float c = hash2(ip + ivec2(0, 1), seed, ch);
    float d = hash2(ip + ivec2(1, 1), seed, ch);
    return mix(mix(a, b, u.x), mix(c, d, u.x), u.y);
}
vec2 fbm(vec2 p, uint seed, uint ch) {
    float fractal = 0.0;
    float ridged = 0.0;
    float norm = 0.0;
    float amp = 0.5;
    for (int oct = 0; oct < u_octaves; oct++) {
        float n = vnoise(p, seed + uint(oct) * 101u, ch);
        fractal += amp * n;
        ridged += amp * abs(2.0 * n - 1.0);
        norm += amp;
        p *= 2.0;
        amp *= 0.5;
    }
    if (norm <= 0.0) { norm = 1.0; }
    return vec2(fractal / norm, ridged / norm);
}

void main() {
    if (u_mode == 8) {
        // F-105: mask style -- restyle blurred alpha against sharp.
        vec4 b = texture(u_src, v_uv);
        float s = texture(u_sharp, v_uv).a;
        float styled = b.a;
        if (u_style == 1 || u_style == 3) { if (s > 0.0) styled = 1.0; }
        else if (u_style == 2) { if (!(s > 0.0)) styled = 0.0; }
        vec3 rgb = b.a > 0.0 ? clamp(b.rgb * (styled / b.a), 0.0, 1.0) : vec3(0.0);
        frag_color = vec4(rgb, styled);
        return;
    }
    if (u_mode == 4) {
        vec2 px = v_uv / u_texel + u_origin;
        vec4 col = vec4(0.0);
        for (int ch = 0; ch < 4; ch++) {
            vec2 ft = fbm(px * u_tfreq, uint(u_seed), uint(ch));
            float v = (u_ttype == 1) ? ft.x : ft.y;
            col[ch] = clamp(v, 0.0, 1.0);
        }
        frag_color = col;
        return;
    }
    if (u_mode == 5) {
        vec4 c = texture(u_src, v_uv);
        float xc = c[int(u_disp.y + 0.5)];
        float yc = c[int(u_disp.z + 0.5)];
        vec2 off = vec2(xc - 0.5, yc - 0.5) * u_disp.x * u_texel;
        frag_color = texture(u_src, v_uv + off);
        return;
    }
    if (u_mode == 9) {
        // F-118: displacement by a generated turbulence map.
        vec2 px = v_uv / u_texel + u_origin;
        vec4 mapc = vec4(0.0);
        for (int ch = 0; ch < 4; ch++) {
            vec2 ft = fbm(px * u_tfreq, uint(u_seed), uint(ch));
            mapc[ch] = clamp((u_ttype == 1) ? ft.x : ft.y, 0.0, 1.0);
        }
        float xc = mapc[int(u_disp.y + 0.5)];
        float yc = mapc[int(u_disp.z + 0.5)];
        vec2 off = vec2(xc - 0.5, yc - 0.5) * u_disp.x * u_texel;
        frag_color = texture(u_src, v_uv + off);
        return;
    }
    if (u_mode == 10) {
        // F-124: displacement by a rendered surface map (u_map).
        vec4 mc = texture(u_map, v_uv);
        float xc = mc[int(u_disp.y + 0.5)];
        float yc = mc[int(u_disp.z + 0.5)];
        vec2 off = vec2(xc - 0.5, yc - 0.5) * u_disp.x * u_texel;
        frag_color = texture(u_src, v_uv + off);
        return;
    }
    if (u_mode == 6 || u_mode == 7) {
        // F-076: diffuse (6) / specular (7) lighting; params packed
        // in u_kernel (see glass.rs draw_filter_pass).
        float ku = clamp(u_kernel[3], 1.0, 64.0);
        float axm = texture(u_src, v_uv - vec2(ku * u_texel.x, 0.0)).a;
        float axp = texture(u_src, v_uv + vec2(ku * u_texel.x, 0.0)).a;
        float aym = texture(u_src, v_uv - vec2(0.0, ku * u_texel.y)).a;
        float ayp = texture(u_src, v_uv + vec2(0.0, ku * u_texel.y)).a;
        vec3 n = normalize(vec3(-(axp - axm) / (2.0 * ku) * u_kernel[0],
                                 -(ayp - aym) / (2.0 * ku) * u_kernel[0], 1.0));
        vec2 px = v_uv / u_texel + u_origin;
        float ltype = u_kernel[8];
        vec3 L;
        float atten = 1.0;
        if (ltype < 0.5) {
            float az = u_kernel[9];
            float el = u_kernel[10];
            L = vec3(cos(el) * cos(az), cos(el) * sin(az), sin(el));
        } else {
            vec3 lp = vec3(u_kernel[9], u_kernel[10], u_kernel[11]);
            L = normalize(lp - vec3(px, 0.0));
            if (ltype > 1.5) {
                vec3 sdir = normalize(vec3(u_kernel[12], u_kernel[13], u_kernel[14]) - lp);
                float ca = dot(-L, sdir);
                atten = (ca < cos(u_kernel[15])) ? 0.0 : pow(max(ca, 0.0), u_kernel[16]);
            }
        }
        float inten;
        if (u_mode == 7) {
            vec3 H = normalize(L + vec3(0.0, 0.0, 1.0));
            inten = u_kernel[1] * pow(max(dot(n, H), 0.0), u_kernel[2]) * atten;
        } else {
            inten = u_kernel[1] * max(dot(n, L), 0.0) * atten;
        }
        float aout = texture(u_src, v_uv).a * u_kernel[7];
        vec3 rgb = vec3(u_kernel[4], u_kernel[5], u_kernel[6]) * max(inten, 0.0) * aout;
        frag_color = vec4(rgb, aout);
        return;
    }
    if (u_mode == 3) {
        vec4 acc = vec4(0.0);
        int kw = int(u_kdims.x + 0.5);
        int kh = int(u_kdims.y + 0.5);
        for (int j = 0; j < kh; j++) {
            for (int i = 0; i < kw; i++) {
                vec2 off = (vec2(float(i), float(j)) - u_target) * u_texel;
                acc += texture(u_src, v_uv + off) * u_kernel[j * kw + i];
            }
        }
        vec4 r = clamp(acc / u_scale + vec4(u_bias), 0.0, 1.0);
        if (u_preserve == 1) { r.a = texture(u_src, v_uv).a; }
        frag_color = r;
        return;
    }
    vec4 acc = texture(u_src, v_uv);
    int rx = int(u_radius.x + 0.5);
    int ry = int(u_radius.y + 0.5);
    for (int y = -ry; y <= ry; y++) {
        for (int x = -rx; x <= rx; x++) {
            vec4 c = texture(u_src, v_uv + vec2(float(x) * u_texel.x, float(y) * u_texel.y));
            acc = (u_mode == 1) ? min(acc, c) : max(acc, c);
        }
    }
    frag_color = acc;
}
"#;

/// F-078: arithmetic layer composite (premultiplied):
/// `clamp(k1*Cs*Cb + k2*Cs + k3*Cb + k4)` per channel, Cs scaled
/// by opacity and sampled at `v_uv + u_off` (layer offset).
pub const ARITH_FRAG_SRC: &str = r#"
#version 330 core
in vec2 v_uv;
out vec4 frag_color;
uniform sampler2D u_src;
uniform sampler2D u_dst;
uniform sampler2D u_mask;
uniform float u_use_mask;
uniform vec4 u_k;
uniform float u_opacity;
uniform vec2 u_off;
void main() {
    vec4 cs = texture(u_src, v_uv + u_off) * u_opacity;
    if (u_use_mask > 0.5) {
        vec4 m = texture(u_mask, v_uv);
        float lum = u_use_mask > 1.5 ? m.a : dot(m.rgb, vec3(0.2125, 0.7154, 0.0721));
        cs *= lum;
    }
    vec4 cb = texture(u_dst, v_uv);
    frag_color = clamp(u_k.x * cs * cb + u_k.y * cs + u_k.z * cb + u_k.w, 0.0, 1.0);
}
"#;

/// F-117: separable layer composite (premultiplied in/out),
/// W3C formula against the destination copy. Mode indices mirror
/// the Vulkan/WebGPU sep pipeline: 0 multiply, 1 screen,
/// 2 overlay, 3 darken, 4 lighten, 5 color-dodge, 6 color-burn,
/// 7 hard-light, 8 soft-light, 9 difference, 10 exclusion,
/// 11 hue, 12 saturation, 13 color, 14 luminosity.
pub const SEP_FRAG_SRC: &str = r#"
#version 330 core
in vec2 v_uv;
out vec4 frag_color;
uniform sampler2D u_src;
uniform sampler2D u_dst;
uniform sampler2D u_mask;
uniform float u_use_mask;
uniform int u_mode;
uniform float u_opacity;
uniform vec2 u_off;
float lum(vec3 c) { return dot(c, vec3(0.3, 0.59, 0.11)); }
float sat(vec3 c) { return max(c.r, max(c.g, c.b)) - min(c.r, min(c.g, c.b)); }
vec3 clip_color(vec3 c) {
    float l = lum(c);
    float n = min(min(c.r, c.g), c.b);
    float x = max(max(c.r, c.g), c.b);
    if (n < 0.0) { c = l + (c - l) * l / (l - n); }
    if (x > 1.0) { c = l + (c - l) * (1.0 - l) / (x - l); }
    return c;
}
vec3 set_lum(vec3 c, float l) { return clip_color(c + (l - lum(c))); }
float set_sat_comp(float v, float mx, float mn, float mid, float s) {
    if (v == mx) { return s; }
    if (v == mn) { return 0.0; }
    return ((mid - mn) * s) / (mx - mn);
}
vec3 set_sat(vec3 c, float s) {
    float mx = max(c.r, max(c.g, c.b));
    float mn = min(c.r, min(c.g, c.b));
    if (mx > mn) {
        float mid = c.r + c.g + c.b - mx - mn;
        c.r = set_sat_comp(c.r, mx, mn, mid, s);
        c.g = set_sat_comp(c.g, mx, mn, mid, s);
        c.b = set_sat_comp(c.b, mx, mn, mid, s);
    } else {
        c = vec3(0.0);
    }
    return c;
}
float soft_light_d(float cb) {
    if (cb <= 0.25) { return ((16.0 * cb - 12.0) * cb + 4.0) * cb; }
    return sqrt(cb);
}
vec3 blend_fn(int mode, vec3 cb, vec3 cs) {
    if (mode == 0) { return cb * cs; }
    if (mode == 1) { return cb + cs - cb * cs; }
    if (mode == 2) {
        vec3 hi = vec3(1.0) - 2.0 * (vec3(1.0) - cb) * (vec3(1.0) - cs);
        vec3 lo = 2.0 * cb * cs;
        return mix(hi, lo, step(cb, vec3(0.5)));
    }
    if (mode == 3) { return min(cb, cs); }
    if (mode == 4) { return max(cb, cs); }
    if (mode == 5) {
        vec3 dodged = cb / max(vec3(1.0) - cs, vec3(1e-5));
        return mix(dodged, vec3(1.0), step(vec3(1.0), cs));
    }
    if (mode == 6) {
        vec3 burned = vec3(1.0) - (vec3(1.0) - cb) / max(cs, vec3(1e-5));
        return mix(max(burned, vec3(0.0)), vec3(0.0), vec3(1.0) - step(vec3(1e-5), cs));
    }
    if (mode == 7) {
        vec3 hi = vec3(1.0) - 2.0 * (vec3(1.0) - cb) * (vec3(1.0) - cs);
        vec3 lo = 2.0 * cb * cs;
        return mix(hi, lo, step(cs, vec3(0.5)));
    }
    if (mode == 8) {
        vec3 d = vec3(soft_light_d(cb.r), soft_light_d(cb.g), soft_light_d(cb.b));
        vec3 lo = ((1.0 - 2.0 * cs) * cb * cb + 2.0 * cs * cb);
        return mix(d, lo, step(cs, vec3(0.5)));
    }
    if (mode == 9) { return abs(cb - cs); }
    if (mode == 10) { return cb + cs - 2.0 * cb * cs; }
    if (mode == 11) { return set_lum(set_sat(cs, sat(cb)), lum(cb)); }
    if (mode == 12) { return set_lum(set_sat(cb, sat(cs)), lum(cb)); }
    if (mode == 13) { return set_lum(cs, lum(cb)); }
    if (mode == 14) { return set_lum(cb, lum(cs)); }
    return cs;
}
void main() {
    vec4 s = texture(u_src, v_uv + u_off) * u_opacity;
    // F-134 (F-02): masked layers multiply by the mask surface
    // (1 = luminance, 2 = alpha; mirrors the VK/WG sep pass).
    if (u_use_mask > 0.5) {
        vec4 m = texture(u_mask, v_uv);
        float lum = u_use_mask > 1.5 ? m.a : dot(m.rgb, vec3(0.2125, 0.7154, 0.0721));
        s *= lum;
    }
    vec4 d = texture(u_dst, v_uv);
    float sa = s.a;
    float da = d.a;
    vec3 cs = sa > 0.0 ? s.rgb / max(sa, 1e-5) : vec3(0.0);
    vec3 cb = da > 0.0 ? d.rgb / max(da, 1e-5) : vec3(0.0);
    vec3 b = blend_fn(u_mode, cb, cs);
    float ao = sa + da - sa * da;
    vec3 co = sa * (1.0 - da) * cs + sa * da * b + (1.0 - sa) * da * cb;
    frag_color = vec4(co * ao, ao);
}
"#;

/// F-123: vertex stage prepended to user WGSL for custom
/// shaders (audit #43 narrow slice). GL NDC is y-up (same
/// convention as the WebGPU variant).
pub const CUSTOM_VS_WGSL: &str = r#"
struct BitrasFrame { rect: vec4<f32>, viewport: vec4<f32> };
@group(0) @binding(1) var<uniform> bitras_frame: BitrasFrame;
struct BitrasVsOut { @builtin(position) pos: vec4<f32>, @location(0) uv: vec2<f32> };
@vertex fn bitras_vs(@builtin(vertex_index) vi: u32) -> BitrasVsOut {
    var corners = array<vec2<f32>, 3>(vec2<f32>(0.0, 0.0), vec2<f32>(2.0, 0.0), vec2<f32>(0.0, 2.0));
    let c = corners[vi];
    let px = bitras_frame.rect.xy + c * bitras_frame.rect.zw;
    var out: BitrasVsOut;
    out.pos = vec4<f32>(
        px.x / bitras_frame.viewport.x * 2.0 - 1.0,
        1.0 - px.y / bitras_frame.viewport.y * 2.0,
        0.0, 1.0);
    out.uv = c;
    return out;
}
"#;

pub const BLUR_VERT_SRC: &str = r#"
#version 330 core
layout(location = 0) in vec2 a_pos;
layout(location = 1) in vec2 a_uv;
out vec2 v_uv;
void main() {
    v_uv = a_uv;
    gl_Position = vec4(a_pos * 2.0 - 1.0, 0.0, 1.0);
}
"#;

pub const BLUR_FRAG_SRC: &str = r#"
#version 330 core
in vec2 v_uv;
out vec4 frag_color;
uniform sampler2D u_src;
uniform vec2 u_texel_dir; // (1/w, 0) for H-pass, (0, 1/h) for V-pass
uniform int u_radius;

// Gaussian blur with sigma = radius / 2.0
// Uses separable 1D kernel for efficient O(n) per pixel
void main() {
    float sigma = max(float(u_radius) * 0.5, 1.0);
    float two_sigma_sq = 2.0 * sigma * sigma;
    vec4 sum = vec4(0.0);
    float weight_sum = 0.0;

    for (int i = -u_radius; i <= u_radius; i++) {
        float fi = float(i);
        float weight = exp(-(fi * fi) / two_sigma_sq);
        sum += texture(u_src, v_uv + u_texel_dir * fi) * weight;
        weight_sum += weight;
    }
    frag_color = sum / weight_sum;
}
"#;

/// Kawase dual-filter blur: an isotropic 9-tap kernel (center + four
/// diagonals + four axes) weighted 1/4, 1/8, 1/16 and offset by `u_offset`
/// texels. Invoked once per pass from the shared schedule in
/// [`bitras_core::blur`], ping-ponging between the two blur textures --
/// the GPU counterpart of the software backend's `kawase_pass`.
///
/// A `u_offset` of 0 collapses every tap onto the center texel, which
/// reproduces the source exactly (used to move the result into the final
/// texture after an odd number of passes).
pub const KAWASE_FRAG_SRC: &str = r#"
#version 330 core
in vec2 v_uv;
out vec4 frag_color;
uniform sampler2D u_src;
uniform vec2 u_texel;   // (1/w, 1/h)
uniform float u_offset; // texel offset for this pass

void main() {
    vec2 o = u_texel * u_offset;
    vec4 c = texture(u_src, v_uv) * 0.25;
    c += texture(u_src, v_uv + vec2( o.x,  o.y)) * 0.125;
    c += texture(u_src, v_uv + vec2(-o.x,  o.y)) * 0.125;
    c += texture(u_src, v_uv + vec2( o.x, -o.y)) * 0.125;
    c += texture(u_src, v_uv + vec2(-o.x, -o.y)) * 0.125;
    c += texture(u_src, v_uv + vec2( o.x,  0.0)) * 0.0625;
    c += texture(u_src, v_uv + vec2(-o.x,  0.0)) * 0.0625;
    c += texture(u_src, v_uv + vec2( 0.0,  o.y)) * 0.0625;
    c += texture(u_src, v_uv + vec2( 0.0, -o.y)) * 0.0625;
    frag_color = c;
}
"#;

pub const COMP_VERT_SRC: &str = r#"
#version 330 core
layout(location = 0) in vec2 a_pos;
layout(location = 1) in vec2 a_uv;
out vec2 v_uv;
uniform mat4 u_proj;
void main() {
    v_uv = a_uv;
    gl_Position = u_proj * vec4(a_pos, 0.0, 1.0);
}
"#;

pub const COMP_FRAG_SRC: &str = r#"
#version 330 core
in vec2 v_uv;
out vec4 frag_color;
uniform sampler2D u_src;
uniform int u_style; // 0 normal 1 outer 2 inner 3 solid (F-067)
uniform vec2 u_interior; // (x0, y0) of the unblurred shadow rect in tex coords
uniform vec2 u_interior_wh;
void main() {
    vec4 c = texture(u_src, v_uv);
    if (u_style == 1) {
        // Outer: interior fully opaque.
        vec2 lo = u_interior;
        vec2 hi = u_interior + u_interior_wh;
        vec2 p = v_uv * vec2(1.0); // uv is already region-normalized
        if (p.x >= lo.x && p.x < hi.x && p.y >= lo.y && p.y < hi.y) {
            float a = 1.0;
            float ia = c.a;
            if (ia < a) {
                c.rgb *= (a / max(ia, 1e-6));
                c.a = a;
            }
        }
    } else if (u_style == 2) {
        vec2 lo = u_interior;
        vec2 hi = u_interior + u_interior_wh;
        vec2 p = v_uv;
        float inside = (p.x >= lo.x && p.x < hi.x && p.y >= lo.y && p.y < hi.y) ? 1.0 : 0.0;
        c *= inside;
    } else if (u_style == 3) {
        // Solid: interior plateau at the blurred field's max is
        // approximated by the unblurred rect alpha (interior boost).
        vec2 lo = u_interior;
        vec2 hi = u_interior + u_interior_wh;
        vec2 p = v_uv;
        if (p.x >= lo.x && p.x < hi.x && p.y >= lo.y && p.y < hi.y) {
            c.a = max(c.a, 0.999);
        }
    }
    frag_color = c;
}
"#;

pub const GLASS_FRAG_SRC: &str = r#"
#version 330 core
in vec2 v_uv;
out vec4 frag_color;

uniform sampler2D u_src;    // blurred backdrop region texture
uniform vec2  u_size;       // blur texture size in pixels
uniform vec4  u_rect;       // panel rect in blur-texture pixel coords (x, y, w, h)
uniform vec4  u_radius;     // per-corner radii [TL, TR, BR, BL]
uniform vec4  u_tint;       // glass tint colour (straight, alpha < 1)
uniform float u_edge;       // fresnel border strength

void main() {
    vec2 px = v_uv * u_size;
    vec2 center = u_rect.xy + u_rect.zw * 0.5;
    vec2 p = px - center;
    vec2 b = u_rect.zw * 0.5;
    // Per-corner select in [TL,TR,BR,BL] order; p is rect-centred, y-down.
    float rt = p.x >= 0.0 ? u_radius.y : u_radius.x;
    float rb = p.x >= 0.0 ? u_radius.z : u_radius.w;
    float rr = p.y >= 0.0 ? rb : rt;
    vec2 q = abs(p) - b + rr;
    float d = length(max(q, 0.0)) + min(max(q.x, q.y), 0.0) - rr;
    float a = clamp(0.5 - d, 0.0, 1.0);
    if (a <= 0.0) {
        frag_color = vec4(0.0, 0.0, 0.0, 0.0);
        return;
    }

    vec4 back = texture(u_src, v_uv);
    vec3 col = u_tint.rgb * u_tint.a + back.rgb * (1.0 - u_tint.a);
    float alpha = u_tint.a + back.a * (1.0 - u_tint.a);

    // Fresnel border: soft 3px bevel inside the rounded edge (Raven
    // `1 + d/bevel`), the same contract as the software backend. The light
    // contributes to alpha too, so it survives over a transparent frame.
    float line = clamp(1.0 + d / 3.0, 0.0, 1.0);
    float e = u_edge * a * line;
    col = col + (vec3(1.0) - col) * e;
    alpha = alpha + (1.0 - alpha) * e;

    frag_color = vec4(col, alpha * a);
}
"#;

/// Lit-glass composite: same SDF/tint pipeline as [`GLASS_FRAG_SRC`]
/// plus a packed fluence grid, glass optics, and Beer-Lambert
/// absorption. Uniform layouts mirror `core::lighting::GlassOptics`
/// packing: `u_opt0` = thickness/bevel/ior/dispersion,
/// `u_opt1` = frost/rim/tilt/legacy, `u_opt2` = absorption RGB + mode
/// (0 legacy distance rim, 1 photometric normal Fresnel). The CPU
/// reference is `bitras_core::lighting::lit_glass_rgb`.
pub const LIT_GLASS_FRAG_SRC: &str = r#"
#version 330 core
in vec2 v_uv;
out vec4 frag_color;

uniform sampler2D u_src;       // blurred backdrop region texture
uniform sampler2D u_fluence;   // packed fluence grid (R = fluence)
uniform vec2  u_size;          // blur texture size in pixels
uniform vec2  u_fluence_size;  // fluence grid texel size
uniform vec4  u_rect;          // panel rect in blur-texture pixel coords (x, y, w, h)
uniform vec4  u_radius;        // per-corner radii [TL, TR, BR, BL]
uniform vec4  u_tint;          // glass tint colour (straight, alpha < 1)
uniform vec4  u_opt0;          // thickness, bevel, ior, dispersion
uniform vec4  u_opt1;          // frost, rim_strength, normal_tilt_deg, legacy
uniform vec4  u_opt2;          // absorption rgb, mode (0 legacy, 1 photometric)

float fluence_sample(vec2 uv_panel) {
    // Packed as value / 4 in R8 so 0..4 fits an unorm texture.
    return texture(u_fluence, clamp(uv_panel, vec2(0.0), vec2(1.0))).r * 4.0;
}

void main() {
    vec2 px = v_uv * u_size;
    vec2 center = u_rect.xy + u_rect.zw * 0.5;
    vec2 p = px - center;
    vec2 b = u_rect.zw * 0.5;
    float rt = p.x >= 0.0 ? u_radius.y : u_radius.x;
    float rb = p.x >= 0.0 ? u_radius.z : u_radius.w;
    float rr = p.y >= 0.0 ? rb : rt;
    vec2 q = abs(p) - b + rr;
    float d = length(max(q, 0.0)) + min(max(q.x, q.y), 0.0) - rr;
    float a = clamp(0.5 - d, 0.0, 1.0);
    if (a <= 0.0) {
        frag_color = vec4(0.0, 0.0, 0.0, 0.0);
        return;
    }

    bool photometric = u_opt2.w > 0.5;
    vec2 panel_uv = (px - u_rect.xy) / max(u_rect.zw, vec2(1.0));
    float fluence = clamp(fluence_sample(panel_uv), 0.0, 4.0);

    // Panel normal: flat except near the bevel, where it tilts
    // toward the nearest edge gradient (mirrors core::glass_panel_normal).
    vec3 normal = vec3(0.0, 0.0, 1.0);
    float bevel = u_opt0.y;
    if (photometric && bevel > 0.5 && d > -bevel) {
        vec2 g2 = normalize(p + vec2(1e-5));
        float edge_t = clamp(d / bevel, -1.0, 0.0);
        float tilt = radians(u_opt1.z) * (1.0 + edge_t);
        normal = normalize(vec3(g2 * sin(tilt), cos(tilt)));
    }

    // Refraction: sample the blurred backdrop shifted along the
    // panel-plane normal by a thickness-scaled amount near the bevel.
    vec2 sample_uv = v_uv;
    if (photometric) {
        float edge_w = bevel > 0.5 ? bevel * (1.0 + u_opt1.x) : 3.0;
        float edge_factor = clamp(1.0 + d / max(edge_w, 1e-4), 0.0, 1.0);
        float shift_px = u_opt0.x * 0.08 * edge_factor;
        vec2 shift_texel = normal.xy * shift_px / max(u_size, vec2(1.0));
        sample_uv = clamp(v_uv + shift_texel, vec2(0.0), vec2(1.0));
    }
    vec4 back = texture(u_src, sample_uv);
    if (photometric && abs(u_opt0.w) > 1e-6) {
        float spread = u_opt0.w * 40.0;
        vec2 off = normal.xy * spread / max(u_size, vec2(1.0));
        vec4 b0 = texture(u_src, clamp(sample_uv - off, vec2(0.0), vec2(1.0)));
        vec4 b2 = texture(u_src, clamp(sample_uv + off, vec2(0.0), vec2(1.0)));
        back = vec4(b0.r, back.g, b2.b, back.a);
    }
    vec3 absorbed = back.rgb;
    if (photometric) {
        float travel = u_opt0.x * (1.0 + 0.5 * u_opt1.x);
        absorbed *= exp(-u_opt2.rgb * travel);
    }
    vec3 col = u_tint.rgb * u_tint.a + absorbed * (1.0 - u_tint.a);
    float alpha = u_tint.a + back.a * (1.0 - u_tint.a);

    float rim;
    if (photometric) {
        float n = u_opt0.z;
        float f0 = pow((n - 1.0) / (n + 1.0), 2.0);
        float ndv = clamp(normal.z, 0.0, 1.0);
        float fresnel = f0 + (1.0 - f0) * pow(1.0 - ndv, 5.0);
        rim = clamp(u_opt1.y * fluence * fresnel * 4.0, 0.0, 1.0);
    } else {
        float edge_w = bevel > 0.5 ? bevel * (1.0 + u_opt1.x) : 3.0;
        float line = clamp(1.0 + d / max(edge_w, 1e-4), 0.0, 1.0);
        rim = clamp(u_opt1.y * fluence * line, 0.0, 1.0);
    }
    float e = rim * a;
    col = col + (vec3(1.0) - col) * e;
    alpha = alpha + (1.0 - alpha) * e;
    if (photometric) {
        float frost_mix = u_opt1.x * a * 0.25;
        col = mix(col, vec3(1.0), frost_mix);
    }

    frag_color = vec4(col, alpha * a);
}
"#;

// ---------------------------------------------------------------------------
// Vertex layout: pos(2) + uv(2) + color(4) = 8 floats = 32 bytes
// ---------------------------------------------------------------------------

pub const VERT_STRIDE: i32 = 32;

#[allow(clippy::too_many_arguments)]
#[inline]
pub fn push_vert(
    buf: &mut Vec<f32>,
    x: f32,
    y: f32,
    u: f32,
    v: f32,
    r: f32,
    g: f32,
    b: f32,
    a: f32,
) {
    buf.extend_from_slice(&[x, y, u, v, r, g, b, a]);
}

/// Emit 6 vertices (2 triangles) for a rectangle with uniform color.
#[inline]
pub fn emit_rect_verts(buf: &mut Vec<f32>, rect: &Rect, r: f32, g: f32, b: f32, a: f32) {
    let x0 = rect.x;
    let y0 = rect.y;
    let x1 = rect.x + rect.width;
    let y1 = rect.y + rect.height;

    // Triangle 1: TL, BL, BR
    push_vert(buf, x0, y0, 0.0, 0.0, r, g, b, a);
    push_vert(buf, x0, y1, 0.0, 1.0, r, g, b, a);
    push_vert(buf, x1, y1, 1.0, 1.0, r, g, b, a);
    // Triangle 2: TL, BR, TR
    push_vert(buf, x0, y0, 0.0, 0.0, r, g, b, a);
    push_vert(buf, x1, y1, 1.0, 1.0, r, g, b, a);
    push_vert(buf, x1, y0, 1.0, 0.0, r, g, b, a);
}

/// F-069: image quad with an explicit UV subrect `[u0,v0,u1,v1]`
/// (repeat tiles / nine-slice cells). `m` optionally transforms
/// the corners (rotation + active node transform).
#[allow(clippy::too_many_arguments)]
pub fn emit_image_quad(
    buf: &mut Vec<f32>,
    rect: &Rect,
    uv_rect: [f32; 4],
    r: f32,
    g: f32,
    b: f32,
    a: f32,
    m: Option<&[f32; 16]>,
) {
    let [u0, v0, u1, v1] = uv_rect;
    let x0 = rect.x;
    let y0 = rect.y;
    let x1 = rect.x + rect.width;
    let y1 = rect.y + rect.height;
    let (tlx, tly, trx, try_, blx, bly, brx, bry) = match m {
        Some(m) => {
            let (tlx, tly) = transform_point(m, x0, y0);
            let (trx, try_) = transform_point(m, x1, y0);
            let (blx, bly) = transform_point(m, x0, y1);
            let (brx, bry) = transform_point(m, x1, y1);
            (tlx, tly, trx, try_, blx, bly, brx, bry)
        }
        None => (x0, y0, x1, y0, x0, y1, x1, y1),
    };
    push_vert(buf, tlx, tly, u0, v0, r, g, b, a);
    push_vert(buf, blx, bly, u0, v1, r, g, b, a);
    push_vert(buf, brx, bry, u1, v1, r, g, b, a);
    push_vert(buf, tlx, tly, u0, v0, r, g, b, a);
    push_vert(buf, brx, bry, u1, v1, r, g, b, a);
    push_vert(buf, trx, try_, u1, v0, r, g, b, a);
}

/// D5: apply a column-major 4x4 matrix to a 2D point (z = 0 plane).
pub fn transform_point(m: &[f32; 16], x: f32, y: f32) -> (f32, f32) {
    let w = m[3] * x + m[7] * y + m[15];
    let w = if w.abs() < 1e-6 { 1.0 } else { w };
    (
        (m[0] * x + m[4] * y + m[12]) / w,
        (m[1] * x + m[5] * y + m[13]) / w,
    )
}

/// D5: textured quad with its four corners transformed.
#[allow(clippy::too_many_arguments)]
pub fn push_textured_quad_transformed(
    buf: &mut Vec<f32>,
    x0: f32,
    y0: f32,
    x1: f32,
    y1: f32,
    u0: f32,
    v0: f32,
    u1: f32,
    v1: f32,
    r: u8,
    g: u8,
    b: u8,
    a: u8,
    m: &[f32; 16],
) {
    let rf = r as f32 / 255.0;
    let gf = g as f32 / 255.0;
    let bf = b as f32 / 255.0;
    let af = a as f32 / 255.0;
    let (tlx, tly) = transform_point(m, x0, y0);
    let (trx, try_) = transform_point(m, x1, y0);
    let (blx, bly) = transform_point(m, x0, y1);
    let (brx, bry) = transform_point(m, x1, y1);
    push_vert(buf, blx, bly, u0, v1, rf, gf, bf, af);
    push_vert(buf, tlx, tly, u0, v0, rf, gf, bf, af);
    push_vert(buf, brx, bry, u1, v1, rf, gf, bf, af);
    push_vert(buf, tlx, tly, u0, v0, rf, gf, bf, af);
    push_vert(buf, brx, bry, u1, v1, rf, gf, bf, af);
    push_vert(buf, trx, try_, u1, v0, rf, gf, bf, af);
}

/// Column-major 4x4 orthographic projection: maps (0..w, 0..h) -> NDC.
pub fn ortho_projection(w: f32, h: f32) -> [f32; 16] {
    [
        2.0 / w,
        0.0,
        0.0,
        0.0,
        0.0,
        -2.0 / h,
        0.0,
        0.0,
        0.0,
        0.0,
        -1.0,
        0.0,
        -1.0,
        1.0,
        0.0,
        1.0,
    ]
}

/// Orthographic projection for a layer-sized target whose (0, 0)
/// maps to surface-space origin `(ox, oy)`. Geometry is emitted in
/// surface coordinates; this maps them into the layer's clip space.
pub fn ortho_projection_offset(w: f32, h: f32, ox: f32, oy: f32) -> [f32; 16] {
    [
        2.0 / w,
        0.0,
        0.0,
        0.0,
        0.0,
        -2.0 / h,
        0.0,
        0.0,
        0.0,
        0.0,
        -1.0,
        0.0,
        -1.0 - 2.0 * ox / w,
        1.0 + 2.0 * oy / h,
        0.0,
        1.0,
    ]
}

/// Sample gradient stops at parameter `t`  in  [0, 1]. Test helper -- production
/// gradients go through [`bitras_core::gradient`].
#[cfg(test)]
#[inline]
pub fn sample_gradient_stops(stops: &[GradientStop], t: f32) -> (f32, f32, f32, f32) {
    let c = bitras_core::gradient::sample_stops(stops, t);
    (c.r, c.g, c.b, c.a)
}

/// Push a textured quad (pos + UV + color) into the vertex buffer.
#[allow(clippy::too_many_arguments)]
pub fn push_textured_quad(
    buf: &mut Vec<f32>,
    x0: f32,
    y0: f32,
    x1: f32,
    y1: f32,
    u0: f32,
    v0: f32,
    u1: f32,
    v1: f32,
    r: u8,
    g: u8,
    b: u8,
    a: u8,
) {
    let rf = r as f32 / 255.0;
    let gf = g as f32 / 255.0;
    let bf = b as f32 / 255.0;
    let af = a as f32 / 255.0;
    // Triangle 1: BL, TL, TR
    push_vert(buf, x0, y1, u0, v1, rf, gf, bf, af);
    push_vert(buf, x0, y0, u0, v0, rf, gf, bf, af);
    push_vert(buf, x1, y1, u1, v1, rf, gf, bf, af);
    // Triangle 2: TL, BR, TR
    push_vert(buf, x0, y0, u0, v0, rf, gf, bf, af);
    push_vert(buf, x1, y1, u1, v1, rf, gf, bf, af);
    push_vert(buf, x1, y0, u1, v0, rf, gf, bf, af);
}

/// Full physical slab composite (GLSL twin of `PHYS_WGSL`): thick-slab
/// Snell/Fresnel/TIR trace, Cauchy dispersion, frost pyramid, GGX
/// sphere lights, shadow/caustic, studio env, GI fluence rim.
/// `p` derives from `gl_FragCoord` flipped into y-down pixels;
/// backdrop/pyramid reads convert to GL uv (`v = 1 - p.y/h`).
pub const PHYS_GLASS_FRAG_SRC: &str = r#"
#version 330 core
in vec2 v_uv;
out vec4 frag_color;
uniform sampler2D u_backdrop;
uniform sampler2D u_pyramid;
uniform sampler2D u_fluence;
uniform vec2 u_frame;       // target w,h
uniform float u_levels;     // pyramid level count
uniform float u_env;
uniform float u_shadow_str;
uniform float u_caustic;
uniform vec2 u_shadow_off;
uniform float u_shadow_blur;
uniform vec4 u_a;
uniform vec4 u_b;
uniform vec4 u_r;
uniform vec4 u_p0;
uniform vec4 u_p1;
uniform vec4 u_tint;
uniform vec4 u_light_pos[64];
uniform vec4 u_light_color[64];
uniform int u_light_count;
const float PI = 3.14159265;
const float CONTINUOUS_K = 1.52866483;
vec2 gluv(vec2 p) { return vec2(p.x / u_frame.x, 1.0 - p.y / u_frame.y); }
float fluence_at(vec2 q) {
    vec2 uv = clamp((q - u_a.xy) / max(u_a.zw, vec2(1.0)), vec2(0.0), vec2(1.0));
    return textureLod(u_fluence, uv, 0.0).r * 4.0;
}
float sd_continuous(vec2 p, vec2 halfv, float r) {
    float e = CONTINUOUS_K * r;
    vec2 q = halfv - abs(p);
    vec2 v = vec2(e) - q;
    if (v.x <= 0.0 || v.y <= 0.0) { return max(-q.x, -q.y); }
    float u = atan(v.y, v.x) * (4.0 / PI) - 1.0;
    float u2 = u * u;
    return length(v) - e * (1.14602295 + u2 * (-0.37573161 + u2 * (0.30796609 - 0.07724354 * u2)));
}
float sd_rrect(vec2 p, vec2 halfv, float r0) {
    if (r0 < 0.0) { return sd_continuous(p, halfv, min(-r0, min(halfv.x, halfv.y))); }
    float r = min(r0, min(halfv.x, halfv.y));
    vec2 q = abs(p) - halfv + vec2(r);
    return min(max(q.x, q.y), 0.0) + length(max(q, vec2(0.0))) - r;
}
float sminf(float a, float b, float k) {
    if (k <= 0.0) { return min(a, b); }
    float h = max(k - abs(a - b), 0.0) / k;
    return min(a, b) - h * h * k * 0.25;
}
float sdf(vec2 p) {
    float da = sd_rrect(p - (u_a.xy + u_a.zw * 0.5), u_a.zw * 0.5, u_r.x);
    if (u_b.z <= 0.0) { return da; }
    float db = sd_rrect(p - (u_b.xy + u_b.zw * 0.5), u_b.zw * 0.5, u_r.y);
    return mix(sminf(da, db, u_r.z), db, u_r.w);
}
float dome(vec2 p) {
    vec2 halfv = u_a.zw * 0.5;
    float ri = min(halfv.x, halfv.y);
    float dc = sd_rrect(p - (u_a.xy + halfv), halfv, ri);
    float x = clamp(-dc / ri, 0.0, 1.0);
    return u_p0.w * u_p1.w * x * x * (3.0 - 2.0 * x) * (1.0 - u_r.w);
}
float height_d(vec2 p, float d) {
    float thick = u_p0.x * u_p1.w;
    float bevel = max(u_p0.y, 1.0);
    float x = clamp(-d / bevel, 0.0, 1.0);
    float prof = sqrt(max(1.0 - (1.0 - x) * (1.0 - x), 0.0));
    return u_p0.z + thick * (0.04 + 0.96 * prof) + dome(p);
}
float heightf(vec2 p) { return height_d(p, sdf(p)); }
vec3 normal_at(vec2 p) {
    float e = 0.5;
    float hx = heightf(p + vec2(e, 0.0)) - heightf(p - vec2(e, 0.0));
    float hy = heightf(p + vec2(0.0, e)) - heightf(p - vec2(0.0, e));
    return normalize(vec3(-hx / (2.0 * e), -hy / (2.0 * e), 1.0));
}
float fresnelf(float cos_i, float n1, float n2) {
    float ci = clamp(cos_i, 0.0, 1.0);
    float s2 = (n1 / n2) * (n1 / n2) * (1.0 - ci * ci);
    if (s2 >= 1.0) { return 1.0; }
    float ct = sqrt(1.0 - s2);
    float rs = (n1 * ci - n2 * ct) / (n1 * ci + n2 * ct);
    float rp = (n1 * ct - n2 * ci) / (n1 * ct + n2 * ci);
    return 0.5 * (rs * rs + rp * rp);
}
vec3 env_gl(vec3 d) {
    float up = clamp(d.z, 0.0, 1.0);
    vec3 c = mix(vec3(0.006, 0.007, 0.011), vec3(0.030, 0.034, 0.046), up);
    vec3 boxd = normalize(vec3(-0.42, -0.58, 0.70));
    c += vec3(0.85, 0.88, 0.95) * smoothstep(0.80, 0.97, dot(d, boxd)) * 4.0;
    vec3 strip = normalize(vec3(0.80, 0.10, 0.59));
    c += vec3(0.55, 0.62, 0.80) * smoothstep(0.93, 0.99, dot(d, strip)) * 2.0;
    return c * u_env;
}
vec3 bspline(vec2 uv, float lod) {
    vec2 dim = vec2(textureSize(u_pyramid, int(lod)));
    vec2 st = uv * dim - 0.5;
    vec2 i = floor(st);
    vec2 f = st - i;
    vec2 w0 = (1.0 - f) * (1.0 - f) * (1.0 - f) / 6.0;
    vec2 w1 = (4.0 - 6.0 * f * f + 3.0 * f * f * f) / 6.0;
    vec2 w2 = (1.0 + 3.0 * f + 3.0 * f * f - 3.0 * f * f * f) / 6.0;
    vec2 w3 = f * f * f / 6.0;
    vec2 g0 = w0 + w1;
    vec2 g1 = w2 + w3;
    vec2 h0 = (i + vec2(-1.0) + w1 / g0 + 0.5) / dim;
    vec2 h1 = (i + vec2(1.0) + w3 / g1 + 0.5) / dim;
    vec3 a = textureLod(u_pyramid, vec2(h0.x, h0.y), lod).rgb;
    vec3 b = textureLod(u_pyramid, vec2(h1.x, h0.y), lod).rgb;
    vec3 c = textureLod(u_pyramid, vec2(h0.x, h1.y), lod).rgb;
    vec3 d = textureLod(u_pyramid, vec2(h1.x, h1.y), lod).rgb;
    return g0.y * (g0.x * a + g1.x * b) + g1.y * (g0.x * c + g1.x * d);
}
vec3 ui_at(vec2 p, float radius) {
    vec2 uv = gluv(p);
    vec3 sharp = textureLod(u_backdrop, uv, 0.0).rgb;
    if (radius <= 1.0) { return sharp; }
    float lod = clamp(log2(radius) - 1.0, 0.0, u_levels - 1.0);
    float l0 = floor(lod);
    vec3 blur = mix(bspline(uv, l0), bspline(uv, min(l0 + 1.0, u_levels - 1.0)), lod - l0);
    return mix(sharp, blur, smoothstep(1.0, 3.0, radius));
}
float glass_shadow(vec2 p, float d) {
    float blur = u_shadow_blur;
    float ds = sdf(p - u_shadow_off * u_p1.w);
    float s = 1.0 - smoothstep(-blur, blur * 1.6, ds);
    float contact = 1.0 - smoothstep(0.0, 10.0, d);
    return clamp((s * 0.7 + contact * 0.3) * u_shadow_str * u_p1.w, 0.0, 0.9);
}
vec3 floor_at(vec2 q, float radius) {
    vec3 c = ui_at(q, radius);
    float dq = sdf(q);
    float sh = glass_shadow(q, dq);
    float flu = fluence_at(q);
    float bevel = max(u_p0.y, 1.0);
    float t = (-dq - bevel * 0.45) / (bevel * 0.22);
    float ring = exp(-t * t) * (dq < 0.0 ? 1.0 : 0.0);
    vec3 light = vec3(flu) * 0.55 + vec3(0.01);
    return c * (1.0 - sh) + light * ring * u_caustic * u_p1.w;
}
struct Path {
    vec2 q;
    vec3 dir;
    float len;
    float t_out;
    bool is_floor;
};
Path trace_path(vec2 p, vec3 n, float zt, float ior) {
    Path o;
    vec3 v = vec3(0.0, 0.0, -1.0);
    vec3 r1 = refract(v, n, 1.0 / ior);
    float s = (zt - u_p0.z) / max(-r1.z, 1e-3);
    vec2 pb = p + r1.xy * s;
    vec3 up = vec3(0.0, 0.0, 1.0);
    float ci = -r1.z;
    vec3 r2 = refract(r1, up, ior);
    if (dot(r2, r2) > 0.0) {
        o.is_floor = true;
        o.q = pb + r2.xy * (u_p0.z / max(-r2.z, 0.05));
        o.len = s;
        o.t_out = 1.0 - fresnelf(ci, ior, 1.0);
        o.dir = vec3(0.0);
        return o;
    }
    vec3 r1b = reflect(r1, up);
    float t = (zt - u_p0.z) / max(r1b.z, 1e-3);
    for (int k = 0; k < 4; k++) {
        t = (heightf(pb + r1b.xy * t) - u_p0.z) / max(r1b.z, 1e-3);
    }
    vec2 pe = pb + r1b.xy * t;
    vec3 ne = normal_at(pe);
    vec3 r3 = refract(r1b, -ne, ior);
    o.is_floor = false;
    o.len = s + t;
    o.q = pe;
    if (dot(r3, r3) > 0.0) {
        o.dir = r3;
        o.t_out = 1.0 - fresnelf(dot(r1b, ne), ior, 1.0);
    } else {
        o.dir = reflect(r1b, ne);
        o.t_out = 0.25;
    }
    return o;
}
vec3 spectrum(int i) {
    if (i == 0) return vec3(0.20, 0.00, 0.62);
    if (i == 1) return vec3(0.12, 0.02, 1.00);
    if (i == 2) return vec3(0.00, 0.22, 0.86);
    if (i == 3) return vec3(0.00, 0.62, 0.30);
    if (i == 4) return vec3(0.18, 0.92, 0.00);
    if (i == 5) return vec3(0.70, 0.62, 0.00);
    if (i == 6) return vec3(1.00, 0.20, 0.00);
    return vec3(0.62, 0.00, 0.00);
}
float ggxf(float nh, float a) {
    float a2 = a * a;
    float d = nh * nh * (a2 - 1.0) + 1.0;
    return a2 / (PI * d * d);
}
vec4 shade(vec2 p, float spec_var, float fp) {
    float d = sdf(p);
    float cov = clamp(0.5 - d, 0.0, 1.0);
    if (cov <= 0.0) { return vec4(0.0); }
    float zt = height_d(p, d);
    vec3 n = normal_at(p);
    float ior = u_p1.x;
    float disp = u_p1.y;
    float frost = u_p1.z;
    vec3 trans = vec3(0.0);
    if (abs(disp) < 1e-5) {
        Path a = trace_path(p, n, zt, ior);
        vec3 c;
        if (a.is_floor) {
            c = floor_at(a.q, max(frost * (6.0 + a.len * 0.35), fp));
        } else {
            c = env_gl(normalize(a.dir));
        }
        trans = c * exp(-u_tint.rgb * a.len) * a.t_out;
    } else {
        float B = disp / (1.0 / (0.4 * 0.4) - 1.0 / (0.7 * 0.7));
        float A = ior - B / (0.55 * 0.55);
        float n_lo = A + B / (0.7 * 0.7);
        float n_hi = A + B / (0.4 * 0.4);
        Path a = trace_path(p, n, zt, n_lo);
        Path b = trace_path(p, n, zt, n_hi);
        vec3 wsum = vec3(0.0);
        for (int i = 0; i < 8; i++) {
            float k = float(i) / 7.0;
            vec3 w = spectrum(i);
            vec3 c;
            float len;
            float tout;
            if (a.is_floor && b.is_floor) {
                vec2 q = mix(b.q, a.q, k);
                len = mix(b.len, a.len, k);
                tout = mix(b.t_out, a.t_out, k);
                c = floor_at(q, max(frost * (6.0 + len * 0.35), fp));
            } else if (!a.is_floor && !b.is_floor) {
                vec3 dir = normalize(mix(b.dir, a.dir, k));
                len = mix(b.len, a.len, k);
                tout = mix(b.t_out, a.t_out, k);
                c = env_gl(dir);
            } else {
                Path pa = (k > 0.5) ? a : b;
                len = pa.len;
                tout = pa.t_out;
                if (pa.is_floor) {
                    c = floor_at(pa.q, max(frost * (6.0 + len * 0.35), fp));
                } else {
                    c = env_gl(pa.dir);
                }
            }
            vec3 beer = exp(-u_tint.rgb * len);
            trans += w * c * beer * tout;
            wsum += w;
        }
        trans = trans / wsum;
    }
    vec3 v_up = vec3(0.0, 0.0, 1.0);
    float F = fresnelf(n.z, 1.0, ior);
    vec3 rr = reflect(vec3(0.0, 0.0, -1.0), n);
    float reachr = min(zt * length(rr.xy) / max(-rr.z, 1e-3), zt * 4.0);
    vec3 below = ui_at(p + normalize(rr.xy + vec2(1e-5)) * reachr, 4.0 + reachr * 0.08);
    vec3 refl = mix(env_gl(rr), below, smoothstep(0.05, -0.15, rr.z));
    float flu = fluence_at(p);
    vec3 col = trans * (1.0 - F) + refl * F;
    col += vec3(flu) * frost * 0.10;
    vec3 P = vec3(p, zt);
    float rough = mix(0.035, 0.32, frost);
    vec3 spec = vec3(0.0);
    for (int i = 0; i < 64; i++) {
        if (i >= u_light_count) { break; }
        vec4 Lpos = u_light_pos[i];
        vec4 Lcol = u_light_color[i];
        vec3 D = Lpos.xyz - P;
        float dist = length(D);
        vec3 l = D / max(dist, 1e-3);
        float ndl = max(dot(n, l), 0.0);
        if (ndl <= 0.0) { continue; }
        vec3 h = normalize(l + v_up);
        float a0 = sqrt(rough * rough + spec_var);
        float al = clamp(a0 + Lpos.w / (2.0 * dist), 0.02, 1.0);
        float energy = (a0 * a0) / (al * al);
        float fh = fresnelf(max(dot(l, h), 0.0), 1.0, ior);
        float fall = 1.0 / (1.0 + dist * dist / (Lpos.w * Lpos.w + 1.0));
        spec += Lcol.rgb * ggxf(max(dot(n, h), 0.0), al) * energy * fh * ndl * fall;
    }
    col += spec;
    float bevel = max(u_p0.y, 1.0);
    float rim = pow(1.0 - clamp(-d / bevel, 0.0, 1.0), 2.0);
    col += vec3(flu) * rim * u_tint.w;
    return vec4(col, cov);
}
void main() {
    vec2 p = vec2(gl_FragCoord.x, u_frame.y - gl_FragCoord.y);
    vec3 base = texelFetch(u_backdrop, ivec2(p), 0).rgb;
    float reach = u_shadow_blur * 2.5 + length(u_shadow_off) + 12.0;
    vec3 col = base;
    float d = sdf(p);
    vec3 nv = vec3(0.0, 0.0, 1.0);
    vec2 q0 = p;
    if (u_p1.w > 0.0 && d < 8.0) {
        nv = normal_at(p);
        Path tr = trace_path(p, nv, heightf(p), u_p1.x);
        q0 = tr.is_floor ? tr.q : p + tr.dir.xy * 400.0;
    }
    vec3 dn = dFdx(nv);
    vec3 dm = dFdy(nv);
    float spec_var = min(2.0 * 0.25 * (dot(dn, dn) + dot(dm, dm)), 0.18);
    float fpx = max(length(dFdx(q0)), length(dFdy(q0)));
    float fp = clamp(fpx * 0.5 - 0.5, 0.0, 24.0);
    if (u_p1.w > 0.0 && d <= reach) {
        vec3 outside = col * (1.0 - glass_shadow(p, d));
        float bevel = max(u_p0.y, 1.0);
        if (d > 1.0) {
            col = outside;
        } else if (-d < bevel + 1.0) {
            vec2 offs[4] = vec2[](vec2(-0.125, -0.375), vec2(0.375, -0.125), vec2(0.125, 0.375), vec2(-0.375, 0.125));
            vec4 acc = vec4(0.0);
            for (int k = 0; k < 4; k++) {
                vec4 s = shade(p + offs[k], spec_var, fp);
                acc += vec4(s.rgb * s.a, s.a);
            }
            acc *= 0.25;
            col = outside * (1.0 - acc.a) + acc.rgb;
        } else {
            vec4 s = shade(p, spec_var, fp);
            col = mix(outside, s.rgb, s.a);
        }
    }
    frag_color = vec4(col, 1.0);
}
"#;

/// 13-tap Jimenez downsample for the frost pyramid (GLSL twin).
pub const PHYS_DOWN_FRAG_SRC: &str = r#"
#version 330 core
in vec2 v_uv;
out vec4 frag_color;
uniform sampler2D u_src;
uniform vec2 u_texel;
uniform float u_lod;
void main() {
    vec2 t = u_texel;
    vec3 a = textureLod(u_src, v_uv + t * vec2(-2.0, -2.0), u_lod).rgb;
    vec3 b = textureLod(u_src, v_uv + t * vec2(0.0, -2.0), u_lod).rgb;
    vec3 c = textureLod(u_src, v_uv + t * vec2(2.0, -2.0), u_lod).rgb;
    vec3 d = textureLod(u_src, v_uv + t * vec2(-2.0, 0.0), u_lod).rgb;
    vec3 e = textureLod(u_src, v_uv, u_lod).rgb;
    vec3 f = textureLod(u_src, v_uv + t * vec2(2.0, 0.0), u_lod).rgb;
    vec3 g = textureLod(u_src, v_uv + t * vec2(-2.0, 2.0), u_lod).rgb;
    vec3 h = textureLod(u_src, v_uv + t * vec2(0.0, 2.0), u_lod).rgb;
    vec3 i = textureLod(u_src, v_uv + t * vec2(2.0, 2.0), u_lod).rgb;
    vec3 j = textureLod(u_src, v_uv + t * vec2(-1.0, -1.0), u_lod).rgb;
    vec3 k = textureLod(u_src, v_uv + t * vec2(1.0, -1.0), u_lod).rgb;
    vec3 l = textureLod(u_src, v_uv + t * vec2(-1.0, 1.0), u_lod).rgb;
    vec3 m = textureLod(u_src, v_uv + t * vec2(1.0, 1.0), u_lod).rgb;
    vec3 o = e * 0.125 + (a + c + g + i) * 0.03125 + (b + d + f + h) * 0.0625 + (j + k + l + m) * 0.125;
    frag_color = vec4(o, 1.0);
}
"#;

#[cfg(test)]
mod transform_tests {
    use super::*;

    /// D5: the matrix helper rotates quad corners (90 deg maps +x to +y).
    #[test]
    fn transform_point_rotates_90_degrees() {
        let m = [
            0.0, 1.0, 0.0, 0.0, -1.0, 0.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0,
        ];
        let (x, y) = transform_point(&m, 10.0, 0.0);
        assert!((x - 0.0).abs() < 1e-5 && (y - 10.0).abs() < 1e-5);
        let (x, y) = transform_point(&m, 0.0, 10.0);
        assert!((x + 10.0).abs() < 1e-5 && (y - 0.0).abs() < 1e-5);
    }
}
