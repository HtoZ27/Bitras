# Project artwork

| File | Dimensions | Use |
|---|---|---|
| `bitras-icon.png` | 1024x1024 RGBA | Transparent app/repository icon (rounded-square crop of the edited artwork). |
| `bitras-social.jpg` | 1774x887 RGB | GitHub social-preview card -- the edited wordmark artwork. |
| `bitras-source.jpeg` | 1254x1254 RGB | Original artwork kept for provenance. |

The README hero uses `bitras-social.jpg` and the `showcase` render. GitHub does not expose an API for a
repository's social preview or avatar, so upload the two files manually once:

1. **Social preview:** repository **Settings -> General -> Social preview -> Edit**
   and upload `docs/assets/bitras-social.jpg`.
2. **Avatar / organisation icon:** use `docs/assets/bitras-icon.png` wherever the
   account or organisation avatar is set (GitHub resolves repo icons from the
   owner avatar, not from the repository tree).

# Example renders

Every image below is a deterministic `SoftwareBackend` render produced from
the workspace example at the stated size. The commands run from the repository
root and reproduce the files byte for byte; `--frames 3` (or `--frames 1` for
the single-frame widget examples) checks frame equality during the run.

| File | Dimensions | Source | Regenerate |
|---|---|---|---|
| `examples/showcase.png` | 1440x1440 RGBA | `examples/showcase` | `cargo run -p showcase -- --screenshot docs/assets/examples/showcase.png --frames 3` |
| `examples/depth-25d.png` | 1440x900 RGBA | `examples/depth-25d` | `cargo run -p depth-25d -- --screenshot docs/assets/examples/depth-25d.png --frames 3` |
| `examples/backgrounds.png` | 1440x820 RGBA | `examples/backgrounds` (time 1.1 s) | `cargo run -p backgrounds -- --screenshot docs/assets/examples/backgrounds.png --time 1.1 --frames 3` |
| `examples/charts.png` | 1440x900 RGBA | `examples/charts` | `cargo run -p charts -- --screenshot docs/assets/examples/charts.png --frames 3` |
| `examples/candle-3d.png` | 1280x800 RGBA | `examples/candle-3d` | `cargo run -p candle-3d -- --screenshot docs/assets/examples/candle-3d.png --frames 3` |
| `examples/glass-fr.png` | 230x600 RGBA | `examples/widget-glass` (`--layout fr-afnor`) | `cargo run -p widget-glass -- --screenshot docs/assets/examples/glass-fr.png --layout fr-afnor` |
| `examples/glass-ar.png` | 230x600 RGBA | `examples/widget-glass` (`--layout ara`) | `cargo run -p widget-glass -- --screenshot docs/assets/examples/glass-ar.png --layout ara` |
| `examples/dashboard-fr.png` | 900x650 RGBA | `examples/dashboard-tab` (`--layout fr-afnor`) | `cargo run -p dashboard-tab -- --screenshot docs/assets/examples/dashboard-fr.png --layout fr-afnor` |
| `examples/dashboard-ar.png` | 900x650 RGBA | `examples/dashboard-tab` (`--layout ara`) | `cargo run -p dashboard-tab -- --screenshot docs/assets/examples/dashboard-ar.png --layout ara` |

Live X11 keyboard captures used by the README live under `a2/` (for example
`a2/host/rgb/fr_idle.png`); they are captured evidence from the X11 host
harness rather than workspace example renders.
