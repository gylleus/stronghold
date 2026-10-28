# Parkour courses — latest revision: myr-4cxu

2026-10-28 · Codex · branch `gylleus/3d-parkour-mountain`.

**Find the start:** Hold → **3D preview → Raven's scramble**. Or climb Q out of the hold and take the courtyard's right-hand trail. Click the world, then Shift/WASD and Space. Run `just install` in `~/repo/saker/myrstack` and reopen Stronghold to use the local merge.

## Longer route above a mountain lake

- Raven's Scramble doubles from 48 to **96 jumps**, with twelve guided landmarks and different consecutive platform kinds. It has only **two checkpoints**, at 32 and 64.
- Three marked plunge jumps drop **7, 9 and 6 metres** onto small targets. Fall detection waits until below the intended lower landing; missing it returns you to the checkpoint.
- Both courses **teleport back to START on completion**, save the best time and keep the result visible. Departing START begins the next attempt. Skyhammer's checkpoints are now at 20 and 40.
- A hollow mountain shell carries the courtyard down to a distant lake, wooded shore and rocky basin. The scenery uses a few hundred primitive boxes in the existing batched renderer, without textures or additional draw passes. It is excluded from collision/picking and hidden underground. No frame-rate benchmark was performed.
- Saves from the old layout move active runs safely to the new start. The old 48-jump Scramble record is retired because the course changed; Skyhammer's record is kept. Current-layout saves retain exact position, camera, physics and run state as before.

Native wgpu screenshots below are **staged art views, not a solved run**. No full automated climb or subagents were used for this revision, per Karl's follow-up. The actual movement solver checks the three plunge jumps at 30 and 144 Hz; all 96 gaps pass the sprint jump-envelope check and every landing has standing room. Finish/retry, sparse checkpoints, missed drops, old-save migration and a completed-run restart have regression coverage, alongside the existing 2D round-trip tests.

![Seven-metre plunge onto landing 25, lake and trees below](valley-plunge.png)

![The courtyard sits on the mountain rim](valley-valley.png)

![Later switchbacks above the lake](valley-layout.png)

## Validation

Against local main `39ebc04`: `cargo fmt --check` passed; `cargo clippy --all-targets` passed with only the existing `src/ui/theme.rs` warning; `cargo test` passed **2,359 unit tests and four packaging tests** (14 unit tests and one doctest ignored). The native demo was rebuilt and all four staged views captured after the final water-shader change. Screenshots were visually inspected; they are not frame-rate measurements.

---

## Previous revision: myr-jr5u (historical)

The following screenshots and test results describe the earlier 48-jump layout, before the longer route, sparse checkpoints and finish teleport.

2026-10-28 · Codex · branch `gylleus/3d-parkour-mountain`.

**Find the new course:** Hold → **3D preview → Raven's scramble**. Click the world, then Shift/WASD and Space. The **Parkour start** button still selects Skyhammer. After the local merge, run `just install` in `~/repo/saker/myrstack` and reopen Stronghold.

Raven's Scramble adds a fixed seeded route of 48 mixed landings, six ridge landmarks, five checkpoints, switchbacks, drops and an overhead crossing. Consecutive platform kinds differ. Its best time is separate from Skyhammer's. Checkpoints are mandatory in order; individual steps may be skipped. Both courses save the complete camera/movement/checkpoint/timer state through view switches and app restarts.

## New course

These are native wgpu captures of staged viewpoints, not a completed playthrough. Per Karl's follow-up, the new course received jump-envelope and standing-room checks rather than another automated full climb. The seed and course do not change between launches.

![Raven's Scramble start](scramble-start.png)

![Mixed landings and ridge crossing](scramble-ridge.png)

![Guided route through the spires](scramble-layout.png)

## Movement and persistence checks

- Skyhammer's 60 successive jumps pass the real movement/collision solver at 20, 30, 60 and 144 Hz.
- Raven's Scramble's generated rises/gaps stay within the sprint jump arc, and every landing has standing room in the actual collision world.
- Tests cover top/side/underside collisions, ceilings, void falls, late jumps without double jumping, ordered checkpoints, skips within sections, fall recovery, separate best times and restarting attempts.
- A 2D round trip preserves camera and walking state; eframe save/load resumes the identical next airborne step. A separate regression restores a ladder journey whose shaft position would otherwise be rejected as an invalid walking position. Both best times are included in the persistence check.
- Existing gate, meadow, ladder, dwarf interaction and room-position tests remain green.

The native keyboard run reached Skyhammer landing 37 in the revised layout. It deliberately fell once, returned to checkpoint one and switched through 2D at checkpoint three, asserting exact camera and run preservation while 2D was active. The initial layout was also climbed to 60/60 in 54.06 simulation seconds with one deliberate fall; `prototype-summit.png` records that earlier layout and is not evidence of the final route. No subagents were used.

![Checkpoint one during the native run](climb-checkpoint.png)

![Returned from 2D at checkpoint three](climb-returned.png)

The native demo injects keyboard input and adjusts facing; only the initial start is teleported during the playthrough. This is not a recording of manual mouse play and is not a frame-rate benchmark. Course meshes use the existing batched renderer, distance culling and primitive collision boxes; no external assets or moving-platform physics are introduced.

## Final gates

Against local main `fd0b06a`: `cargo fmt --check` passed; `cargo clippy --all-targets` passed with only the existing `src/ui/theme.rs` warning; `cargo test` passed **2,353 unit tests and four packaging tests** (14 unit tests and one doctest ignored). The final native `--scramble --shot` capture was rebuilt after the crossing-clearance fix.
