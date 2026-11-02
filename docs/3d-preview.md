# Walk inside the Stronghold

The Hold pane now has a **2D / 3D preview** switch. **3D preview** starts in first person, inside the tunnels at dwarf height. The court is on level 0; working dwarves occupy rock caverns below, with ore faces, rough outcrops and mining crates. The ladder shaft now leads up to an outdoor surface with grass, trees and mountains as well as down into the hold. Walls and solid props block walking.

![Inside the hold](assets/tests/3d-preview/inside.png)

| Control | Action |
| --- | --- |
| Click inside the Hold | Capture the mouse and give walking controls keyboard focus |
| W / A / S / D | Walk forward / left / backward / right |
| Shift while moving | Sprint (7 m/s; walking is 3 m/s) |
| Space | Jump; gravity brings you back down |
| Move the mouse while captured | Look around without dragging or hitting a screen edge |
| Left / right arrow | Turn without dragging |
| E facing a nearby dwarf | Open that dwarf’s chat; the crosshair shows a Talk prompt |
| E near the ladder, without a Talk prompt | Climb down one floor |
| Q near the ladder | Climb up one floor; from level 0 this goes to the surface |
| Esc | Free the mouse and release walking controls; pause a climb |
| Entrance | Return to the entrance on level 0 |
| Focus selected | Move beside the selected dwarf |
| Click while captured | Select the dwarf or object under the crosshair and free the mouse |
| Shift/Cmd-click | Add to the selection |
| Right-click a dwarf | Existing close, whip, park and wake menu |

The ladder is just behind the entrance. Turn around and walk toward it; the footer shows the ladder controls when close enough. Climbing takes about **1.4 seconds per floor** (previously 3.7), with continuous movement into the shaft, vertically between floors, then onto the landing. The camera faces the ladder during the climb and turns toward the tunnel when you arrive. Click inside again to resume after releasing focus. Mouse capture also ends when chat or an object interface opens, the Hold is hidden, a modal takes focus, or the window loses focus. The surface and bottom floor prevent climbing beyond the shaft. From the surface, use E at the hatch to return underground.

**Orbit** retains the earlier cutaway overview as an optional inspection view; **Walk inside** returns to first person. These are two presentations of the same clan, with different spatial layouts. Switching to 2D preserves its camera and room plan. The selected view and cameras are saved between launches.

The view uses current clan data, filters and Audience assignments. Sidebar/search focus requests and keyboard dwarf cycling work in either view. Movement keys, including Space, are reserved only while first-person Hold controls have focus, so W does not trigger Whip. E opens the existing Conversation pane for a visible dwarf within 3.5 metres in front of you, then releases walking focus. Walls block talking; a Talk prompt takes precedence over ladder descent. Text fields, popups and other panes keep their controls. Reports stay in the existing Reports UI. The Envoy stone, Ledger lectern, treasury chest and token-gold pile open their existing interfaces.

This is a first version: a generated interior, billboard pixel dwarves, live placement and billboard poses with separate animated mining tools. Character walking animations, directional sprite art and the remaining 2D decorative effects remain future work. The player can jump and sprint on floors, with ceiling collision and gravity, and uses ladders between levels; there is no free flight. Dwarves do not block the player. Work rooms keep their slots while the view is open, even when their groups disappear. The preview draws up to 256 dwarves and indicates when that limit is reached; very large groups can crowd a chamber. Use 2D for box selection, worktree rubble and the full visual dashboard.

To try this branch without changing the installed application:

```sh
cargo run --example farm -- --3d
```

This opens the synthetic clan demo with interactive walking controls. E opens a conversation preview there; in the live app it opens the agent’s actual Conversation pane. For native captures of the entrance, a chamber, the ladder, a lower floor, the surface, a cave, E chat, a jump, and a switch to/from 2D:

```sh
cargo run --example farm -- --3d --shot /tmp/stronghold-walk.png
```

To use it with the live clan, run `just install` from the main checkout, then reopen Stronghold. Use **2D / 3D preview** at the top of the Hold to switch views. Within 3D, choose **Walk inside / Orbit**. Press **Esc** first if the mouse is captured. Your selected mode is remembered between launches.

The renderer shares eframe's wgpu device. A paint callback renders into its own depth/color targets; egui composites the color texture, preserving dock clipping and ordinary egui windows. Targets follow pixels-per-point, capped at 4096 pixels on the longer side. Sprite images are cached until appearance/state changes. Walking and climbing request frames while active. Visible torch flames and mining effects animate at up to 30 frames per second while the window has focus; hidden views do not request animation frames. Reduce Motion keeps the lighting and torch fixtures still and disables decorative particle/tool animation. The same cell plan creates tunnel masonry and movement boundaries. Picking tests depth against the visible walls before selecting a dwarf.

Validated on macOS on 2026-10-23: `cargo fmt --check`; `cargo clippy --all-targets` with only the existing `src/ui/theme.rs` warning; `cargo test -- --test-threads=4` (2,120 unit tests and four packaging tests passed, 13 unit tests and one doctest ignored). Tests cover wall/door collision, continuous ladder travel in both directions, stable work-room slots, picking and occlusion, projection at different viewport sizes, atlas invalidation, old saved settings, keyboard cycling and the W/Whip conflict.

Native wgpu captures exercise the actual E key through eframe input, wait for the climb to finish on the lower landing, and switch to/from 2D. Chamber and ladder-entry camera positions are staged by the demo; they are not a recording of manual mouse input. A second capture uses a narrow 600×820 window with 2× egui UI scaling. These checks establish a working native preview, not a frame-rate benchmark or a completed art pass. The initial orbit-version test run had one existing worker-poller timeout; it passed alone and subsequent full runs passed.

![Ladder between floors](assets/tests/3d-preview/ladder.png)

![Working caverns](assets/tests/3d-preview/cave.png)

![The surface above the hold](assets/tests/3d-preview/surface.png)

Further art and animation work is tracked in `myr-4fcn`; this first-person implementation is `myr-s7nv`.

The movement/surface/cave/chat additions are tracked in `myr-mtij`. The native capture fixture also injects Q to climb to the surface, E to open a nearby dwarf conversation, and Space to jump. Unit coverage includes jumping/landing, head collision, sprint speed, surface round trips and blocked/out-of-range talking.

The art and mouse capture pass is tracked in `myr-vjod`. Halls now have torch sconces, hanging clan banners, timber supports, brass inlays and furnished chambers. Working caves have ore seams, rails, carts and mining equipment; the surface has a fortified gateway, snow-capped ridges, mixed woodland, meadow flowers and supply props. Torch pools brighten nearby stone while animated flames and embers make their source visible. Working dwarves produce timed tool swings, rock chips and sparks; idle dwarves do not mine.

Mouse look uses eframe's native locked cursor and relative [MouseMoved input](https://docs.rs/egui/0.36.2/egui/enum.Event.html#variant.MouseMoved). Capture is temporary, never saved; Esc restores the pointer. Shift/Cmd-click and right-click remain available with the pointer free. The native capture fixture exercises click-to-capture, relative movement without a held button, and Escape release in addition to walking, jumping, ladders and chat. The cave capture fixes only the 3D effect clock shortly after a mining strike so the chips and sparks can be inspected. Normal-size and 2× UI-scale captures passed; these are injected input checks, not a recording of manual mouse use.

## Parkour above the hold

Choose **3D preview → Raven's scramble** for the varied route, or **Parkour start** for the original Skyhammer ascent. These buttons take you to the outdoor start and reset the current attempt, keeping both best times. Both starts are also reachable on foot: climb Q to the surface; follow the meadow path straight for Skyhammer, or take the right-hand side trail for Raven's Scramble. **Entrance** or **Leave course** ends the attempt and returns to the hold.

**Raven's Scramble** has 96 landings between twelve ridge landmarks. A fixed seed chooses unequal strides, sideways offsets, rises and a different kind of platform from the preceding one. The route switches direction through stepping stones, planks, beams, ledges, narrow ridges and broken masonry. Three plunge jumps descend 7, 9 and 6 metres onto small targets before climbing again. Only landings 32 and 64 are checkpoints; the red flag marks the finish. The original 60-jump **Skyhammer** climb remains available with checkpoints at 20 and 40 and a gold summit flag. Both courses hang beyond the stronghold's mountain rim, above a distant lake and wooded valley.

Use **Shift + WASD** to sprint and **Space** to jump. Release movement to brake in the air. Jump input has a short grace period after leaving an edge and a short buffer before landing. The numbered tops show the route; checkpoints must be reached in order, but skips between them are allowed. Falling below both the last reached landing and its next target returns you to the last checkpoint, facing the next jump. This allows the intentional deep drops. The timer continues through falls. Reaching the finish saves the best time and teleports you to START, facing the first jump. The completed result stays visible until you jump off for another attempt. Each course has its own best time and fall count.

The timer and physics pause when you leave 3D, switch to Orbit, free walking focus, or put the app in the background. The camera, facing, vertical velocity, in-progress ladder climb, room slots, selected course, checkpoint and timer survive 2D/3D switches and normal app restarts. Best times survive restarting or leaving a course. These fields use the existing five-second eframe autosave and save-on-exit; older saved UI state still loads. Saves from the previous course layout relocate an active attempt to its start and retire the old 48-jump Scramble best time; Skyhammer’s best is preserved. Mouse capture and keyboard focus are deliberately reacquired by clicking the world.

All additions use small primitive meshes in the existing renderer and collision world; the seeded route is generated once. No new textures, assets, moving platforms or animation loops are added. Existing underground, dwarf and 2D layouts are unchanged.

Interactive demo:

```sh
cargo run --example farm -- --scramble
cargo run --example farm -- --parkour
```

Native art inspection, with staged start/plunge/mountain/layout viewpoints (not a solved run):

```sh
cargo run --example farm -- --scramble --shot /tmp/scramble.png
```

Validation and screenshots for `myr-jr5u` and `myr-4cxu` are in [the parkour report](assets/tests/parkour/README.md).
