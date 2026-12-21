fn set_sat_component(v: f32, mx: f32, mn: f32, mid: f32, s: f32) -> f32 {
    if (v == mx) { return s; }
    if (v == mn) { return 0.0; }
    return ((mid - mn) * s) / (mx - mn);
}
