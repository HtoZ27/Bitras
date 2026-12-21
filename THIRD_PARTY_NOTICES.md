# Third-Party Notices

License compliance record for third-party code used by bitras outside
the normal Cargo dependency graph (the shared benchmark harness in
`tools/bench-compare`). The harness is an isolated crate that calls the
following libraries through their public APIs only; no library source is
vendored or copied for the harness. Vendored source copies under
`third_party/` are recorded separately below.

| Package | Version | Where | License | Copyright |
|---------|---------|-------|---------|-----------|
| vello\_cpu | 0.4.0 | `tools/bench-compare` (dev-only) | Apache-2.0 OR MIT | The vello contributors |
| kurbo | (vello-reexported) | re-exported by vello\_cpu (dev-only) | Apache-2.0 OR MIT | The kurbo contributors |

`vello_cpu` and `kurbo` are used strictly as external crates (see
`tools/bench-compare/Cargo.toml`); the nearest full license texts ship inside
their own packages.

Production renderer code in `backends/` shares no source with vello -- the
analytic rasterizer is original workspace code.

## Vendored crates: `iced_graphics` and `iced_tiny_skia` (historical, removed)

The 0.14-era vendoring of `iced_graphics` / `iced_tiny_skia` / `cryoglyph`
(`third_party/iced_graphics`, `third_party/iced_tiny_skia`,
`third_party/cryoglyph`) was removed when the workspace adopted iced 0.15-dev
(`iced` from git, pinned rev, see `integration/iced/Cargo.toml`): iced 0.15
no longer depends on those crates, and cosmic-text unification is handled by
patching the hecrj cosmic-text git source to `third_party/cosmic-text`. The
iced 0.14 copies are preserved in git history. The vendored
`third_party/cosmic-text` fork is a modification of the upstream MIT/Apache-2.0
cosmic-text project; its notices ship inside the vendored crate itself.

## Blur algorithm attribution

The glass backdrop blur (`core/src/blur.rs`, consumed by the software,
OpenGL, WebGPU and Vulkan backends) implements the **Kawase dual-filter
blur** algorithm design, an established GPU composition technique (Dawn /
Tilt Brush / many real-time UI stacks). The schedule encoded here (first
pass offset `radius x 0.25`, later offsets `0.5 + pass x 0.75`, maximum
six passes) follows the reference configuration found in the open-source
`iced_wgpu` blur proposal (MIT-licensed iced ecosystem code). No library
source is copied; the tap weights, pass schedule and shader structure are
re-implemented from the documented algorithm.

## Embedded example fonts

`examples/widget-glass/fonts/` ships two unmodified font faces for the
deterministic A2 visual-validation example: `DejaVuSans.ttf` (Bitstream
Vera / DejaVu license, see `LICENSE-DejaVu.txt`) and
`NotoNaskhArabic-Regular.ttf` (SIL Open Font License 1.1, see
`LICENSE-Noto.txt`). They are compiled into `widget-glass` with
`include_bytes!` so reference/candidate text rendering does not depend on
the host font stack. Provenance and hashes are in
`examples/widget-glass/fonts/README.md`.

## Regenerating this list

The `tools/bench-compare` crate resolves exactly these third-party packages:

```
cargo install cargo-license
cd tools/bench-compare && cargo license
```

Running the above must keep this table complete and accurate. The vendored
`third_party/cosmic-text` fork is not covered by that command; keep its
`VENDOR.md` up to date whenever it is rebased onto a newer upstream rev.