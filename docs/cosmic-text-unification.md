# Unifying cosmic-text on the iced 0.15 line

## Status

`bitras-iced` now targets iced `0.15.0-dev` from git. iced 0.15 itself
depends on `hecrj/cosmic-text` (git rev `6adc236`, version `0.19.0`).
The workspace patches that git source to the local fork at
`third_party/cosmic-text`, so the whole process uses one cosmic-text
build and one `FontSystem` (owned by `bitras-fonts`).

Distribution is internal-only (B-008): the workspace is consumed as a
path/vendor checkout with this patch. All workspace crates except
`bitras-tray` are `publish = false`; only the patch-free, dependency-free
`bitras-tray` is packageable on demand. Nothing is published to
crates.io at this stage.

The previous iced 0.14 unification (vendoring `iced_graphics`,
`iced_tiny_skia`, and `cryoglyph` to force them onto cosmic-text 0.19)
is obsolete. Those directories and their workspace excludes were removed
with the 0.15 migration (this document and git history are the record of that
path).

## Why the base moved from pop-os `d55af3e` to hecrj `6adc236`

The old variations patch was based on the pop-os 0.19.0 line. iced 0.15
calls cosmic-text APIs that line does not have:

- `SpanPadding` and `Attrs::padding`
- `LayoutLine::line_height`
- ascender/descender accessors used by text layout

Rebasing the patch onto the hecrj revision keeps the variation-axis
feature and satisfies iced 0.15 without a second compatibility layer.
The dependency versions also move with it: fontdb `0.24`,
harfrust `0.12`, skrifa `0.44`, read-fonts `0.41` (see
`fonts/Cargo.toml`).

## How the patch is wired

Root `Cargo.toml`:

```toml
[patch."https://github.com/hecrj/cosmic-text.git"]
cosmic-text = { path = "third_party/cosmic-text" }
```

`integration/iced/Cargo.toml` pins iced to the git revision; iced's own
dependency on the hecrj cosmic-text URL is replaced by the path patch.
No `[patch.crates-io]` entries for iced subcrates are needed anymore.

## Local patch content

The variation-axis feature touches 5 files (`attrs`, `shape`, `layout`,
`glyph_cache`, `swash`); see `third_party/cosmic-text/VENDOR.md` for the
full list and the rasterization-only scope limit.

## Verification

- `cargo check --workspace --all-targets`
- `cargo clippy --workspace --all-targets -- -D warnings`
- `cargo test --workspace --no-fail-fast`
- `cargo test -p bitras-iced --lib`
- iced feature matrix from CI (vulkan-only, svg feature set, opengl)

## Maintenance

When the iced git pin advances:

1. Update the rev in `integration/iced/Cargo.toml`.
2. Check the cosmic-text revision iced pins.
3. If it changed, re-vendor `Cargo.toml` + `src/` and re-apply the
   variations patch; keep `VENDOR.md` in sync.
4. Re-run the verification list above.
