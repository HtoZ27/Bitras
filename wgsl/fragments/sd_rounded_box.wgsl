fn sd_rounded_box(p: vec2<f32>, b: vec2<f32>, r: vec4<f32>) -> f32 {
    // Per-corner select in [TL,TR,BR,BL] order (cosmic-comp PR#2819).
    // p is rect-centered, y-down: +x = right half, +y = bottom half.
    let rt = select(r.x, r.y, p.x >= 0.0);
    let rb = select(r.w, r.z, p.x >= 0.0);
    let rr = select(rt, rb, p.y >= 0.0);
    let q = abs(p) - b + rr;
    return length(max(q, vec2(0.0))) + min(max(q.x, q.y), 0.0) - rr;
}
