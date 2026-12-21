# Bitras -- agent guide

Bitras is a Rust 2D rendering engine: a scene/command core (`core`,
`types`), a deterministic animation IR (`animation`), font/text crates,
five raster/GPU backends (`backends/software` tiny-skia, `opengl`,
`vulkan`, `webgpu`, `vello-cpu`), and integrations (`integration/iced`,
`animation-bitras`, `integration/lottie-bitras`, `layer-shell`, `tray`).
Evaluate behavior from **source and tests**, not from historical docs.

## Branch and commits

- Target branch: `main`. Each release is a single squashed commit.
- Conventional commit messages, e.g.
  `fix(gradients): align radial two-point conical with tiny-skia/peniko`.
- Commit only when asked; after committing, `git status --porcelain` is empty.
- Do not push unless asked.

## Style contract

1. Output code only: no introductory remarks, explanations, or closing summaries.
2. No comments that restate the code. Comment only non-obvious edge cases or
   complex invariants.
3. Direct, concise logic. No single-use wrappers, pass-through helpers, or
   redundant abstractions.
4. Error handling only for external I/O, GPU/driver calls, and untrusted input.
5. Idiomatic `snake_case` names; avoid verbose descriptive identifiers.
6. ASCII in comments and docs; `cargo fmt` formatting; no trailing whitespace.

## Build & test

```bash
cargo fmt --all -- --check
cargo test -p bitras-core --lib
cargo test -p bitras-animation --lib
cargo test -p bitras-software --lib
cargo test -p bitras-opengl --lib          # GPU; skips when no context
cargo test -p bitras-vulkan --lib
cargo test -p bitras-webgpu --lib
bash scripts/ci-feature-gate.sh
git diff --check
```

Aliases (`.cargo/config.toml`): `cargo test-core`, `cargo test-anim`,
`cargo test-sw`, `cargo test-gpu`, `cargo check-gpu`, `cargo gate`.

## Rules that protect parity

- Gradients: `core::gradient::radial_t` mirrors tiny-skia 0.12
  two-point-conical classification/stages; the mesh path and the OpenGL
  shader must stay consistent with it. Masked geometry is transparent,
  never clamped to a stop.
- Stop interpolation is premultiplied (F-059) with explicit
  `InterpSpace`; Decal is transparent outside `[0, 1]` on both sides.
- Feature flags are a contract: consumers declare
  `default-features = false` and forward features explicitly; the
  no-default-features builds must compile (see the gate script).
- Animated backgrounds (`core/src/background.rs`) are independent
  surfaces; their phases are `f64` with finite guards.
