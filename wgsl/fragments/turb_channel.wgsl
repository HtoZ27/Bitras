fn turb_channel(px: vec2<f32>, ch: u32) -> f32 {
    let seed = bitcast<u32>(pc.conv.z);
    let octaves = u32(pc.conv.w + 0.5);
    var fractal = 0.0;
    var ridged = 0.0;
    var norm = 0.0;
    var amp = 0.5;
    var fp = px * pc.conv.xy;
    for (var oct = 0u; oct < octaves; oct++) {
        let n = vnoise(fp, seed + oct * 101u, ch);
        fractal += amp * n;
        ridged += amp * abs(2.0 * n - 1.0);
        norm += amp;
        fp *= 2.0;
        amp *= 0.5;
    }
    if (norm <= 0.0) {
        return 0.0;
    }
    if (pc.conv2.x > 0.5) {
        return fractal / norm;
    }
    return ridged / norm;
}
