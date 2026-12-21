# CI Rust and Clippy toolchain policy

## Decision

The blocking `check` job is pinned to **Rust 1.99.1** with the `clippy` and
`rustfmt` components instead of tracking `dtolnay/rust-toolchain@stable`.
The release/visual-reference jobs `pixel-gate`, `a2-advisory` and `perf-gate`
use the same pin so reference captures and release builds do not drift with a
rolling compiler release.

The MSRV jobs keep their explicit pins: 1.93 for the iced workspace and 1.90
for the dependency-light base subset. Test-only jobs (`test`, `animation`,
`backend-matrix`, `feature-gate`, `gpu-backends`, ...) stay on the runner's
default toolchain because they do not enforce `-D warnings`; a compiler
regression there still fails loudly and is handled separately.

## Why pin `check`

Rust/Clippy 1.100 turned existing, intentional code patterns into new default
warnings (`needless_range_loop`, `needless_bool`). Because `check` runs
`cargo clippy --workspace --all-targets -- -D warnings`, a rolling `@stable`
update could break the branch without any repository change, even though the
same tree passed locally on 1.99.1. Pinning makes the lint contract explicit
and lets upgrades be reviewed like any other dependency change.

## Upgrade procedure

1. Install the candidate toolchain locally:

   ```sh
   rustup toolchain install <version> --component clippy,rustfmt
   ```

2. Run the full check matrix with that toolchain:

   ```sh
   cargo +<version> fmt --all -- --check
   cargo +<version> clippy --workspace --all-targets -- -D warnings
   cargo +<version> check --workspace --all-targets
   cargo +<version> test --workspace --no-fail-fast
   ```

   `cargo clippy --workspace --all-targets -- -D warnings` is the required
   workspace-wide lint command; fix every diagnostic in the tree. Do not
   silence a new lint by dropping `-D warnings` or excluding targets. If a
   lint needs a local `#[allow(...)]`, add a short reason and record it in
   the fix log.

3. Update the `dtolnay/rust-toolchain@<version>` pins in
   `.github/workflows/ci.yml` (including the `components` input on `check`)
   and record the previous/new version, lint changes and evidence in the fix
   log. Commit the pin bump with the fixes that make the job green; a failed
   `check` job is not a reason to widen the pin back to `stable`.

4. If a visual-reference job is repinned, regenerate and verify the committed
   references (`bash scripts/a2/reference.sh`, `bash scripts/a2/full.sh`) if
   any byte changes, then update `docs/A2-status.md` hashes.

5. Run the local hygiene gate before committing:

   ```sh
   bash scripts/ci-hygiene.sh
   python3 scripts/check-fix-log.py
   git diff --check
   ```

## Review schedule

- Review the pin **quarterly** (January, April, July, October) and update to a
  newer stable release using the procedure above when the workspace is
  otherwise quiet.
- Also review **within 7 days** of a Rust release that is needed for a
  security fix or a dependency MSRV bump (`audit`/`deny` and MSRV jobs already
  gate those independently).
- Record the review result and any skipped release in the fix log or the
  current status notes; an unrecorded pin is treated as stale.

## Current pin

| Job | Toolchain | Components | Enforced command |
|---|---|---|---|
| `check` | 1.99.1 | clippy, rustfmt | `cargo fmt --all -- --check`; `cargo clippy --workspace --all-targets -- -D warnings`; `cargo check --workspace` |
| `pixel-gate` | 1.99.1 | default | `bash scripts/ci-pixel-gate.sh` |
| `a2-advisory` | 1.99.1 | default | `bash scripts/a2/full.sh` |
| `perf-gate` | 1.99.1 | default | `bash scripts/ci-perf-gate.sh` |
| `msrv` | 1.93 | default | `cargo check --workspace` |
| `msrv-base` | 1.90 | default | base subset `cargo check` |

Last verified: 2026-12-21 with Rust/Clippy 1.99.1 on `cargo clippy
--workspace --all-targets -- -D warnings` locally on the final tree and in
the pinned workflow configuration.
