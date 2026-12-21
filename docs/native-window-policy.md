# Native window policy (P0)

`bitras-native-window` is the seam between a laid-out widget surface and the
window system. It exists because click-through, stacking, reserved edges and
focusability are **window** properties, not scene properties: the renderer can
draw a hole, but only the window backend can make the pointer pass through it.

## Contract

1. `WidgetView` lays the retained tree out and publishes the hit region to an
   `InputRegionSink` (`with_input_region_sink`).
2. The host reads the sink and calls
   `bitras_native_window::apply(window, &policy, &region, scale)`. `apply`
   needs both `HasWindowHandle` and `HasDisplayHandle` so it can pick the X11
   or Wayland backend; a host holding raw handles calls `apply_raw`.
3. `apply` computes the effective region from `PointerPolicy`:
   - `Widgets` -> merged widget rectangles (holes pass through),
   - `Full` -> one rectangle covering the surface,
   - `None` -> empty region (whole window click-through),
   then installs it plus every window policy the platform can express. Pieces
   the platform cannot express are returned in `ApplyReport::limitations`
   instead of failing the whole apply.

```rust
use bitras_iced::{InputRegionSink, WidgetView};

let sink = InputRegionSink::new();
let view = WidgetView::new(tree).with_input_region_sink(sink.clone());
// Later, from an iced window task:
// bitras_native_window::apply(window, &policy, &sink.get().unwrap(), scale)
```

The scale is applied only at this boundary: the tree and the sink stay in
logical widget pixels; `physical_rects` rounds outward and clips to the
surface, so fractional scale factors keep a full hit target.

## What the X11 backend installs

| Policy | Native request |
|---|---|
| `PointerPolicy::Widgets` | `ShapeInput` from merged hit rectangles |
| `PointerPolicy::Full` | `ShapeInput` covering the window |
| `PointerPolicy::None` | empty `ShapeInput` |
| `Stacking::{Top,Overlay}` | `_NET_WM_STATE_ABOVE` + X `StackMode::ABOVE` |
| `Stacking::{Bottom,Background}` | `_NET_WM_STATE_BELOW` + X `StackMode::BELOW` |
| `sticky` | `_NET_WM_STATE_STICKY`, `_NET_WM_DESKTOP = 0xffff_ffff` |
| `skip_taskbar` | `_NET_WM_STATE_SKIP_TASKBAR`, `_NET_WM_STATE_SKIP_PAGER` |
| `reserve` / `wm_ignore` | `_NET_WM_WINDOW_TYPE_DOCK` |
| `reserve` | `_NET_WM_STRUT` / `_NET_WM_STRUT_PARTIAL` (physical pixels) |
| `focusable=false` | `WM_HINTS.input = False` |

The X11 strut is screen-relative, so a reservation on a secondary monitor is
approximated by the partial start/end fields. This is the concrete gap that
Wayland layer-shell closes; do not read the X11 path as multi-monitor-exact.

## What the Wayland backend installs

The `wayland` feature (`wayland-client 0.31`, system libwayland) attaches to
winit's existing `wl_display` through `Backend::from_foreign_display`, builds a
private registry/event queue, and installs the input region on the surface
winit already owns. Only the private queue is dispatched; winit's queue and its
socket are shared, not replaced.

| Policy | Native request |
|---|---|
| `PointerPolicy::Widgets` | `wl_region` from merged hit rectangles + `wl_surface.set_input_region` |
| `PointerPolicy::Full` | one `wl_region` rectangle covering the surface |
| `PointerPolicy::None` | empty `wl_region` |
| `stacking`, `reserve`, `focusable`, `wm_ignore` | reported in `limitations` on an xdg_toplevel; layer-shell owns these |
| `sticky`, `skip_taskbar` | compositor policy, reported in `limitations` |

Wayland rectangles are **surface-local logical pixels**. The compositor applies
the output scale, so the backend calls the shared planner with scale `1.0` and
reports `input_space = "surface-local"`; `scale` is echoed for diagnostics only.
The region object is destroyed immediately after `set_input_region`; the
compositor keeps the region contents.

## Verified (2026-12-03, Xephyr)

**Click-through**, 900x760 Xephyr, `xev` as the window below:

- Input shape after apply: two rectangles
  `(10,531,22,33)` and `(37,531,51,33)` (close + refresh).
- Click in a panel hole: `xev` `ButtonPress` 0 -> 1.
- Click the refresh rectangle: probe `refresh clicked` 0 -> 1, `xev` unchanged
  (1 -> 1).
- `PROBE_NATIVE=0` control: shape is the full `260x660`; the same hole click
  does **not** reach `xev` (1 -> 1).

**Pointer matrix** (`PROBE_POINTER=widgets|full|none`):

| Mode | Rectangles | Hole click reaches `xev` |
|---|---:|---|
| widgets | 2 | yes |
| full | 1 | no |
| none | 0 | yes |

**EWMH policy**, same probe with `PROBE_RESERVE=44 PROBE_STACKING=top
PROBE_FOCUSABLE=0` under `xfwm4`:

- `_NET_WM_WINDOW_TYPE = _NET_WM_WINDOW_TYPE_DOCK`
- `_NET_WM_STATE` contains `ABOVE, STICKY, SKIP_TASKBAR, SKIP_PAGER`
- `_NET_WM_STRUT_PARTIAL = 0, 0, 44, 0, ..., 618, 877, 0, 0`
- `_NET_WORKAREA` changed from `0, 0, 900, 760` to `0, 44, 900, 716`
- `_NET_CLIENT_LIST_STACKING` puts the widget window above the control window
- `WM_HINTS`: `Client accepts input or input focus: False`; keyboard focus
  stays on the control window while the pointer click still activates refresh.

**Inverse policy**, `PROBE_RESERVE=0 PROBE_STACKING=bottom PROBE_FOCUSABLE=1`:

- `_NET_WM_WINDOW_TYPE = _NET_WM_WINDOW_TYPE_NORMAL`
- `_NET_WM_STATE` contains `BELOW` (and the default sticky/skip states)
- `_NET_WM_STRUT` / `_NET_WM_STRUT_PARTIAL` are absent and `_NET_WORKAREA`
  stays `0, 0, 900, 760`
- `_NET_CLIENT_LIST_STACKING` puts the widget window below the control window
- `WM_HINTS`: `Client accepts input or input focus: True`

**Scale round-trip** (`cargo test -p bitras-native-window --features x11 --
--ignored` against a live display):

- logical `(10,10,20,10)` at scale 2 -> `ShapeInput (20,20,40,20)`
- top reserve 44 at scale 2 -> strut `88`
- window type flips normal -> dock, `WM_HINTS.input` is `False`.

## Verified (2026-12-03, sway 1.9 headless)

Compositor: extracted user-space `sway 1.9`, `WLR_BACKENDS=headless`,
`WLR_RENDERER=pixman`, one 1280x720 output, driven by a
`wlr-virtual-pointer` injector. The probe surface is a real `zwlr_layer_shell_v1`
top layer, 260x660 at top-right with margins `44,22` (origin `998,44`). Its
input region is produced by `bitras-layer-shell::policy::input_rects` from the
same fractional logical rectangles as the iced probe, so the shared planner is
what the compositor receives.

**Protocol trace**, native `bitras-native-window` path on the iced window:

```text
wl_region@38.add(10, 531, 22, 33)
wl_region@38.add(37, 531, 51, 33)
wl_surface@19.set_input_region(wl_region@38)
wl_region@38.destroy()
```

Exactly one `set_input_region` in the session, never reset; commits continue.
A click at absolute `(570,578)` on `(510,30)+260x660` reaches the refresh button
and logs `[probe] refresh clicked`.

**Pointer matrix** on the layer surface, clicking the panel hole at `(1088,114)`
and the refresh rectangle at `(1058,592)`:

| Mode | Rectangles | Hole click | Refresh click |
|---|---|---:|---|
| `Widgets` | `(10,531,22,33)`, `(37,531,51,33)` | background sink `(1088,114)` | widget `(60,548)` |
| `Full` | `(0,0,260,660)` | widget `(90,70)` | widget `(60,548)` |
| `None` | none | background sink `(1088,114)` | background sink `(1058,592)` |

The sink is a background-layer surface filling the output; the coordinates are
surface-local logical pixels. This is the click-through claim proved on a real
compositor, not inferred from the protocol trace.

**Stacking.** The iced xdg window was moved to `(998,44)`, exactly under the
layer surface, and the same `(1058,592)` click was injected:

| Layer | Receiver |
|---|---|
| `Top` | layer widget `(60,548)`, iced refresh 0 |
| `Overlay` | layer widget `(60,548)`, iced refresh 0 |
| `Bottom` | iced `refresh clicked` 1, layer 0 |

**Reserve.** The reserve strip is a second top-layer surface anchored
`TOP|LEFT|RIGHT` with `set_exclusive_zone(44)`. `swaymsg -t get_tree` reports the
workspace rect:

- zone `44` -> `{"x":0,"y":44,"width":1280,"height":676}`
- zone `0` -> `{"x":0,"y":0,"width":1280,"height":720}`

**Focusability.** `focusable=false` maps to `KeyboardInteractivity::None` and
the iced window stays `focused=true` after clicking the layer;
`focusable=true` maps to `OnDemand` and the same click moves focus away
(`iced focused=false`).

**Why an xdg_toplevel cannot do this.** With `PROBE_POINTER=none` the iced
window's region is empty and `ApplyReport` reports `input_rects: 0`, yet clicks
over it never reach the window below. Sway's `node_at_coords` returns the
container with `surface = NULL`, so `on_titlebar` is true in
`sway/input/seatop_default.c handle_button` and the press is consumed as a
focus/move gesture. Layer surfaces hit-test through
`layer_surface_at` -> `wlr_layer_surface_v1_surface_at`, which respects the
input region, so holes in a layer surface fall through to the window below.
This is why click-through, stacking and reserve require layer-shell.

### Reproduce

```sh
# headless wlroots compositor (sway 1.9, pixman, one 1280x720 output)
WLR_BACKENDS=headless WLR_RENDERER=pixman sway --unsupported-gpu -c sway.conf

cargo build -p bitras-layer-shell --bin layer-probe
# knobs: LAYER_POINTER=widgets|full|none  LAYER_STACKING=background|bottom|top|overlay
#        LAYER_RESERVE=<px>  LAYER_FOCUSABLE=1
LAYER_POINTER=widgets LAYER_STACKING=top LAYER_RESERVE=44 layer-probe

# wlr-virtual-pointer injector: absolute motion + click per coordinate pair
vptr 1088 114 1058 592
```

`layer-probe` creates three surfaces on one connection: the widget panel, a
44px reserve strip, and a background sink that fills the output. The sink is
what proves a hole click passed through; the stacking rows used the iced probe
moved to `(998,44)` under the panel. The reserve is measured with
`swaymsg -t get_tree`.

## Verified (2026-12-03, COSMIC/Pop!_OS 26.04, QEMU)

Compositor: Pop!_OS 26.04 LTS live session, COSMIC/Wayland, 1280x800, QEMU
8.2.2 with KVM, virtio-vga and usb-tablet absolute pointer. The session socket
is `wayland-1` under `/run/user/1000`. This is a full desktop session, not a
nested headless compositor.

**Our backend.** The iced probe (260x660, xdg_toplevel) applied the same
fractional rectangles through `bitras-native-window`:

```text
[probe] region: InputRegion { width: 260.0, height: 660.0, rects: [
  Rect { x: 10.0, y: 531.5103, width: 21.42041, height: 32.443214 },
  Rect { x: 37.42041, y: 531.5103, width: 49.934998, height: 32.443214 }] }
[probe] native: ApplyReport { backend: "wayland", input_rects: 2, scale: 1.0,
  states: [], window_type: "xdg_toplevel", strut: None,
  input_space: "surface-local", limitations: ["stacking (needs layer-shell)",
  "sticky (compositor policy)", "skip_taskbar (compositor policy)"] }
[probe] refresh clicked
```

Protocol trace (`WAYLAND_DEBUG=client`), second apply:

```text
-> wl_compositor#55.create_region(new id wl_region#58)
-> wl_region#58.add(10, 531, 22, 33)
-> wl_region#58.add(37, 531, 51, 33)
-> wl_surface#29.set_input_region(wl_region#58)
-> wl_region#58.destroy()
```

A click at `(136,626)` (window origin `(72,72)` + the refresh rectangle)
logged `[probe] refresh clicked`, so COSMIC honored the region.

**Layer matrix.** `layer-probe` created the same three surfaces; COSMIC
configured widget `260x660`, reserve `1280x44`, sink `1280x800`.

| Mode | Click | Result |
|---|---|---|
| `Widgets` | `(1075,590)` | widget press `(76.96,545.96)` |
| `Widgets` | `(1088,114)` hole | no widget press; no sink press |
| `Full` | `(1200,300)` | widget press `(201.96,255.97)` |
| `Full` | `(1088,114)` | widget press `(89.93,69.99)` |
| `None` | `(1075,590)`, `(1200,300)` | no widget events |

**Stacking.** With `Top` the installer (normal xdg window) sat below the panel;
the click at `(1058,592)` reached the widget (`76.96,545.96`). With `Bottom`
the installer covered the panel's left part, the same click reached the
installer and changed its page to the Albanian details; the widget logged
nothing. The visible sliver at the installer's right edge was the only part of
the second rectangle still exposed.

**Reserve.** `exclusive_zone=44` produced a `1280x44` strip below COSMIC's
36px panel; the probe accepted `zone=44` and `zone=0`. No IPC tool was
available to read the work area on COSMIC; the numeric work-area check remains
the sway `get_tree` result.

**Difference from sway.** COSMIC did not deliver pointer presses to the
`Background` layer sink: hole clicks over the desktop were consumed by the
session, so the sink stayed silent. The pass-through claim on COSMIC is instead
proved by the `Top`/`Bottom` xdg differential above and by the installer page
change. This is compositor policy, not a region failure: the same click was
delivered to the widget under `Full`.

## Verified (2026-12-03, Fedora 45 Sway 1.12, QEMU)

Compositor: Fedora Linux 45 (Sway) live session
(`Fedora-Sway-Live-45-1.4.x86_64.iso`), `sway 1.12`, kernel
`7.2.11-300.fc45.x86_64`, 1280x800, QEMU 8.2.2 with KVM, virtio-vga and
usb-tablet absolute pointer. The session socket is `wayland-1` under
`/run/user/1000`. This is a full desktop session with the Sway bar, not a
nested headless compositor.

**Our backend.** The release `widget-iced` applied the fractional region to its
xdg_toplevel:

```text
[probe] region: InputRegion { width: 260.0, height: 660.0, rects: [
  Rect { x: 10.0, y: 531.511, width: 21.42041, height: 32.443214 },
  Rect { x: 37.42041, y: 531.511, width: 49.934998, height: 32.443214 }] }
[probe] native: ApplyReport { backend: "wayland", input_rects: 2, scale: 1.0,
  states: [], window_type: "xdg_toplevel", strut: None,
  input_space: "surface-local", limitations: ["stacking (needs layer-shell)",
  "sticky (compositor policy)", "skip_taskbar (compositor policy)"] }
```

Protocol trace (`WAYLAND_DEBUG=client`), second apply:

```text
-> wl_compositor#52.create_region(new id wl_region#54)
-> wl_region#54.add(10, 531, 22, 33)
-> wl_region#54.add(37, 531, 51, 33)
-> wl_surface#28.set_input_region(wl_region#54)
-> wl_region#54.destroy()
```

A click at absolute `(960,635)` reached the refresh rectangle and logged
`[probe] refresh clicked`, so Sway honored the surface-local region.

**Layer matrix.** The same `layer-probe` three-surface setup on the live
session:

| Mode | Hole `(1088,114)` | Refresh `(1058,592)` |
|---|---|---|
| `Widgets` | background sink | widget `(60,548)` |
| `Full` | widget `(90,70)` | widget `(60,548)` |
| `None` | background sink | background sink |

Fedora Sway, unlike COSMIC, delivers hole clicks to the `Background` sink, so
click-through is directly observed on this compositor as well.

**Stacking.** With a fullscreen xdg window present, `Top` and `Overlay` layer
surfaces rendered above it and kept receiving input; `Bottom` rendered below
it and was covered by the fullscreen window.

**Reserve.** `swaymsg -t get_tree` on the workspace:

- zone `44` -> `{"x":0,"y":74,"width":1280,"height":726}`
- zone `0` -> `{"x":0,"y":30,"width":1280,"height":770}`

The 30px offset is Sway's bar; the 44px zone is added below it, so the work
area shrinks by exactly the requested amount.

**Build/boot note.** Build the release probe before starting the guest.
Running `cargo build --release` in parallel with a 4GB guest froze this 7.7GB
host; the working sequence was `nice -n 10 cargo build --release -j 2 -p
widget-iced`, then QEMU with `-m 3072`, never concurrently.

## Verified (2026-12-04, Fedora 45 KDE Plasma 6.8.1, QEMU)

Compositor: Fedora Linux 45 (KDE Plasma Desktop Edition) live session
(`Fedora-KDE-Desktop-Live-45-1.4.x86_64.iso`), `plasma-workspace 6.8.1-3.fc45`,
`kwin 6.8.1-2.fc45`, kernel `7.2.11-300.fc45.x86_64`, QEMU 8.2.2 with KVM,
virtio-vga and usb-tablet. `kscreen-doctor` reports one `Virtual-1` output,
`1280x800@74.99`, scale `1`; the session socket is `wayland-1`. This is a full
Plasma desktop session, not a nested headless compositor.

**Protocols.** `wayland-info` on the active VT lists 68 globals, including
`zwlr_layer_shell_v1` v5 and `ext_background_effect_manager_v1` v1. It does not
list `org_kde_kwin_blur`; that interface string is absent from `kwin_wayland`
and `libkwin.so.6`, and only the `kwin_blur_config.so` settings UI and
`libblurlay.so.3` carry "blur" in their names. `wl_output` v4 appears only while
the session VT is active: after switching away, the same probe saw the other
globals but no `wl_output`, and `kscreen-doctor` printed "no outputs". Output
enumeration from an inactive VT is therefore unreliable.

**Our backend (xdg_toplevel).** The release `widget-iced` applied the same
fractional region as under Sway:

```text
[probe] region: InputRegion { width: 260.0, height: 660.0, rects: [
  Rect { x: 10.0, y: 531.511, width: 21.42041, height: 32.443214 },
  Rect { x: 37.42041, y: 531.511, width: 49.934998, height: 32.443214 }] }
[probe] native: ApplyReport { backend: "wayland", input_rects: 2, scale: 1.0,
  states: [], window_type: "xdg_toplevel", strut: None,
  input_space: "surface-local", limitations: ["stacking (needs layer-shell)",
  "sticky (compositor policy)", "skip_taskbar (compositor policy)"] }
```

A click at `(572,595)` reached the refresh rectangle and logged
`[probe] refresh clicked`. Unlike Sway, KWin ignored the position requested in
`iced::window::Settings` and centred the 260x660 window (origin `(510,43)`), so
an xdg_toplevel cannot pin a widget to a corner; layer-shell is required for
placement.

**Layer matrix.** `layer-probe` on the live session:

| Mode | Hole `(1088,114)` | Refresh `(1058,592)` |
|---|---|---|
| `Widgets` | sink `(1088,114)` | widget `(60,548)` |
| `Full` | widget `(90,70)` | widget `(60,548)` |
| `None` | sink `(1088,114)` | sink `(1058,592)` |

Exact pointer lines from the `Widgets` run:

```text
[layer] SINK press button=272 at (1087.9296875, 113.98828125)
[layer] WIDGET press button=272 at (59.9296875, 547.96875)
```

The widget surface landed at `(998,44)` (260x660, margin 44/22), so KWin does
honour layer-shell anchors and margins even though it ignores xdg_toplevel
positions. The hole click reached the `Background` sink, exactly as it did on
Sway; the refresh click stayed on the `Top` widget.

**Reserve.** With the probe's `exclusive_zone = 44`, a vertically-maximised
Konsole was placed at `y = 44`; after the probe exited and the zone disappeared,
the same window moved to `y = 0`. KWin subtracts the zone from the work area.

**Blur.** KWin 6.8.1 advertises `ext_background_effect_manager_v1` v1 instead of
`org_kde_kwin_blur`. `busctl --user call org.kde.KWin /Effects
org.kde.kwin.Effects isEffectLoaded s blur` started as `false`; `loadEffect
blur` returned `false`, after which `isEffectLoaded` reported `true`, but the
`org_kde_kwin_blur` global never appeared. winit 0.30.13 implements
`window.blur` only through `org_kde_kwin_blur`
(`platform_impl/linux/wayland/types/kwin_blur.rs`), so `PROBE_BLUR=1` is a
no-op on KWin 6.8: the glass panel keeps the engine-side blur only. A native
`ext_background_effect_manager_v1` path is the remaining fix.

**Stacking.** With a maximised Konsole covering the widget's right edge, `Top`
and `Overlay` kept the cyan input rectangles above the window (first cyan pixel
at `x = 1008`, over Konsole's scrollbar), while `Bottom` let Konsole occlude
them (first cyan pixel at `x = 1021`; pixel `(1008,590)` was Konsole white).
Anchor, margin and the exclusive zone still applied in all three layers. The
`Overlay`-against-fullscreen case was exercised on Sway and COSMIC, not
repeated here.

## Compared to the reference bars

- **eww** (`eww-master/docs/src/configuration.md:83-94`) exposes `stacking`
  (`fg`/`bg`/`overlay`/`bottom`), `reserve` (struts + side), `windowtype`
  (normal/dock/toolbar/dialog/desktop), and `focusable`. Its X11 path
  (`display_backend.rs:159-265`) sets keep-above/keep-below, sticky, window
  type and struts. This pass matches the stacking/reserve/window-type-normal-
  or-dock/focusable subset; the other five EWMH window types and eww's
  monitor-relative strut arithmetic are not exposed by `WidgetWindowPolicy`.
- **conky** (`conky-main/doc/config_settings.yaml:521-541`) lists the same
  `above`/`below`/`sticky`/`skip_taskbar`/`skip_pager` hints, and
  `own_window_type` adds `desktop`, `dock`, `panel`, `utility`, `override`.
  Conky also has `own_window_input_from_alpha` (lines 552-586): it rebuilds the
  X11 input region from the frame alpha in 4x4 cells every frame. This pass
  installs widget rectangles, not an alpha mask, so anti-aliased and rounded
  edges remain rectangular; that is the largest input-region gap left.
- **Raven** (`Raven-main/README.md:264-267,584`) blurs and refracts the real
  desktop behind glass, and uses `ext-background-effect` on Wayland. This pass
  keeps glass as an engine-scene material; `PROBE_BLUR` is wired to
  winit, but winit 0.30.13 uses `org_kde_kwin_blur` on Wayland -- which KWin
  6.8.1 no longer advertises -- and its X11 `set_blur` is an empty function
  (`platform_impl/linux/x11/window.rs:1035`). Desktop backdrop blur remains a
  platform/compositor gap; KWin 6.8 exposes
  `ext_background_effect_manager_v1` instead.
- **vello** (`vello-main/CONTRIBUTING.md`) has no window-policy surface; its
  comparison stays in the rendering layer from the earlier widget pass
  (gradients, clips/layers, blend modes, color spaces). This P0 increment does
  not change that coverage.

## Residual gaps

- **Focus policy is post-map.** iced/winit does not expose focusability at
  window creation, so `WM_HINTS.input = False` is installed after the first
  layout/map. On xfwm4 the window can receive initial focus at map; the
  verified claim is that a pointer click does not move X input focus
  (`xdotool getwindowfocus` stays on the control window). Hosts that need zero
  initial focus must set the hint before mapping.
- **Wayland input regions are implemented; window policy needs layer-shell.**
  `bitras-native-window` installs `set_input_region` on winit's surface, and
  hit-testing inside that surface follows it. Click-through *past* an
  xdg_toplevel, stacking, reserve and keyboard interactivity are layer-shell
  properties; an xdg_toplevel cannot be converted after creation, so the
  backend reports them in `limitations`. A widget host on Wayland should own a
  layer surface (`integration/layer-shell`) instead of an iced xdg window.
  Winit's `set_cursor_hittest` is whole-window and iced does not surface it.
  The foreign-display backend shares winit's `wl_display` and roundtrips once
  during registry init; call `apply` on the UI thread, not concurrently with
  winit dispatch. The probe remained responsive under sway and under COSMIC
  (Pop!_OS 26.04 in QEMU), but the queue sharing is the part to keep under
  regression when winit changes. COSMIC treats `Background` layer surfaces as
  non-input targets: a hole click over the desktop is consumed by the session
  instead of reaching a background sink, while a normal xdg window below a
  `Bottom` layer surface does receive it.
- **`wm_ignore` is pre-map.** X11 override-redirect must be decided when the
  window is created; this backend can only install the dock/focus/state half.
  Hosts that need true ignore set `platform_specific.override_redirect` in
  iced's window settings.
- **Rounded corners stay rectangular.** `ShapeInput` is a rectangle list; a
  rounded button still accepts clicks in its corner box. A `shape_mask` bitmap
  would fix that, at the cost of a mask surface per layout.
- **Monitor enumeration, hotplug and DPI changes** remain host inputs. The
  policy consumes `Monitor` values; it does not discover them. Re-apply when
  the host sees a scale or monitor change.
- **Desktop backdrop blur is still compositor territory.** This work does not
  change `Material::Glass` (it blurs the engine scene). `iced::window::Settings
  .blur` is the Wayland `ext-background-effect` hook; X11 has no standard
  equivalent and the setting is a no-op there.
