//! Fuzz target: `bitras_core::svg::SvgDocument::parse` (covers G6
//! "path_data": every geometry source -- rect/circle/ellipse/line attrs,
//! viewBox, lengths, colors -- flows through this parser as shape data; there
//! is no separate `<path d>` parser).
//!
//! Invariant: arbitrary text (lossy UTF-8, length-capped by MAX_SVG_BYTES
//! inside the parser) must never panic. SvgElement nesting depth and element
//! count are already bounded inside `parse_elements`.
#![no_main]

use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    if data.len() > 256 * 1024 {
        return; // SvgDocument::parse enforces MAX_SVG_BYTES itself; skip oversized buf
    }
    let text = String::from_utf8_lossy(data);
    let _ = bitras_core::svg::SvgDocument::parse(&text);
});