# Lottie compiler guide (`bitras-animation-lottie`)

`bitras-animation-lottie` is an **offline compiler** from Lottie JSON
to `bitras-animation` IR. It is not a runtime: it parses a composition
once, at load/build time, into a `ValidatedAnimation` that the pure
`bitras-animation` evaluator can sample at any time. Compilation never
happens in the per-frame path. Rendering the evaluated scene is the
job of `bitras-animation-bitras` (adapter to `bitras-core` scenes)
and a backend, exactly as for hand-authored animations.

This guide is the user-facing companion to the tier summary in
`README.md` ("Lottie imports") and the crate documentation in
`integration/lottie-bitras/src/lib.rs`. Everything below describes
the implemented subset at version 0.3.3; gaps the compiler detects
are reported, never silently dropped.

## Install

This tree is consumed internally by path (B-008). In a consumer
manifest:

```toml
[dependencies]
bitras-animation = { version = "0.3.3", path = "path/to/Bitras/animation" }
bitras-animation-lottie = { version = "0.3.3", path = "path/to/Bitras/integration/lottie-bitras" }
```

The compiler itself depends only on `bitras-animation` and
`serde_json`, and takes Lottie JSON as `&str`, so no other setup is
needed. MSRV is 1.90.

## Minimal example

A complete, runnable version lives in
`integration/lottie-bitras/examples/minimal_compile.rs`:

```sh
cargo run -p bitras-animation-lottie --example minimal_compile
```

```text
duration_seconds=1
nodes=3 tracks=1
report: converted=2 approximated=0 unsupported=0
midpoint_layer_tx=45
```

The fixture is one shape layer: a 10x10 square with a solid red fill,
whose position keyframes linearly from x=0 to x=90 over 30 frames at
30 fps. The essentials:

```rust
use bitras_animation::Time;
use bitras_animation_lottie::compile_lottie;

let out = compile_lottie(json_text).expect("fixture compiles");
assert_eq!(out.validated.duration(), Time::from_seconds(1.0));

let mut evaluator = out.validated.evaluator();
let scene = evaluator.evaluate(Time::from_seconds(0.5));
// Linear position: halfway through the move, the layer group is at x=45.
assert!((scene.states[0].world.tx - 45.0).abs() < 0.05);
```

`compile_lottie` returns a `CompileOutput`:

| Field | Meaning |
|---|---|
| `validated` | `ValidatedAnimation` -- scene graph, tracks, assets; sample it with `.evaluator().evaluate(time)` |
| `report` | `Report { converted, approximated, unsupported }` -- human-readable diagnostics, deduplicated |

Always check `report` in development builds: a successful compile can
still carry approximations and unsupported-feature notes.

## API surface

| Item | Role |
|---|---|
| `compile_lottie(json: &str)` | Strict compile (default). Topology-changing morphs are an error. |
| `compile_lottie_with_options(json, options)` | Compile with `CompileOptions`. `lenient_morph: true` resamples such morphs instead of failing; every resampling is reported. Default is `false`. |
| `CompileError` | `InvalidJson`, `MissingField`, `InvalidNumber`, `InvalidValue`, `InvalidKeyframes`, `NoLayers`, `UnsupportedMorph`, `Validation` -- see "Errors" below. |

```rust
use bitras_animation_lottie::{compile_lottie_with_options, CompileOptions};

let out = compile_lottie_with_options(
    json_text,
    CompileOptions { lenient_morph: true },
)?;
```

## Support matrix

### Layers and hierarchy

| Feature | Supported | Notes |
|---|---|---|
| Shape layers (`ty` 4) with parenting | Yes | Parent chains resolve into the scene hierarchy. |
| Solid-color layers (`ty` 1) | Yes | `sc`/`sw`/`sh` become a filled rect shape node. |
| Precompositions (`ty` 0) | Yes, partly | `st` start offset shifts the inner timeline. Loop/stretch are reported unsupported; reference cycles are reported (compilation still succeeds). |
| Text layers (`ty` 5) | Static text | Content, size, color and font family carry over. Animated text uses the first keyframe only. |
| Image layers (`ty` 2) | Asset reference | Emits an image node bound to the asset id (`AssetId`) with the asset's width/height; supplying the pixels is the host's job. Missing assets are reported. |
| Layer visibility windows (`ip`/`op`) | Yes (F-259) | Compiles to a hold-stepped `Visible` track on the layer root when it differs from the composition window; visibility accumulates down the hierarchy. Endpoints clamp to the composition range. |
| Masks | Static + animated additive (F-234/F-260/F-262) | Static unfeathered full-opacity masks compile to the layer root's static `mask_path` under NonZero fill: additive masks union, subtractive masks append reversed-winding holes, inverted (and lone subtractive) masks use the composition rect as the complement base. Animated additive masks compile to a `MaskPath` track on the layer root (one animated mask per layer; topology rules as shape paths); animated subtractive/inverted masks are complement-transformed per keyframe (composition rect + reversed contour). Intersect masks after the additive/subtractive/inverted sequence compile to sequential clip levels (ops after an intersect revoke the stack, reported). A lone difference mask behaves as additive (or its complement when inverted); difference combined with other masks, feathered and partial-opacity masks are reported and skipped. |
| Gaussian Blur layer effect | Yes (F-266) | `ADBE Gaussian Blur 2` compiles to a `Blur` track (or the root's base blur when static); the bridge emits a core Group with a mask filter so the subtree blurs composited. Directional blur (bd != 0) and repeated blur effects are reported; repeat-edge is approximated with clamp sampling (reported). |
| Track mattes, other layer effects | No | Detected and reported in `unsupported`; nothing is silently applied or dropped. |

### Transforms and animation

| Feature | Supported | Notes |
|---|---|---|
| Position, anchor, rotation, scale, opacity (`p/a/r/s/o`) plus skew/axis (`sk/sa`) | Yes | Static or keyframed. Degrees convert to radians, percents to fractions. |
| Hold keyframes | Yes | |
| Temporal Bezier easing | Yes, conditionally | Used when in/out tangents agree across dimensions; otherwise the property linearizes and the fallback is reported. Out-of-range easing handles also linearize with a report entry. |
| 3D values | Projected | Reduced to 2D (z dropped), reported as approximated. |
| Separate-dimension properties | No | Reported unsupported. |
| Expressions without baked keyframes | No | The property is skipped (base value kept) and reported. There is no expression engine, by design (determinism). |
| Time remapping (layer `tm`) | Yes, baked (F-261) | The layer subtree's tracks are resampled at composition-frame steps through the remap (any direction, incl. reverse); interpolation between frame samples is linear, reported as approximated. Static remaps freeze at the remapped source time. Layers inside precompositions remap within their scope; remaps on precomposition layers themselves are reported unsupported. |

### Shapes and paint

| Feature | Supported | Notes |
|---|---|---|
| Paths (`sh`), static | Yes | Tangents are elevated to cubics; topology is preserved by construction. |
| Paths, morphing between keyframes | Yes, same topology | Vertex count and closedness must match (L1). Changed topology is the L2 case below. |
| Rect / ellipse / star (`rc`/`el`/`sr`) | Yes | Synthesized as paths; animated variants compile as path tracks. Star roundness (`os`/`is`) is approximated and reported. |
| Trim paths (`tm` on a shape group) | Static base paths | Baked frame by frame. `m=1` (parallel) is treated as sequential and reported. Trim on an animated base path is not applied. |
| Solid fill / stroke (`fl`/`st`) | Yes | Static or keyframed. |
| Gradient fills (`gf`, linear/radial) | Yes | Static or keyframe-aligned. Gradient highlight is ignored and reported; unsupported gradient types are reported. |
| Gradient strokes (`gs`) | No | Reported unsupported -- core `PathStroke` is solid-color only, so this is blocked upstream, not skipped silently. |
| Dash arrays | No | Reported unsupported. |

### Support tiers (summary)

| Tier | Meaning |
|---|---|
| **L0** | Shape layers with parenting; transforms (static/keyframed); hold and Bezier easing; solid fill/stroke. |
| **L1** | Same-topology morphing paths; gradient fills; rect/ellipse/star shapes; trim on static paths; precomps with `st`; static text; image layers; solid layers. |
| **L2** | Topology-changing morphs. Strict mode (default) fails with `CompileError::UnsupportedMorph` naming the layer/path. Lenient mode resamples to a common vertex count and reports every normalization -- geometry is never truncated to a minimum vertex count without a report entry. |

## Diagnostics workflow

For an existing `.json` file, the bundled diagnostic driver compiles
it and prints node/track counts plus the full report:

```sh
cargo run -p bitras-animation-lottie --example lottie_report -- file.json
```

Output shape:

```text
OK nodes=<n> tracks=<n> duration=<t>
-- converted (<n>)
  ...
-- approximated (<n>)
  ...
-- unsupported (<n>)
  ...
```

A file that fails strict compilation prints the `CompileError`
instead. Use this before blaming the renderer: if a feature is in
`unsupported`, the compiler already told you.

## Errors

`CompileError` variants and their display meanings:

| Variant | Meaning |
|---|---|
| `InvalidJson(e)` | Input is not valid JSON |
| `MissingField(k)` | Required field absent (e.g. `layers`) |
| `InvalidNumber(k)` | Numeric field missing/invalid/non-positive where required (e.g. `fr`, `op`) |
| `InvalidValue(what)` | Structurally invalid value |
| `InvalidKeyframes(what)` | Malformed keyframe list |
| `NoLayers` | Composition has no layers |
| `UnsupportedMorph(what)` | Strict-mode morph whose vertex count or closedness changes; names the layer/path |
| `Validation(e)` | The produced IR failed `bitras-animation` validation |

Malformed shapes and properties are errors or report entries -- the
compiler's test suite includes a never-panic fixture set
(`malformed_shapes_never_panic`, `invalid_inputs_are_explicit_errors`).

## Verification

```sh
cargo test -p bitras-animation -p bitras-animation-bitras -p bitras-animation-lottie
cargo run -p bitras-animation-lottie --example minimal_compile
cargo run -p bitras-animation-lottie --example lottie_report -- file.json
```

The three crates are also a named, blocking CI job (`animation` in
`.github/workflows/ci.yml`). Pixel-level acceptance for compiled
Lottie scenes lives in `integration/lottie-bitras/tests/pixel_acceptance.rs`.

## Non-goals

- No runtime/player: compile once, evaluate the IR.
- No expression engine (by design -- deterministic, bake keyframes in
  the authoring tool instead).
- No mask/matte evaluation, dash rendering, or gradient strokes
  until the corresponding core capabilities exist; until then they
  are reported, not approximated silently.
