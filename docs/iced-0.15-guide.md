# Using bitras-iced with iced 0.15-dev

This guide is the consumer-side contract for `bitras-iced`: how an external
application depends on it, how the cosmic-text patch is wired, how a backend
is selected, and what changes when moving from iced 0.14 / `iced_tiny_skia`.

The runnable reference is
[`integration/iced/examples/iced_app.rs`](../integration/iced/examples/iced_app.rs).
The iced 0.14 guide is historical: it describes the vendored-renderer bridge
that the 0.15 migration removed.

## Requirements

- Rust **1.93** or newer (`bitras-iced` and iced 0.15-dev both require it).
- A local bitras checkout. The workspace is internal-only (B-008); nothing is
  published to crates.io at this stage.
- Linux build deps used by the font stack (same as CI):

  ```sh
  sudo apt-get install -y libfontconfig-dev libfreetype6-dev
  ```

- A display server for the application window (X11 or Wayland). The default
  software backend needs no GPU, but it still presents through a window.
- Optional, only for GPU backends: a Vulkan driver / GL 3.3 driver. The EGL
  provider is loaded at runtime (`libloading`), so the OpenGL feature adds no
  build-time native dependency.

Keep the bitras checkout as a sibling of your application workspace:

```
my-app/
+-- Cargo.toml
+-- src/main.rs
bitras/
+-- integration/iced/
+-- third_party/cosmic-text/
```

## 1. Cargo.toml

```toml
[package]
name = "my-app"
version = "0.1.0"
edition = "2021"
rust-version = "1.93"

[dependencies]
# Default features: software backend + SVG gradient/text/group opacity.
bitras-iced = { path = "../bitras/integration/iced" }

# Must be the *same git revision* bitras-iced pins; a different rev gives
# you two incompatible iced_core types. default-features = false keeps
# wgpu / tiny-skia out. See "Why vello-cpu" below.
iced = { git = "https://github.com/iced-rs/iced", rev = "1778a675d3183f40c2e7cc2ab3234fe03cdba734", default-features = false, features = ["vello-cpu", "thread-pool", "x11", "wayland", "wayland-dlopen"] }

# Mandatory: iced depends on the hecrj cosmic-text git source; bitras-fonts
# depends on the local fork by path. Patch the git source so the process has
# one cosmic-text build and one FontSystem. The path is relative to *this*
# workspace root, and [patch] is only read from the workspace root.
[patch."https://github.com/hecrj/cosmic-text.git"]
cosmic-text = { path = "../bitras/third_party/cosmic-text" }
```

Backend features are additive unless `default-features = false` is set;
`software` is the zero-system-dependency path:

| Backend | Dependency line |
|---|---|
| software (default) | `bitras-iced = { path = "..." }` |
| OpenGL | `{ ..., default-features = false, features = ["opengl"] }` |
| Vulkan | `{ ..., default-features = false, features = ["vulkan"] }` |
| WebGPU | `{ ..., default-features = false, features = ["webgpu"] }` |
| software + OpenGL, etc. | list both features |

SVG paints are on in the default set (`svg-group-opacity`, `svg-text`,
`svg-gradient`). `--no-default-features` with an explicit backend list opts
out; `svg-color-rotation` and `svg-gzip` remain opt-in.

### Why `vello-cpu`

`iced_renderer` refuses to compile in **release** mode without a built-in
renderer feature (`wgpu` or `vello-cpu`), even though bitras replaces that
renderer. `vello-cpu` is the smaller choice and does not pull the wgpu stack;
Bitras never runs it. Debug builds compile without either, but keeping
`vello-cpu` in the manifest means `cargo build --release` and
`cargo run --release` work unchanged.

## 2. src/main.rs

```rust
use iced::widget::{column, text, Widget};
use iced::{Task, Theme};

use bitras_iced::BitrasRenderer;

fn main() -> iced::Result {
    iced::application(App::default, App::update, App::view)
        .title("my-app")
        .theme(Theme::Dark)
        .run()
}

#[derive(Default)]
struct App;

#[derive(Debug, Clone)]
enum Message {}

impl App {
    fn update(&mut self, _message: Message) -> Task<Message> {
        Task::none()
    }

    fn view(&self) -> impl Widget<Message, Theme, BitrasRenderer> + '_ {
        column![text("Rendered by Bitras").size(24)].padding(32)
    }
}
```

`BitrasRenderer` is the only Bitras-specific type. It implements
`compositor::Default`, so `iced::application(...).run()` instantiates
`BitrasCompositor`; there is no manual compositor or window setup. The full
example adds buttons, a progress bar and a text input, and shows the
`--smoke` exit used by CI.

## 3. Run and pick a backend

```sh
cargo run                          # auto: software without a display; GPU when available
BITRAS_BACKEND=software cargo run  # force the CPU path
BITRAS_BACKEND=vulkan cargo run    # requires the vulkan feature
cargo run --release                # works because vello-cpu is enabled
```

Resolution order:

1. an explicit backend passed to `BitrasCompositor::with_backend`
   (custom-runtime apps; `iced::application` uses `None`),
2. `BITRAS_BACKEND` (`software`, `opengl`, `vulkan`, `webgpu`, `auto`),
3. auto: with a display server, the first compiled GPU backend (OpenGL, then
   Vulkan), falling back to software with a logged reason; without a display,
   software.

The chosen path is logged once at startup:

```
[bitras] backend: BITRAS Render (Software) (auto: true)
```

An explicit GPU request fails cleanly if that backend was not compiled in.
`BITRAS_BACKEND=auto`, an empty value and unset all mean auto.

Image decoding limits (B-006) apply to every backend: 64 MiB and 48 MP per
image by default, overridable with `BITRAS_MAX_IMAGE_BYTES` and
`BITRAS_MAX_IMAGE_PIXELS` (read once on the first decode). WebP is decoded
inline (first frame); AVIF/TIFF/ICO are not supported yet.

## 4. Migrating from iced 0.14 / iced_tiny_skia

| iced 0.14 / tiny-skia | iced 0.15 + bitras |
|---|---|
| vendored `iced_graphics`, `iced_tiny_skia`, `cryoglyph` + `[patch.crates-io]` for each | no iced subcrate vendoring; one `[patch."https://github.com/hecrj/cosmic-text.git"]` at the consumer root |
| `iced_tiny_skia::Renderer` / `iced::Renderer` | `bitras_iced::BitrasRenderer` |
| `type Renderer = ...` alias and `.into()` conversions everywhere | `impl Widget<Message, Theme, BitrasRenderer>`; 0.15 widgets return `impl Widget`, and `Element` is only needed when you explicitly box (`Widget::boxed`) |
| iced 0.14 `Application`/`Sandbox` trait impls | 0.15 `iced::application(boot, update, view)` builder (or `iced::run(update, view)` for `Default` state); `view` returns a widget, not an `Element` |
| manual compositor + surface wiring | `BitrasRenderer: compositor::Default`, automatic through `iced::application` |
| `iced` default features (wgpu, tiny-skia) | `default-features = false` + `vello-cpu` only for the release-build requirement |
| cosmic-text 0.19 via vendored iced crates | cosmic-text 0.19 from the same local fork, patched once |
| `bitras` 0.3.x with Rust 1.90 | `bitras-iced` with Rust 1.93 (other workspace crates stay at 1.90) |

Other 0.15 changes that surface in app code:

- The application builder uses closures (`boot`, `update`, `view`) in the Elm
  style; `.title(..)`, `.theme(..)`, `.subscription(..)` are builder methods.
- `Task::perform`/`Task::future` replace `Command`; `iced::exit()` quits.
- Widgets are generic over a renderer; annotate the returned type with
  `BitrasRenderer` (as above) instead of relying on the default alias.
- Text layout and editing go through `BitrasParagraph` / `BitrasEditor`
  internally; application code keeps using the normal iced text widgets.
- GPU present paths use the raw display/window handles iced supplies; the
  integration resolves EGL/WSI itself (no per-app window plumbing).

## 5. Verify the setup

```sh
# one cosmic-text source: exactly one line, from the patched git source
cargo tree -i cosmic-text | head

# build the whole dependency graph
cargo check

# CI-style boot of the reference app (run from the bitras checkout):
# present at least one frame, then exit 0
cargo run -p bitras-iced --example iced_app -- --smoke
```

Troubleshooting:

- **Two `FontSystem` types / mismatched cosmic-text errors**: the `[patch]`
  section is missing, is not in the consumer workspace root, or points at a
  different checkout. `cargo tree -d` must not list two cosmic-text sources.
- **`iced_core` type mismatches**: your `iced` dependency resolved to a
  different revision than the one `bitras-iced` pins. Pin the exact rev shown
  in `integration/iced/Cargo.toml`.
- **Release build refuses to compile `iced_renderer`**: add `vello-cpu` (or
  `wgpu`) to the iced features.
- **It silently runs software**: the startup line says which backend won and
  whether it was auto; request `BITRAS_BACKEND=vulkan` (or `opengl`) or check
  that the feature was compiled in.
- **No window on a headless host**: the software backend still needs an X11 or
  Wayland display; use xvfb in CI.
