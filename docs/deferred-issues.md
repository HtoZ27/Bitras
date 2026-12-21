# Deferred follow-up issues

Items recorded during the 2026-12-21 review of the CI and goal fixes
(F-309..F-313). None blocks the current release; handle them in later
work.

| ID | Area | Current state | Follow-up |
|---|---|---|---|
| DEF-01 | A2 gate strictness | `scripts/a2/full.sh` counts `compare-png` exit 1 (`REVIEW`, 0.1%-1.0% pixel difference) as `PASS`, and a missing reference increments `SKIP` and exits 0 (`PARTIAL`). The committed references currently compare `PERFECT` (`PASS: 3`, `FAIL: 0`, `SKIP: 0`). | Make `SKIP` and `REVIEW` fail with a non-zero exit when exact-reference gating is required, then add script regression coverage. |
| DEF-02 | Hardware GL gate | `perf-gpu` only runs on a self-hosted runner with labels `self-hosted, gpu, gt-1030`; registration is external to the repository, so the job stays queued until that runner is online. On the GT 1030 the Phase 0 gate returns `FAIL` by policy (OpenGL slower than software: last local report `sw_avg_us=447`, `gl_avg_us=2443`), so the job is expected red until GL performance or the threshold policy changes. JSON/log artifacts upload with `if: always()`. | Register/provision the runner; track GL optimization or revisit the thresholds in `docs/perf-sw-vs-gl.md`. |
| DEF-03 | Local/CI parity (G-006) | The local development stack is not yet unified with CI (Ubuntu 26.04, Mesa 26.2.4, Xvfb). Pinned lint toolchain 1.99.1 and MSRV jobs reduce drift, but runtime/driver differences remain possible. | Complete G-006: unify the local dev/test environment with CI. |

Policy note (not a defect): non-lint CI jobs stay on the runner-default
Rust toolchain by G-005 policy; keep the quarterly and 7-day reviews in
`docs/ci-toolchain-policy.md`.
