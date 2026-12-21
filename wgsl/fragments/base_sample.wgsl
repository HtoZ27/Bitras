fn base_sample(uv: vec2<f32>) -> vec4<f32> {
    var acc = textureSample(u_src, u_smp, uv);
    if (pc.filter_kind == 1u || pc.filter_kind == 5u || pc.filter_kind == 9u) {
        let rx = i32(pc.radius.x + 0.5);
        let ry = i32(pc.radius.y + 0.5);
        for (var dy = -ry; dy <= ry; dy++) {
            for (var dx = -rx; dx <= rx; dx++) {
                let c = textureSample(u_src, u_smp, uv + vec2<f32>(f32(dx), f32(dy)) * pc.texel);
                acc = min(acc, c);
            }
        }
    } else if (pc.filter_kind == 2u || pc.filter_kind == 6u || pc.filter_kind == 10u) {
        let rx = i32(pc.radius.x + 0.5);
        let ry = i32(pc.radius.y + 0.5);
        for (var dy = -ry; dy <= ry; dy++) {
            for (var dx = -rx; dx <= rx; dx++) {
                let c = textureSample(u_src, u_smp, uv + vec2<f32>(f32(dx), f32(dy)) * pc.texel);
                acc = max(acc, c);
            }
        }
    }
    return acc;
}
