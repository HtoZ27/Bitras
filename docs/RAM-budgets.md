# RAM Budgets (R1)

## shape_cache (L1 glyph shapes, software backend)

| Item | Value |
|---|---|
| Hard cap (`MAX_SHAPE_CACHE_BYTES`) | 4 MiB (`backends/software/src/shape_cache.rs:21`) |
| Policy | Clock (second-chance); exact byte accounting (`data.len()` + 64 B/entry overhead) |
| Steady-state keyboard load | tens of KB (R2 baseline: 67 entries) |
| Overshoot rule | the just-inserted key is never evicted by its own insert -- one giant glyph may transiently overshoot by a single entry rather than thrash |
| Eviction safety | Swash is the source of truth; a dropped entry is simply re-rasterized on next use (one `swash_calls`) |
| Endurance gate | `sustained_churn_stays_bounded`: 1000 unique inserts stay within budget, own insert always present |
| Live monitor | `read-meta [--warmup N] <meta.json>...` (stable entries, post-warmup `swash_calls` = 0); `tools/ram-check.sh` + `ram_baseline` example for VmRSS/VmHWM |

## Software backend caches (summary)

| Cache | Bound | On overflow |
|---|---|---|
| L2 glyph cache (`MAX_GLYPH_CACHE_BYTES`) | 4 MiB | LRU eviction; entries re-rasterize from L1/Swash |
| L2b shadow cache (`MAX_SHADOW_CACHE_BYTES`) | 8 MiB | LRU eviction; shadows re-blur once |
| Mask tiles (`MAX_MASK_TILE_BYTES`) | 256 KiB | evict tiles (pure functions of their key) |
| Template paths (`MAX_TEMPLATE_PATHS`) | 128 entries | reset map |
| Decoded image pixmaps (`MAX_IMAGE_PIXMAPS`/`_BYTES`) | 16 entries / 64 MiB | LRU eviction; re-created from the image store |
| Named-surface pool (`MAX_SURFACE_POOL_ENTRIES`/`_BYTES`) | 16 entries / 64 MiB | arbitrary eviction (reuse only, never live stack surfaces) |
| SVG raster cache | 8 entries | oldest-first eviction |
| Global image store (`core::image_store`) | 256 entries / ~256 MiB | LRU eviction; backends re-decode from source |

## Glyph atlases (opengl / vulkan / webgpu)

All three GPU backends cap **each** atlas (mono and colour are
separate textures) at **2048x2048** (16 MiB RGBA8 per atlas):

| Item | Value |
|---|---|
| Vulkan atlases | fixed 2048^2 images (`create_image(2048, 2048)`, `backends/vulkan/src/frame.rs`); the shared CPU packer (`textlayout::AtlasState`) also caps at 2048 (`grow()` returns `false` at the cap). A full atlas drops glyphs with a diagnostic and reclaims space via `reset()` at frame boundaries. |
| WebGPU atlases | fixed `ATLAS_SIZE = 2048` textures (`backends/webgpu/src/pipeline.rs`), same shared packer cap. |
| OpenGL atlases | start at 1024^2 (`backends/opengl/src/text.rs`) and `resize()` doubles up to **2048^2** (content preserved); a full atlas at the cap drops glyphs with a one-time diagnostic and schedules a repack at the frame boundary. |
| Positions | shelf packing returns `None` past the edge and refuses oversize requests, so UVs/copies stay in-bounds. Packer dims must match the GPU texture dims exactly (UVs divide by packer dims). |
| Endurance gates | `atlas_fill_grow_stays_capped` (shared packer: fill -> grow -> 2048 cap, then refuse) and `atlas_fill_stays_bounded` (opengl: fill -> refuse, positions in-bounds). |

Raising the 2048 cap is a GPU-texture + UV change (every backend
would allocate 64 MiB per atlas), so it requires observed
`atlas_drops > 0` evidence from a real workload first.

## vello-cpu backend caches

| Cache | Bound |
|---|---|
| Decoded image pixmaps (`resolve_image_source`) | 16 entries / 64 MiB (mirrors the software backend) |
| Colour-glyph pixmaps (`glyph_pm_cache`) | 4096 entries and 4 MiB, incremental eviction |
| SDF glyph pixmaps (`sdf_pm_cache`) | 4096 entries and 4 MiB, incremental eviction |
| Surface contexts/pixmaps | cleared on `resize()` |

The embedded `bitras-software` fallback additionally carries the
software bounds above.

## Rationale for 4 MiB

Steady state is two orders of magnitude below the cap; the cap only binds
pathological growth (huge documents, unbounded font sweeps). Eviction cost is
one Swash re-rasterization per dropped hot glyph, so a tight cap would trade
RAM for CPU with no steady-state benefit.
