# Compact surface runestone row

2026-10-30 · myr-4y7f · Codex `/root`

Native egui/wgpu captures of the synthetic farm with a Lorekeeper, two pending
Envoy items, and the Envoy needs-input highlight. Before uses local main
`b9c0ef5`; after uses the same fixture and camera. Window sizes are logical points;
the PNGs are captured at 2× display scale.

| View | Size | Before | After |
| --- | --- | --- | --- |
| 2D | 480×360 | [Before](before-small.png) | [After](after-small.png) |
| 2D | 1280×800 | [Before](before-large.png) | [After](after-large.png) |
| 3D courtyard | 480×360 | [Before](before-3d-small.png) | [After](after-3d-small.png) |
| 3D courtyard | 1280×800 | [Before](before-3d-large.png) | [After](after-3d-large.png) |

The archive, receiver stone and temple now share a ground line, in that order.
The surface building reservation falls from 106 to 64 texels (40% shorter).
In the small capture this reclaims 42 logical pixels above the throne room, and
the tunnel fitter uses the freed space for larger rooms. The wider row scales
all three items together when width is scarce; the stone's orbit and both roof
overhangs have separate space. Landing crowds can still require a taller strip.

The existing receiver health, receipt effects, mail route, temple tray badge,
Ledger count and Envoy needs-input highlight remain. The stone now opens the
Envoy inbox with the same health/pending-count tooltip as the temple and tray.
Dwarf selection keeps priority. In 3D the courtyard stone is between the
buildings and still picks the Envoy; orbit also renders it at the shared layout
position.

Reproduce after `cargo build --example farm`:

```sh
target/debug/examples/farm --size 480x360 --lorekeeper --approval --shot /tmp/compact-small.png
target/debug/examples/farm --size 1280x800 --lorekeeper --approval --shot /tmp/compact-large.png
target/debug/examples/farm --surface-shot --size 480x360 --lorekeeper --approval --shot /tmp/compact-3d-small.png
target/debug/examples/farm --surface-shot --size 1280x800 --lorekeeper --approval --shot /tmp/compact-3d-large.png
```

The fixture emits additional animation frames; only settled comparisons are kept.

Regression coverage: common ground line, roof/orbit separation, pane bounds with
0–100 dwarves in idle/working/needs-input states, distinct archive/stone/temple/
tray/dwarf clicks down to 176×180, reduced surface and gallery height, normal and
zoomed stone tooltip/click behavior, plus 3D projection and picking at 320×240
and larger. Existing mail-route, badge, hover, navigation and walking tests run
with the full suite.

Validation: `cargo fmt --check`, `cargo clippy --all-targets` (only the existing
`src/ui/theme.rs` warning), and `cargo test` passed: 2,392 unit tests and four
packaging tests; 14 unit tests and one doctest intentionally ignored.
