# SESSION -- Incident Report + Definitive Work Division

> **Historical session log.** The incident and work division below are archived context, not current status; see `docs/README.md` for authoritative sources.


---

## 0. INCIDENT REPORT -- DESTRUCTIVE RESET

### ما حدث
في 2026-06-25، قام Agent-A بتنفيذ `git reset --hard d65e98c` على فرع `master`، مما أدى إلى حذف 6 commits من Agent-B:

| الـ commit | المحتوى | الحالة بعد الاستعادة |
|-----------|--------|---------------------|
| `9f83199` | P0.1: SoftwareBackend tests (13 tests) | [x] مستعاد |
| `05f05a0` | P0.2A: configure_surface zero-size guard | [x] مستعاد |
| `603215b` | Definitive work division for remaining tickets | [x] مستعاد |
| `d248507` | P1.1: fill_raw implementation | [x] مستعاد |
| `cac68b6` | P1.1->P1.2: advance session state | [x] مستعاد |
| `5a4af0b` | Branch protection hooks + session-init script | [x] (جديد) |

### السبب الجذري
1. **لا عزل للفروع**: وكيلان يعملان على `master` مباشرة
2. **لا تحقق مسبق**: لم يقرأ Agent-A `git log --oneline -10` قبل العمل
3. **لا حماية**: `git reset --hard` مسموح على `master` دون رادع

### الإجراء التصحيحي البنيوي
1. **فروع منفصلة لكل وكيل**: `agent-a/*` و `agent-b/*` -- الماستر للدمج فقط
2. **Git hooks**: `pre-commit` + `pre-rebase` تمنع العمليات التدميرية على master
3. **Session init script**: `scripts/session-init.sh` -- يُشغّل في بداية كل جلسة للتحقق من الحالة
4. **استعادة عمل Agent-A**: نُقل إلى فرع `agent-a/p2.7` (ملفات gradient.rs + text.rs لتقسيم lib.rs)

### قاعدة جديدة: لا تلمس ماستر

> ممنوع على أي وكيل:
> - `git reset --hard` على master
> - `git rebase` على master
> - `git push --force` على master
> - تعديل ملفات الوكيل الآخر
>
> المخالف: يُردّ commit فوراً + يُسجّل في INCIDENT REPORT

---

## 1. Completion Record

| التذكرة | المنجز | الوكيل | الـ commit |
|---------|--------|--------|-----------|
| Phase 2 Core | F-001..F-006 (cleanup, rounded rect, glyph cache, scratch pix, DrawImage implemented) | Agent-A | `8e52882` |
| Phase 2 Docs | V-001 resolution, E-001 evaluation | Agent-A | `d87bbc3`, `d65e98c`, `51c6bdc` |
| A2 auto-exit | frame-count env var in compositor.rs | Agent-B | `53f503c` |
| R-006 | LinearGradient (RenderCommand, batcher, backend) | Agent-B | `8bdcb58` (+ review `b759222`) |
| R-005 | Core unit tests (27 tests: geometry, color, scene, command, batcher) | Agent-B | `c2a7281` |
| P0.1 | SoftwareBackend tests (13 tests: fill, stroke, gradient, resize, transparent, frame timing) | Agent-B | `9f83199` |
| P0.2A | Zero-size guard in configure_surface() | Agent-B | `05f05a0` |
| P1.1 | fill_raw -- extract text from Weak<Buffer> + TextNode in the renderer | Agent-B | `d248507` |
| P2.7 | Split lib.rs -> gradient.rs + text.rs + mod declarations | Engine Agent | `229f77e` |
| P2.8 | Two-level glyph cache (L1 shape + L2 positioned) | Engine Agent | `229f77e` |
| P3.11 | Transform/opacity/clip wiring in batcher + renderer + intersect + 4 batcher tests | Engine Agent | `c6bf8a5` |
| Hooks + Scripts | Branch protection + session-init | Agent-B | `5a4af0b` |
| Phase 4 | render_graph, 4 backends, SVG/Path2D/ClipPath, editor, image_store->core | Engine Agent | `0654584` |
| R-002 | fill_raw: Font::DEFAULT/14.0 -> self.default_font/size | Analyst session | `7f55f1b` |
| Deps | remove unused iced-widget from the iced renderer crate | Analyst session | `f30d4e1` |
| SEC-1 | SVG group-depth cap (32) + 1MiB input cap + tests | Analyst session | (uncommitted) |
| INT-1 | draw_image forwards active transform/clip | Analyst session | (uncommitted) |
| R-003/R-004 | DrawImage + rounded-rect integration tests (10 iced tests) | Analyst session | (uncommitted) |

**HEAD**: `4403772` -- Working tree clean; 292 tests pass, 0 clippy warnings (all-targets). Waves 1+3+5-7 done: A6/A3/N1/N3/N4/C7/C6/S-G2/C8/C-batch/P6/D5 + execute.rs split + B1/B2 evidence.

---

## 2. Branch Protocol v2 (ملزم للطرفين)

### قاعدة الفروع
```
master     -> للدمج فقط (يلمسه المستخدم فقط)
agent-a/*  -> أعمال Agent-A (أي فرع يبدأ بـ agent-a/)
agent-b/*  -> أعمال Agent-B (أي فرع يبدأ بـ agent-b/)
```

### آلية العمل
```
1. في بداية كل جلسة: شغّل `bash scripts/session-init.sh`
2. تأكّد من HEAD في SESSION.md
3. أنشئ فرعك: `git checkout -b agent-b/P1.2 master`
4. نفّذ التغييرات فقط في الملفات المسموحة
5. cargo check + cargo test + cargo clippy
6. commit على فرعك
7. لا تدمج على master -- المستخدم يقرر متى يدمج
```

### ممنوع تماماً
- أي عملية تدميرية على master
- تعديل commits الوكيل الآخر
- تنفيذ تذكرة دون إذن
- لمس ملفات خارج النطاق

---

## 3. Scope Lock Rules

### قاعدة النطاق الصارمة

```
لكل تذكرة:
  1. Owner واحد فقط
  2. Files محدّدة بالاسم
  3. Changes محدّدة بالوصف
  4. أي تغيير خارج "Allowed Changes" = خرق
  5. الخرق يُردّ فوراً دون نقاش
```

---

## 4. Completion Status -- All Tickets

| التذكرة | الحالة | الوكيل |
|---------|--------|--------|
| P1.2 DrawImage | [x] | Engine Agent |
| P1.3 RadialGradient | [x] | Engine Agent |
| P2.6 Rustdoc | [x] | Engine Agent |
| P2.7 Split lib.rs | [x] | Engine Agent |
| P2.8 Two-level cache | [x] | Engine Agent |
| P2.9 FxHashMap | [x] | Engine Agent |
| P3.10 Poison guard | [x] | Engine Agent |
| P3.11 Transform/opacity/clip | [x] | Engine Agent |
| P3.12 CI pipeline | [x] | Engine Agent |
| BUG-1 DrawImage return->continue | [x] | Engine Agent |
| BUG-2 Gradient pass-through | [x] | Engine Agent |
| BUG-3 Image unregister on redraw | [x] (was pre-fixed) | Engine Agent |
| G-7 Paragraph::compare | [x] | Engine Agent |

## 5. Merge Order & Dependencies

```
P1.2 (Agent-B) [x]
  v
P1.3 (Agent-B) [x]
  v
P2.6 (Agent-B) [x] ---> P2.7 (Agent-A) ---> P2.8 (Agent-A) ---> P2.9 (Agent-B) [x]
  v
P3.10 (Agent-B) [x] ---> P3.11 (Agent-A) ---> P3.12 (Agent-B) [x]
```

## 6. Current State (updated 2026-09-07, after T1/T2/T3/T4 waves)

- **HEAD**: `a708134` -- feat(T3): path primitives -- NodeKind::Path + arc/ellipse + chart.rs + iced canvas bridge
- **Tests**: 381 pass (215 core + 77 software + 36 iced + 17 opengl + 17 vulkan + 11 webgpu + 8 read-meta) -- verified `cargo test --workspace` 2026-09-07
- **Tests (remeasured 2026-09-17)**: 439 pass, 0 failed (223 core + 86 software + 61 iced + 18 opengl + 20 vulkan + 17 webgpu + 8 read-meta + 3 layer-shell + 3 tray) -- verified `cargo test --workspace`, exit=0
- **Clippy**: 0 warnings (all-targets)
- **T-tasks**: T1 RTL/bidi (`af82d5c`) [x] * T2 glass `core::blur` unified (`b26c6f1`) [x] * T2.1 GPU Kawase pipelines vulkan/webgpu (`93b24d0`/`692ae26`/`351bcba`) + live GL smoke (`41912fd`) [x] * T3 paths canvas/chart (`a708134`) [x] * T4 examples + refs (`3d5f7fb` + `6ed329f`) [x]
- **Open**: T5.2 bench log (measured on a708134: optimize 60.5us / build 43.8us / batch 35.0us), T6 layer-shell/tray skeleton (P2 optional), A2 Phases 2-4 headless

- **HEAD**: tip of `master` after porting the RAM work from the host app's vendored copy
- **Port commits**: `f8f64ef` (feat read-meta CLI) -> `cf6ad2d` (R2 RAM baseline harness) -> `e63c08a` (R1 byte-budgeted shape_cache, Clock eviction). Original authorship retained (git am -p3 from the host app's history; path prefix `vendor/<renderer>/` stripped)
- **Tests**: 298 pass (184 core + 15 iced + 10 opengl + 59 software [54+5 shape_cache] + 12 vulkan + 13 webgpu + 5 read-meta; wayland backend removed)
- **Clippy**: 0 warnings (all-targets)
- **Baseline**: `docs/baseline-2026-09-06.json` regenerated on the host app (67 shape entries / 74 glyph entries / 0 swash post-warmup / 16444B steady / VmHWM 13720kB / read-meta STABLE)
- **Branches**: `master` فقط; `agent-a/p2.7` stale; `before-T-work` = pre-port rollback point (3b18738)
- **Agent-C**: Q.md (533 lines) -- advisory channel
- **Protocol**: `COLLABORATION.md` Q rules (Q1-Q11)
- **All P1-P3 tickets complete + BUG-1/2/3 + G-7 fixed; R-002 fill_raw fixed (2026-07-08)**

### Phase 4 Feature Expansion (Committed 2026-07-08, commit `0654584`)
- RenderGraph pipeline: Optimizer -> Batcher -> CommandEncoder
- OpenGL, Wayland, Vulkan (skeleton), WebGPU (skeleton) backends
- SVG parser, Path2D, ClipPath types
- Editor: cursor, selection, 12 motions, edit actions
- image_store moved from software -> core (backend-agnostic)
- Gaussian shadows (replaced box blur)
- Conversions, EditorTrait, ImageRender extracted from renderer.rs
- Tests: 122 -> 270

### Phase 2 Evaluation Fixes (Applied)

| التذكرة | الوصف | الحالة |
|---------|--------|--------|
| C1 | Zero-size surface guard | [x] |
| C2 | OpenGL texture cache (HashMap) | [x] |
| C3 | Dynamic atlas resize (up to 4096) | [x] |
| C4 | Unified char width (0.6x) | [x] |
| M1 | MAX_GRADIENT_STOPS constant | [x] |
| M2 | Pipeline culling documentation | [x] |
| N1 | SoftwareBackend::pixels() encapsulation | [x] |
| N2 | Removed obsolete batcher re-export | [x] |
| N3 | Wayland backend documentation | [x] |
| N5 | Deduplicated PNG decode | [x] |
| N6 | Added 9 new tests | [x] |
| N8 | image_store ID growth documentation | [x] |
| P4a | Blend state moved to begin_frame | [x] |
| P4c | Shadow blur texture sizing documented | [x] |
| Gaussian | Gaussian blur shader (replaced box blur) | [x] |
| Arabic | Arabic text shaping tests (RTL + bidi) | [x] |

**Total new tests**: +29 (87 -> 116)

### Feature Expansion (Applied)

| التذكرة | الوصف | الحالة |
|---------|--------|--------|
| Vulkan | Vulkan backend skeleton (ash crate) | [x] |
| WebGPU | WebGPU backend skeleton (wgpu crate + WGSL) | [x] |
| SVG | SVG parser (rect, circle, ellipse, line, path, polygon) | [x] |
| Path2D | 2D path type with builder methods + bounding_box | [x] |
| ClipPath | Advanced clipping with NonZero/EvenOdd rules | [x] |
| Gaussian | Software backend shadow blur upgraded to Gaussian | [x] |
| ImageHandle | Fixed type consistency (usize -> u64) | [x] |
| Optimizer | Shadow-aware culling fix | [x] |
| Docs | Updated API_CHANGES.md, project_status.md | [x] |

**Total new tests**: +27 (116 -> 143)
