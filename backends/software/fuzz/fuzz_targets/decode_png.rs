//! Fuzz target: `bitras_software::decode_png`.
//!
//! Invariant (G6): arbitrary bytes must never panic and -- if accepted -- must
//! decode to dimensions within [`bitras_software::MAX_IMAGE_PIXELS`] and
//! a RGBA buffer of exactly `w*h*4`. OOM/decompression bombs are already gated
//! inside `decode_png` (`MAX_PNG_BYTES` + `MAX_IMAGE_PIXELS`); this target
//! asserts that the contract holds and that the two caps agree.
#![no_main]

use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    if let Some((w, h, px)) = bitras_software::decode_png(data) {
        let wa = w as u64;
        let ha = h as u64;
        assert!(
            wa.saturating_mul(ha) <= bitras_software::MAX_IMAGE_PIXELS,
            "decode_png returned dimensions exceeding MAX_IMAGE_PIXELS ({MAX_IMAGE_PIXELS})",
            MAX_IMAGE_PIXELS = bitras_software::MAX_IMAGE_PIXELS
        );
        assert_eq!(
            px.len(),
            (wa * ha * 4) as usize,
            "decoded RGBA length must equal w*h*4"
        );
    }
});