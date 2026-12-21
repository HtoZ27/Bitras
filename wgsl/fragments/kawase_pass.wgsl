fn kawase_pass(@location(0) uv: vec2<f32>) -> @location(0) vec4<f32> {
    let o = u_params.texel * u_params.offset;
    var c: vec4<f32> = textureSample(u_src, u_src_sampler, uv) * 0.25;
    c += textureSample(u_src, u_src_sampler, uv + vec2( o.x,  o.y)) * 0.125;
    c += textureSample(u_src, u_src_sampler, uv + vec2(-o.x,  o.y)) * 0.125;
    c += textureSample(u_src, u_src_sampler, uv + vec2( o.x, -o.y)) * 0.125;
    c += textureSample(u_src, u_src_sampler, uv + vec2(-o.x, -o.y)) * 0.125;
    c += textureSample(u_src, u_src_sampler, uv + vec2( o.x,  0.0)) * 0.0625;
    c += textureSample(u_src, u_src_sampler, uv + vec2(-o.x,  0.0)) * 0.0625;
    c += textureSample(u_src, u_src_sampler, uv + vec2( 0.0,  o.y)) * 0.0625;
    c += textureSample(u_src, u_src_sampler, uv + vec2( 0.0, -o.y)) * 0.0625;
    return c;
}
