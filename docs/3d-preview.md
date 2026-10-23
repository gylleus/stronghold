# Walk inside the Stronghold

The Hold pane now has a **2D / 3D preview** switch. **3D preview** starts in first person, inside the tunnels at dwarf height. The court is on level 0; working dwarves occupy rock caverns below, with ore faces, rough outcrops and mining crates. The ladder shaft now leads up to an outdoor surface with grass, trees and mountains as well as down into the hold. Walls and solid props block walking.

![Inside the hold](assets/tests/3d-preview/inside.png)

| Control | Action |
| --- | --- |
| Click inside the Hold | Give walking controls keyboard focus |
| W / A / S / D | Walk forward / left / backward / right |
| Shift while moving | Sprint (7 m/s; walking is 3 m/s) |
| Space | Jump; gravity brings you back down |
| Drag | Look around; the pointer remains available for the app |
| Left / right arrow | Turn without dragging |
| E facing a nearby dwarf | Open that dwarf’s chat; the crosshair shows a Talk prompt |
| E near the ladder, without a Talk prompt | Climb down one floor |
| Q near the ladder | Climb up one floor; from level 0 this goes to the surface |
| Esc | Release walking controls; pause a climb |
| Entrance | Return to the entrance on level 0 |
| Focus selected | Move beside the selected dwarf |
| Click a dwarf | Select it and open the usual conversation/details |
| Shift/Cmd-click | Add to the selection |
| Right-click a dwarf | Existing close, whip, park and wake menu |

The ladder is just behind the entrance. Turn around and walk toward it; the footer shows the ladder controls when close enough. Climbing takes about **1.4 seconds per floor** (previously 3.7), with continuous movement into the shaft, vertically between floors, then onto the landing. The camera faces the ladder during the climb and turns toward the tunnel when you arrive. Click inside again to resume after releasing focus. The surface and bottom floor prevent climbing beyond the shaft. From the surface, use E at the hatch to return underground.

**Orbit** retains the earlier cutaway overview as an optional inspection view; **Walk inside** returns to first person. These are two presentations of the same clan, with different spatial layouts. Switching to 2D preserves its camera and room plan. The selected view and cameras are saved between launches.

The view uses current clan data, filters and Audience assignments. Sidebar/search focus requests and keyboard dwarf cycling work in either view. Movement keys, including Space, are reserved only while first-person Hold controls have focus, so W does not trigger Whip. E opens the existing Conversation pane for a visible dwarf within 3.5 metres in front of you, then releases walking focus. Walls block talking; a Talk prompt takes precedence over ladder descent. Text fields, popups and other panes keep their controls. Reports stay in the existing Reports UI. The Envoy stone, Ledger lectern, treasury chest and token-gold pile open their existing interfaces.

This is a first version: a generated interior, billboard pixel dwarves, live placement and static poses. Character walking animations, directional sprite art, mouse capture, richer lighting, detailed furniture and the 2D view's decorative effects remain future work. The player can jump and sprint on floors, with ceiling collision and gravity, and uses ladders between levels; there is no free flight. Dwarves do not block the player. Work rooms keep their slots while the view is open, even when their groups disappear. The preview draws up to 256 dwarves and indicates when that limit is reached; very large groups can crowd a chamber. Use 2D for box selection, worktree rubble and the full visual dashboard.

To try this branch without changing the installed application:

```sh
cargo run --example farm -- --3d
```

This opens the synthetic clan demo with interactive walking controls. E opens a conversation preview there; in the live app it opens the agent’s actual Conversation pane. For native captures of the entrance, a chamber, the ladder, a lower floor, the surface, a cave, E chat, a jump, and a switch to/from 2D:

```sh
cargo run --example farm -- --3d --shot /tmp/stronghold-walk.png
```

To use it with the live clan, run `just install` **from this worktree**, then reopen Stronghold and select **3D preview** in the Hold. The branch has not been merged into main.

The renderer shares eframe's wgpu device. A paint callback renders into its own depth/color targets; egui composites the color texture, preserving dock clipping and ordinary egui windows. Targets follow pixels-per-point, capped at 4096 pixels on the longer side. Sprite images are cached until appearance/state changes. Walking and climbing request frames while active; an idle view relies on input and the app's live updates. The same cell plan creates tunnel masonry and movement boundaries. Picking tests depth against the visible walls before selecting a dwarf.

Validated on macOS on 2026-10-23: `cargo fmt --check`; `cargo clippy --all-targets` with only the existing `src/ui/theme.rs` warning; `cargo test -- --test-threads=4` (2,112 unit tests and four packaging tests passed, 13 unit tests and one doctest ignored). Tests cover wall/door collision, continuous ladder travel in both directions, stable work-room slots, picking and occlusion, projection at different viewport sizes, atlas invalidation, old saved settings, keyboard cycling and the W/Whip conflict.

Native wgpu captures exercise the actual E key through eframe input, wait for the climb to finish on the lower landing, and switch to/from 2D. Chamber and ladder-entry camera positions are staged by the demo; they are not a recording of manual mouse input. A second capture uses a narrow 600×820 window with 2× egui UI scaling. These checks establish a working native preview, not a frame-rate benchmark or a completed art pass. The initial orbit-version test run had one existing worker-poller timeout; it passed alone and both subsequent full runs passed.

![Ladder between floors](assets/tests/3d-preview/ladder.png)

![Working caverns](assets/tests/3d-preview/cave.png)

![The surface above the hold](assets/tests/3d-preview/surface.png)

Further art and animation work is tracked in `myr-4fcn`; this first-person implementation is `myr-s7nv`.

The movement/surface/cave/chat additions are tracked in `myr-mtij`. The native capture fixture also injects Q to climb to the surface, E to open a nearby dwarf conversation, and Space to jump. Unit coverage includes jumping/landing, head collision, sprint speed, surface round trips and blocked/out-of-range talking.
