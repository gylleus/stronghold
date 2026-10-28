# Native pane windows — myr-s7s9

Evidence collected on 2026-10-28 by Karl's AI agent, Codex (`gylleus/popout-windows-impl`).

Karl explicitly chose to ship without the prepared quiet-desktop batch and to retain the
drag conversion. The coordinator communicated that decision on 2026-10-28. This supersedes
the kickoff's requirement to ship drag-out only after a clean native interaction test.

The implementation uses immediate child viewports on the existing `StrongholdApp`.
The dock and popped panes share the same rendering methods, state, and background poller.
Every pane except legacy Ledger can pop out, while the main dock retains at least one pane.
App-wide shortcuts remain in the main window; child Cmd+Q quits the application.
Dialogs opened by child panes remain in the main window.

## Isolation and method

All app runs used `STRONGHOLD_DATA_DIR=/tmp/myr-s7s9-runtime` and an isolated
`STRONGHOLD_SETTINGS` file. Whip, native notifications, Lorekeeper, and Inspector were
turned off; Envoy was stopped and in dry-run mode. No messages were sent.
The app still reads the live Orca graph, so its workload varies with live agent traffic.

`examples/popout_windows.rs` seeds isolated UI state; it refuses to run without an explicit
data directory. The normal debug Stronghold binary was copied into a temporary app bundle
with a separate bundle identifier. Screenshots use ScreenCaptureKit filtered to that app's
PID and content-sized windows, with AppKit initialized and shadows omitted. All geometry
below is in macOS points. The prepared PID-checked native interaction batch was not run.

## What was and was not verified

The Notifications context menu and its Pop out action were exercised earlier, before the
desktop-use restriction was known. The resulting native window and freed main-window
space were opened and visually inspected. Later checks were passive only.

| Check | Evidence / status |
| --- | --- |
| Notifications menu and native pop-out | [Menu](pop-menu.png), [native Notifications](notifications.png), [main window after pop](main-after-pop.png) |
| Envoy opened from persisted popped state | [Native Envoy](envoy.png); rework capture confirms the panel background fills the unused lower area |
| Persisted non-Retina and Retina positions | Passive native bounds before/after restart, table below |
| Missing-display fallback | Passive native bounds from an unreachable saved position |
| Drag-out with real input, ghost/flicker, dock-in drops | **Not verified**; conversion unit test passes, outside-drop headless probe fails to create a window surface |
| Dock back button click | **Not verified with real input**; layout restoration is unit-tested |
| OS close re-docking | **Not verified with real input** |
| Visible-window idle CPU / repaint comparison | **Not verified**; only the invalid passive control below was measured |
| Popped 3D Hold rendering and input | **Not verified**; passive capture was blank, so it proves neither success nor failure |
| Child text entry, links, context menus, selection, scrolling | **Not verified with real input**; focus routing has egui-output tests |

Blank, stale and redundant screenshots were omitted. Geometry text files remain as the
restart evidence; there is no claimed after-docking screenshot.

Rework 1 (2026-10-28): the child viewport's frame now reserves its full available size,
matching the talk overlay. The replacement Envoy capture was taken passively on the Retina
display at (900, 1520), 500 × 672 outer points, using ScreenCaptureKit filtered to scratch
app PID 79639 and the exact Envoy window title. It was opened and inspected: the content is
visible and the panel background continues to the bottom edge. Two earlier captures on the
primary display were blank and were discarded. No activation, raising, mouse or keyboard
input was used. The dock callback and shared pane-content renderer are unchanged; the size
reservation exists only inside the popped-window callback.
The rework passed fmt, Clippy (only the known theme warning), and the full test suite.
An initial unrelated Codex-home cleanup test failed; its isolated rerun and the subsequent
full run both passed (2,299 library and four integration tests).

## Drag conversion retained with a known limitation

`allowed_in_windows` is enabled except for legacy Ledger and the last docked pane. A new
egui_dock window surface is converted to a native pop-out in the same app pass, using the
root inner origin plus the drop position. The unit test creates a real dock window surface
through `DockState::move_tab`, then checks one-place validity, the native origin, return
snapshot, remembered Notifications placement, and restoration on docking back.

The isolated egui_dock 0.21.1 probe in `drag-probe.txt` moved a tab with an inside-window
drop, but an outside-window drop left both tabs in the main surface, with or without a
`PointerGone` event. `show/mod.rs` requires both drag and hover data to move a tab;
`show/leaf.rs` only records that hover data while the pointer is inside a leaf. The conversion
does not fix that upstream outside-release limitation. Native behavior and absence of
ghosts/flicker are unproven; retaining this change is Karl's explicit acceptance of that risk.

## Restart and missing-display geometry

| Fixture | Before restart | After restart | Inner size |
| --- | --- | --- | --- |
| Notifications, non-Retina | (20, 120) | (20, 120) | 360 × 640 |
| Envoy, non-Retina | (2000, 120) | (2000, 120) | 500 × 640 |
| Envoy, Retina | (900, 1520) | (900, 1520) | 500 × 640 |
| Envoy, unreachable saved origin | (10000, -10000) | fallback (680, 215) | 500 × 640 |

See `popped-geometry.txt`, `reopened-geometry.txt`, `retina-geometry.txt`,
`retina-reopened-geometry.txt`, and `fallback-geometry.txt`. Native title bars add 32 points
to the reported outer height. The fallback is 40 points from the main window's outer origin
(640, 175). Connected screens were a 2560 × 1440 non-Retina primary, a Retina screen below it,
and a portrait non-Retina screen to its left.

A backend detail matters here: egui-winit 0.36.2 `create_window` reapplies its viewport
builder after creation, and that path calls `set_outer_position`. Adding a title-bar inset
to `ViewportBuilder::with_position` caused a measured 32-point drift, so the saved outer
origin is passed directly. The inset is used only when clamping frame size to the display.

## Passive measurement limitations

The first 60-second pair (`popped-cpu.json`, `docked-cpu.json`, corresponding frame logs)
ran while the desktop was in use. Occlusion left some screenshots blank or stale and drove
root drawn FPS to zero in the popped run. These samples are retained as failed controls;
they do not demonstrate idle performance or 3D rendering. The visible comparison was
explicitly skipped, not passed.

| Invalid passive control | Duration | Mean CPU | Median CPU | Range |
| --- | --- | --- | --- | --- |
| Docked | 60.2 s | 21.1% | 17.3% | 1.0–62.1% |
| Notifications + Envoy popped | 60.1 s | 22.2% | 7.75% | 0.6–96.4% |

FrameStats reports ending inside those sample windows: docked mean 14.0 FPS, median 6.8,
range 0–84.3; popped 0.0 FPS throughout. Docked results include a startup spinner tail and
then declining visibility. Top docked causes were `app.rs:1548`, daylight, spinner, traffic,
and Farm animation; popped causes were `app.rs:1548`, traffic, and `app.rs:1625`. These
unequal visibility/workload conditions prevent an idle-overhead conclusion. No new periodic
repaint source or poller was added; this is a code observation, not a successful measurement.

## Automated validation

`cargo fmt --check` passed. `cargo clippy --all-targets` reported only the known pre-existing
`src/ui/theme.rs` warning. `cargo test`: 2,299 library tests and four integration tests passed;
14 library tests and one doctest were ignored.

Coverage includes one-place invariants, fixed panes in native windows, last-pane guards,
conditional layout restoration, Notifications side/width behavior, explicit-open focus,
selection focus versus background navigation, persistence with and without popped panes,
missing monitors, mixed display positions, zoom scaling, and mouse-capture release to the
viewport that acquired it. Three fresh-context Opus reviews approved the core diff, followed
by an approved deletion-only simplification pass. The final drag conversion was retained
under Karl's instruction and covered by the added unit test, without a fresh review cycle.
