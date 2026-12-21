fn hash2(p: vec2<i32>, seed: u32, ch: u32) -> f32 {
    var h = seed ^ (ch * 0x9E3779B9u);
    h ^= u32(p.x) * 0x85EBCA6Bu;
    h ^= u32(p.y) * 0xC2B2AE35u;
    h ^= h >> 13u;
    h *= 0x27D4EB2Fu;
    h ^= h >> 15u;
    return f32(h) / 4294967296.0;
}
