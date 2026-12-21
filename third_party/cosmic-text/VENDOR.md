# Vendored cosmic-text (F-121, #8)

Source: hecrj/cosmic-text @ rev `6adc236` (version `0.19.0` line).
This is the cosmic-text revision pinned by iced `0.15.0-dev`
(`iced-rs/iced` git), so the renderer and `bitras-fonts` shape through a
single cosmic-text build. Replaces the previous pop-os `d55af3e` base
(iced 0.14 era); that base lacks the `SpanPadding` / `Attrs::padding` /
`LayoutLine::line_height` / ascender-descender APIs iced 0.15 requires.

Vendored because upstream exposes no public variation-axis setter
(pop-os/cosmic-text#406 still open; internal matched-weight handling
exists in `src/swash.rs`).

## Vendored subset

Only `Cargo.toml` and `src/` are taken from upstream. Upstream's
`examples/*` workspace members, `[[bench]]` targets, and dev-only
dependencies are intentionally absent: the fork is consumed as a
path-patched dependency of the Bitras workspace, and a `[workspace]`
table with example globs breaks `cargo fmt --all`.

## Local patch: variation-axis settings

Rebased onto `6adc236`; the patch is 17 hunks across 5 files:

- `src/attrs.rs`: `VariationSetting` (tag + f32 value bits) and
  `MAX_VARIATIONS = 8`; `Attrs.variations` / `AttrsOwned.variations`
  fields + `Attrs::variations()` builder.
- `src/shape.rs`: `ShapeGlyph.variations` copied from span attrs at
  both shaping sites; copied into `LayoutGlyph` in `layout()`.
- `src/layout.rs`: `LayoutGlyph.variations`; `physical()` copies it
  into the `CacheKey`.
- `src/glyph_cache.rs`: `CacheKey.variations` field (part of cache
  identity; `CacheKey::new` defaults it empty).
- `src/swash.rs`: both scaler sites apply user settings via
  `normalized_coords` (user tags win per-axis; matched `wght` only
  when unset).

Scope limit: variations affect rasterization (outlines) only.
Shaping advances stay at the default instance, so advance widths
can differ slightly from the drawn glyphs on axes that change
metrics (documented in Bitras FIX_LOG F-121).

## Integrity manifest

`VENDOR.sha256` lists the SHA-256 of every vendored file (`Cargo.toml`
and `src/**`). CI runs `scripts/check-vendor.sh`, which verifies both
the hashes and the exact file set (no unlisted files). After an
intentional patch update, refresh the manifest:

```sh
cd third_party/cosmic-text
find Cargo.toml src -type f -print | LC_ALL=C sort | xargs sha256sum > VENDOR.sha256
```

The manifest proves the checked-in tree matches the reviewed vendoring;
it does not fetch upstream, so the 17-hunk delta against `6adc236` is
still reviewed from this document and the diff.
