# widget-iced live probe

A vusial2-shaped dashboard rendered by the retained bitras widget tree through
iced and `BitrasRenderer`. It is the live harness for widget and native-window
work; the engine's own tests do not need a display.

```sh
cargo run -p widget-iced
```

## Native window switches

| Variable | Default | Meaning |
|---|---|---|
| `PROBE_SCREEN_W`, `PROBE_SCREEN_H` | `1920`, `1080` | Monitor work area used for placement |
| `PROBE_NATIVE` | `1` | Apply `InputRegionSink` + policy to the native window (X11 or Wayland) |
| `PROBE_POINTER` | `widgets` | `widgets`, `full`, `none` |
| `PROBE_STACKING` | `top` | `background`, `bottom`, `top`, `overlay` |
| `PROBE_RESERVE` | `0` | Top reserve thickness in logical pixels (0 disables) |
| `PROBE_FOCUSABLE` | `1` | EWMH `WM_HINTS.input` |
| `PROBE_WM_IGNORE` | `0` | Ask for dock/ignore semantics (pre-map override is host-side) |
| `PROBE_BLUR` | `0` | Pass `blur` to iced/winit (Wayland backdrop effect; X11 no-op) |

The probe applies the native policy once per distinct laid-out region, logs the
first `ApplyReport` (or error) to stderr, and leaves re-application to region
changes. Under X11 the report installs `ShapeInput`; under Wayland it installs
`wl_surface.set_input_region` in surface-local logical pixels and lists the
policy pieces an xdg_toplevel cannot express (`stacking`, `reserve`,
`focusable`, ...) in `limitations`. See `docs/native-window-policy.md` for the
verified X11 and layer-shell/sway behaviour.

## Interaction

- Refresh publishes a message and rewrites the footer; close exits.
- Tab/Shift-Tab move focus; Enter/Space activate.
- Only the two footer buttons accept input; the rest of the panel is a hole
  (`NO_HIT`), which is what the X11 `ShapeInput` and the Wayland input region
  exercise.
