# KanshiUI

KanshiUI is a small desktop GUI for managing display profiles with kanshi on wlroots-based compositors. It provides a visual canvas for arranging screens, a sidebar for per-screen settings, and an "Identify Screens" feature that shows one overlay window per connected output with the display name and connector.

## Screenshot

![KanshiUI screenshot](./screenshot.jpg)

## Features

- Visual canvas showing screen layout
- Sway support
- Hyprland support
- Fullscreen mirroring with `wl-mirror`, aspect-ratio-preserving fit and black bars
- Canvas mirror miniatures show which outputs display each source. Drag a monitor
  into the center of another to mirror it; drag its miniature onto free canvas
  space to stop mirroring, or onto a different source to switch. Apply saves the
  changes; dragging alone does not change the running display configuration.
- Rotation
- Identify overlays
- Conflict-safe applying: prioritizes the edited profile, pins the kanshi service
  to the KanshiUI config, and stops competing kanshi processes owned by the user
- Verifies monitor settings through compositor IPC and warns about differences;
  restores the previous config if the daemon cannot start, or if changes are not
  confirmed within 10 seconds. Verification warnings alone do not undo a layout.
- Licensed under GPLv3 (see LICENSE)

Errors are shown in a centered modal dialog with scrollable details and a copy
button, rather than squeezed into the bottom toolbar.

KanshiUI manages `$XDG_CONFIG_HOME/kanshiui` (default: `~/.config/kanshiui`).
Other kanshi config files are left intact; a backed-up systemd drop-in overrides
the service's config argument. Replaced config contents are backed up alongside
the config. If another autostart keeps respawning kanshi, applying reports an
error instead of silently claiming success. Other display managers and compositor
configurations are not automatically deleted.

Mirroring keeps source and destination outputs separate. `wl-mirror` captures
the selected source and shows it fullscreen on the destination with `--scaling
fit`, including black bars when aspect ratios differ. The source's geometry,
scale and Waybar are not changed. The destination's own bar is covered by the
fullscreen mirror; the source's bar is part of the captured image.
On Sway, if KanshiUI is on an output being turned into a mirror destination,
only its window is moved to the source before opening the mirror. This keeps
confirmation accessible without disabling the destination's fullscreen window.
Startup verifies fullscreen on the mirror window itself, not just its workspace.

Install the optional dependency before applying a mirror profile:

```bash
sudo apt install wl-mirror
```

Missing dependencies are reported before changing the display configuration.
Newly saved profiles contain an `exec` hook invoking the KanshiUI executable in
headless mirror-controller mode. This also works when KanshiUI is closed and when
kanshi reapplies a saved profile after hotplug. Keep the executable at that path,
or re-save the profiles after moving it. Re-save older mirror profiles once to
replace the legacy overlapping-output configuration. Normal saved profiles stop
KanshiUI-managed mirror windows; manually launched wl-mirror windows are not
stopped. Capture requires a compositor supported by wl-mirror.

## Quickstart

Requirements

- Rust 1.89+ and Cargo (for building from source)
- Sway or Hyprland compositor
- kanshi (optional for applying configuration)
- wl-mirror (required only for mirroring)

## Build

```bash
cargo build --release
# resulting binary: target/release/KanshiUI
```

## Run

Start the GUI (dev):

```bash
cargo run --release
```

## Tests

```bash
cargo test
cargo clippy --all-targets -- -D warnings
```

Optional integration tests use separate headless Sway outputs, not the current
desktop. They exercise Kanshi's real config/shell parsing (including `||` in
profile names) and launch a real fullscreen wl-mirror window:

```bash
cargo build --release
KANSHIUI_TEST_BINARY=/absolute/path/to/KanshiUI cargo test -- --ignored
```

These require installed `sway`, `kanshi` and `wl-mirror`. The generated exec hooks
transport shell commands as octal-encoded bytes so scfg parsing cannot consume
shell quoting or interpret profile-name characters as shell operators.
