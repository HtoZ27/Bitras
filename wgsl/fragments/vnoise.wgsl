fn vnoise(p: vec2<f32>, seed: u32, ch: u32) -> f32 {
    let ip = vec2<i32>(floor(p));
    let fp = p - vec2<f32>(ip);
    let u = fp * fp * (3.0 - 2.0 * fp);
    let a = hash2(ip, seed, ch);
    let b = hash2(ip + vec2<i32>(1, 0), seed, ch);
    let c = hash2(ip + vec2<i32>(0, 1), seed, ch);
    let d = hash2(ip + vec2<i32>(1, 1), seed, ch);
    return mix(mix(a, b, u.x), mix(c, d, u.x), u.y);
}
