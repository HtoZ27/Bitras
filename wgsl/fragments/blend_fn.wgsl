fn blend_fn(mode: u32, cb: vec3<f32>, cs: vec3<f32>) -> vec3<f32> {
    switch (mode) {
        case 0u: { return cb * cs; }
        case 1u: { return cb + cs - cb * cs; }
        case 2u: {
            let hi = vec3(1.0) - 2.0 * (vec3(1.0) - cb) * (vec3(1.0) - cs);
            let lo = 2.0 * cb * cs;
            return select(hi, lo, cb < vec3(0.5));
        }
        case 3u: { return min(cb, cs); }
        case 4u: { return max(cb, cs); }
        case 5u: {
            var r = vec3(1.0);
            let dodged = cb / max(vec3(1.0) - cs, vec3(1e-5));
            r = select(dodged, r, cs >= vec3(1.0));
            return r;
        }
        case 6u: {
            var r2 = vec3(0.0);
            let burned = vec3(1.0) - (vec3(1.0) - cb) / max(cs, vec3(1e-5));
            r2 = select(max(burned, vec3(0.0)), r2, cs <= vec3(0.0));
            return r2;
        }
        case 7u: {
            let hi = vec3(1.0) - 2.0 * (vec3(1.0) - cb) * (vec3(1.0) - cs);
            let lo = 2.0 * cb * cs;
            return select(hi, lo, cs < vec3(0.5));
        }
        case 8u: {
            var d = vec3(soft_light_d(cb.r), soft_light_d(cb.g), soft_light_d(cb.b));
            let lo = ((1.0 - 2.0 * cs) * cb * cb + 2.0 * cs * cb);
            return select(d, lo, cs <= vec3(0.5));
        }
        case 9u: { return abs(cb - cs); }
        case 10u: { return cb + cs - 2.0 * cb * cs; }
        case 11u: { return set_lum(set_sat(cs, sat(cb)), lum(cb)); }
        case 12u: { return set_lum(set_sat(cb, sat(cs)), lum(cb)); }
        case 13u: { return set_lum(cs, lum(cb)); }
        case 14u: { return set_lum(cb, lum(cs)); }
        default: { return cs; }
    }
}
