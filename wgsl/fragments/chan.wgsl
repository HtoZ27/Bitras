fn chan(c: vec4<f32>, i: u32) -> f32 {
    if (i == 0u) {
        return c.r;
    } else if (i == 1u) {
        return c.g;
    } else if (i == 2u) {
        return c.b;
    }
    return c.a;
}
