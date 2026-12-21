# Bitras documentation map

This file is the single entry point for documentation and the single place
that says which source is authoritative for status. If a document disagrees
with the sources below, the sources win.

## Authoritative status sources

| Question | Authoritative source |
|---|---|
| What changed in the latest commits? | `git log` |
| What changed in a release? | [`CHANGELOG.md`](../CHANGELOG.md) |
| Which public API changes landed? | [`API_CHANGES.md`](../API_CHANGES.md) |
| Which defects were fixed, and when? | [`FIX_LOG.md`](../FIX_LOG.md) (index) and [`docs/fix-log/`](fix-log/) (archives) |
| Architectural decisions | `NOTES.md` and the archived plans under `docs/plans/` |
| Performance measurements | [`docs/perf-2026-12-16.md`](perf-2026-12-16.md), [`docs/perf-vs-vello.md`](perf-vs-vello.md), [`docs/perf-sw-vs-gl.md`](perf-sw-vs-gl.md) |
| A2 visual-validation state | [`docs/A2-status.md`](A2-status.md) |

`docs/project_status.md` is a **historical snapshot** kept for narrative
context; it is not updated per commit. Plan files under `docs/plans/` are
**archived plans** whose completion state is recorded in their header and in
the fix log.

## Active guides

| Document | Topic |
|---|---|
| [`docs/cosmic-text-unification.md`](cosmic-text-unification.md) | Consumer setup: iced git pin + local cosmic-text patch |
| [`docs/iced-0.15-guide.md`](iced-0.15-guide.md) | iced 0.15 renderer install/migration guide |
| [`docs/lottie-guide.md`](lottie-guide.md) | Lottie subset compiler support and diagnostics |
| [`docs/native-window-policy.md`](native-window-policy.md) | X11/EWMH window policy |
| [`docs/perf-sw-vs-gl.md`](perf-sw-vs-gl.md) | Hardware GL Phase 0 gate: thresholds, artifacts, GT 1030 runner |
| [`docs/RAM-budgets.md`](RAM-budgets.md) | Memory/cache budgets |
| [`docs/assets/README.md`](assets/README.md) | Project artwork and example-render provenance |
| [`docs/ci-toolchain-policy.md`](ci-toolchain-policy.md) | Pinned CI Rust/Clippy toolchain (1.99.1) and upgrade procedure |
| [`docs/deferred-issues.md`](deferred-issues.md) | Deferred follow-up issues from the 2026-12-21 CI/goal-fix review |
| [`docs/panic-triage.md`](panic-triage.md) | Production unwrap/expect triage and frozen budget |
| [`third_party/cosmic-text/VENDOR.md`](../third_party/cosmic-text/VENDOR.md) | Vendored cosmic-text provenance and integrity manifest |

## Historical snapshots and reviews

| Document | Status |
|---|---|
| [`docs/project_status.md`](project_status.md) | Snapshot (last substantive update 2026-12-16) |
| [`docs/iced-0.14-guide-ar.md`](iced-0.14-guide-ar.md) | Historical iced 0.14 guide |
| [`docs/plans/2026-11-18-perf-plan.md`](plans/2026-11-18-perf-plan.md) | Archived plan; status in header and [`docs/perf-2026-11-18.md`](perf-2026-11-18.md) |
| [`docs/perf-2026-11-18.md`](perf-2026-11-18.md) | Historical performance report |
| [`docs/plan-completion-review-2026-12-12.md`](plan-completion-review-2026-12-12.md) | Historical audit |
| [`docs/multithreading-repair-plan.md`](multithreading-repair-plan.md) | Historical repair plan |
| [`docs/a2-host-evidence-2026-09-10.md`](a2-host-evidence-2026-09-10.md) | Historical A2 evidence |
| [`docs/F4-thread-safety.md`](F4-thread-safety.md), [`docs/F7-hidden-image-cycle.md`](F7-hidden-image-cycle.md) | Historical review notes |

## CI gates (`.github/workflows/ci.yml`)

- **Blocking:** `hygiene`, `audit`, `deny`, `check`, `test`, `animation`,
  `backend-matrix`, `feature-gate`, `gpu-backends`, `perf-gpu`, `msrv`,
  `msrv-base`, `iced-example`, `package`, `pixel-gate`, `a2-advisory`,
  `perf-gate`. `perf-gpu` runs the sw-vs-gl gate on the self-hosted GT 1030
  runner (`self-hosted, gpu, gt-1030`) and uploads JSON/log artifacts;
  llvmpipe `gpu-backends` stays health/parity only. `a2-advisory` became
  blocking after embedding its fonts and regenerating host-independent
  references (see [`docs/A2-status.md`](A2-status.md)); it uploads diffs.
- **Advisory (non-blocking):** none; the former `a2-advisory` exception was
  removed.
- **Not in CI yet:** test-coverage collection (`cargo-llvm-cov`) is
  optional/local until the A2 and parity baselines settle.

## Fix log format

`FIX_LOG.md` is a compact index: every `F-###` entry links to the monthly
archive in `docs/fix-log/` that contains its full text. New entries go into
the archive for the current month, and the index is regenerated/checked with:

```sh
python3 scripts/check-fix-log.py          # check index/archive agreement
python3 scripts/check-fix-log.py --fix    # regenerate the index + archives
```
