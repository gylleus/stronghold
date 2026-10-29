# Envoy temple and Ledger archive on the surface

2026-10-29 · myr-aj9k · Codex `/root`

Native egui/wgpu captures of the synthetic farm, with the Lorekeeper present and
Envoy approval pending. Small windows are 480×360; large windows are 1280×800.
The 3D camera is identical before and after, looking toward the new courtyard
buildings beside the entrance. Before captures use local main `ba58e44`, including
its parkour mountain and Raven's scramble. Only the capture harness was added to
that baseline. These images contain synthetic data.

| View | Before | After |
| --- | --- | --- |
| 2D small | [Before](before-2d-small.png) | [After](after-2d-small.png) |
| 2D large | [Before](before-2d-large.png) | [After](after-2d-large.png) |
| 3D small | [Before](before-3d-small-courtyard.png) | [After](after-3d-small-courtyard.png) |
| 3D large | [Before](before-3d-large-courtyard.png) | [After](after-3d-large-courtyard.png) |

The temple retains its receiver, priest, basin, inbox tray and badge. Its walls
also open the Envoy; dwarf selection still takes priority. The archive retains
its count, hover details, Lorekeeper and read/write poses. Both use a shared
surface scale independent of the underground rooms. Scrolls and the Inspector
reach the surface through the public entrance. The former 3D library is now a
common room; both new buildings have open, walkable porticos. The hatch, gateway,
Skyhammer start and Raven's scramble approach remain unobstructed. Orbit uses
matching surface locations and cutaway roofs.

Reproduce after building `cargo build --example farm`:

```sh
target/debug/examples/farm --size 480x360 --lorekeeper --approval --shot /tmp/surface-2d-small.png
target/debug/examples/farm --size 1280x800 --lorekeeper --approval --shot /tmp/surface-2d-large.png
target/debug/examples/farm --surface-shot --size 480x360 --lorekeeper --approval --shot /tmp/surface-3d-small.png
target/debug/examples/farm --surface-shot --size 1280x800 --lorekeeper --approval --shot /tmp/surface-3d-large.png
```

The fixture also emits animation frames, omitted here. On macOS, foreground the
fixture window if capture stalls while another application is active.

Validation covers roof and receiver bounds down to 176×180, pane offsets, up to
100 dwarves, Envoy states, small-pane building/tray/dwarf click priority, existing
hover/zoom/drag/navigation tests, mail routes, Inspector animation, 3D projection
and picking at 320×240 and larger, doorway walking, focus, and course access.
Build gates: `cargo fmt --check`, `cargo clippy --all-targets` (only the pre-existing
`src/ui/theme.rs` warning), `cargo test`.
