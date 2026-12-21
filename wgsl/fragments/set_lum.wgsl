fn set_lum(c0: vec3<f32>, l: f32) -> vec3<f32> {
    return clip_color(c0 + (l - lum(c0)));
}
