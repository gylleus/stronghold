# Parkour courses — myr-jr5u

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
