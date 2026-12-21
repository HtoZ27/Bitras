// SPDX-License-Identifier: Apache-2.0 OR MIT
//
// Copyright (c) 2026 bitras contributors
//
// Original bitras workspace code; mirrors the project's own
// `backends/software/examples/ram_baseline.rs` geometry. No third-party
// library source is copied here.

//! Shared OSK-like keyboard geometry and label set used by both engines.
//!
//! Mirrors `backends/software/examples/ram_baseline.rs::keyboard_scene`
//! (same 14-col grid, 58x52 keys with 6px corner radius, 5px gap, 8px offset)
//! so the bitras number here is directly comparable to the existing baselines.
//! The `geom` scene is rect+border only and is the parity baseline between
//! bitras and vello_cpu; the `full` scene adds Arabic/Latin labels. Since
//! F-099 both engines run both scenes (`vello-full` shapes the labels once
//! with cosmic-text, then rasterizes glyph outlines per frame).

pub const COLS: usize = 14;
pub const KW: f32 = 58.0;
pub const KH: f32 = 52.0;
pub const GAP: f32 = 5.0;
pub const X0: f32 = 8.0;
pub const Y0: f32 = 8.0;
pub const RADIUS: f32 = 6.0;

/// Key-cap interior fill (0.16, 0.17, 0.20).
pub const FILL: (u8, u8, u8, u8) = (41, 43, 51, 255);
/// 1px border color (0.10, 0.10, 0.12).
pub const BORDER: (u8, u8, u8, u8) = (26, 26, 31, 255);

/// Label set copied verbatim from `ram_baseline.rs::LABELS` (56 over 4 rows).
pub const LABELS: &[&str] = &[
    "ض", "ص", "ث", "ق", "ف", "غ", "ع", "ه", "خ", "ح", "ج", "د", "ش", "س",
    "ي", "ب", "ل", "ا", "ت", "ن", "م", "ك", "ط", "ئ", "ء", "ؤ", "ر", "ى",
    "ة", "و", "ز", "ظ", "ذ", "1", "2", "3", "4", "5", "6", "7", "8", "9",
    "0", "Q", "W", "E", "R", "T", "مسافة", "حذف", "إدخال", "شفت", "عربي", "ABC", "123",
];

/// One key cap: position/size and corner radius.
#[derive(Clone, Copy, Debug)]
pub struct KeyGeom {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
    pub radius: f32,
}

/// Generate one KeyGeom per label, laid out in the same grid as ram_baseline.
pub fn keys() -> Vec<KeyGeom> {
    LABELS
        .iter()
        .enumerate()
        .map(|(i, _)| {
            let r = i / COLS;
            let c = i % COLS;
            KeyGeom {
                x: X0 + c as f32 * (KW + GAP),
                y: Y0 + r as f32 * (KH + GAP),
                w: KW,
                h: KH,
                radius: RADIUS,
            }
        })
        .collect()
}

pub const WARMUP: usize = 20;
pub const MEASURED: usize = 100;
