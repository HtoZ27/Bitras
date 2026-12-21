# F4 -- Thread-Safety Audit (daemon, two windows)

## Scope

Process-global shared state in bitras reachable when one daemon process
drives two windows/compositors. Per-window state (backend instances, glyph
caches, `BitrasCompositor::current_layout`, paragraph buffers) is instance-owned
and needs no sharing discipline.

## Inventory

| Global | Discipline | Verdict |
|---|---|---|
| `bitras_fonts` box (`CELL`/`DEFERRED_FONTS`) | single process-wide `Mutex<FontSystem>` (OnceLock), poison-recovering lock, deferred queue 64-entry/16 MiB caps | safe -- one shared database for ALL backends and measurement (M1); no per-backend divergence possible |
| `image_store` | `Mutex`, poison-recovering `lock_store()`, `AtomicU64` IDs, entry/byte caps with oldest-first eviction | safe -- IDs unique across threads |
| `image_render::png_dims_cache` | bounded (128, clear-on-full), poison-tolerant `.ok()` reads (miss => re-decode) | safe -- degrades, never panics |
| `bitras_fonts` shared `FontSystem` (M1 box) | `Mutex`, poison-recovering lock | safe (one global lock; serialization cost is G38 perf work, not a safety issue) |
| `compositor` layout meta | **was** write-once `OnceLock` with silently dropped re-sets | **fixed below** |

## Finding + fix

`set_layout_meta` used write-once `OnceLock` globals and discarded the `Err`
on every later set. Any post-boot set (runtime layout switch, second window)
was silently dropped, so screenshot sidecars could carry stale layout metadata
with zero signal. Replaced with a `Mutex<(String, String)>` (last-writer-wins,
poison-recovering, same public signature -- no app-side change). The app model
has one active layout at a time, so latest-set is truth; per-screenshot sync
into `BitrasCompositor::current_layout` is unchanged.

Regression gate: `compositor::tests::layout_meta_last_writer_wins`
(set twice => second value visible).

## Verification

- New gate green; full workspace suite green (`cargo test`, debug + release paths per VENDOR.md).
- No new globals introduced; no `unsafe` touched; RAM impact zero (two `String`s, process-lifetime, bounded by layout-name length).
