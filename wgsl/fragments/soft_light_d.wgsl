fn soft_light_d(cb: f32) -> f32 {
    if (cb <= 0.25) {
        return ((16.0 * cb - 12.0) * cb + 4.0) * cb;
    }
    return sqrt(cb);
}
