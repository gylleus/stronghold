# File activity in the tunnels

## Karl’s selected design: shared tools-and-gold mine carts

### Live activity follow-up (2026-10-30)

Beads `myr-d2mt` and `myr-clsu`: code-mode result arrays and literal JavaScript strings now use the same file normalization as direct tools. Whole read-only shell chains are recognised; mixed commands and opaque JavaScript stay unclassified. A dedicated bounded reader keeps its 250 ms cadence independent of expensive session/usage scans.

Karl requested a stream instead of a single parcel. Three small parcels share each admitted route, repeated until the next tool starts or the turn ends. Parking, removal, hidden-view resume and a 30-second safety timeout clear the stream. Writes still require a successful result. The shared cart and route admission limits remain in place.

Opt-in diagnostics: launch with `RUST_LOG=info,stronghold::activity=trace` to see per-dwarf binding, receipt, admission and draw logs. They contain identities and event kinds, never file contents or command output. The normal logging level leaves them disabled.

### Command completion and diagnosis

A shell command produces a 400 ms ember ring centred on its dwarf, including the surface queue. Non-zero exits use darker red with one short flicker. Both views share the existing particle module and a one-second per-dwarf cooldown; the newest outcome wins. Parked, removed and off-screen dwarves receive no pulse or delayed replay. Reduced motion uses a tiny static tick. The 3D shader now honours effect alpha.

**File cues win:** recognised shell reads/searches produce their cart stream only, even on non-zero exit. Other confirmed shell commands produce only a completion pulse. Tool starts never imply command completion. Explicit exit metadata or the transport's exit header is required for Codex; yielded process/cell handles are followed through matching `write_stdin`/`wait` records. Opaque, dynamic and multi-call JavaScript remains excluded. Nothing evaluates JavaScript or infers commands from stdout.

The installed binary and running window both reported `a15765d`, so the cart implementation was already installed. Claude tool-event hooks were not missing: the implementation reads transcripts directly, with SessionStart hooks only for identity mapping. Those hooks were present in the user settings. Live mappings covered 16 of 18 terminals (10 Claude and 6 Codex); unmatched/ambiguous identities remain excluded. Codex completion arrays were rejected by the old success parser, and common single-quoted code-mode literals/read-only chains were missed. A measured 5.317-second session scan could also stall the old shared polling thread; activity now has its own bounded reader. Normal-motion, non-compact draw traces confirmed that neither reduced motion nor tunnel restriction caused the observed silence.

A frozen one-hour sample ending **2026-10-30 14:21:54 UTC** contained 283 Claude and 553 Codex tool calls. Recognised file calls increased from **11 to 15 Claude (5.3%)** and **15 to 52 Codex (9.4%)**. Another **202 Claude and 166 Codex** calls were confirmed shell invocations eligible for completion tracking: combined classification coverage **76.7% / 39.4%** of all tools, including unrelated MCP tools in the denominator. Codex recognised successful result envelopes increased from **0 to 417**; that is an envelope count, not a write count. Unknown scripts stay unknown. Live Codex read/search and write events were traced through receipt, delivery, admission and drawing across multiple repositories. Live Claude reads now also reach admission and drawing: an open report had kept the working dwarf in the surface queue, where the original tunnel-only admission discarded its events. Surface workers now show small local cargo streams in both views. Live Claude write verification remains outstanding; transcript regression tests cover both providers. The screen lock initially blocked native captures; after unlocking, the final narrow-pane, reduced-motion, surface-cargo and 3D captures succeeded. Deterministic 3D success/failure frames differ only around the target dwarf (pixel bounds 2233,886–2440,1089), confirming that the translucent ring is drawn. Live Claude write verification is tracked separately in `myr-krnh`.

Native screenshots under `artifacts/command-pulses/` use the real renderer and synthetic events, except the explicitly named live Codex captures. `--file-activity command-success|command-failure --activity-age-ms 90` captures a pulse, `--command-surface` moves the target to the queue, and `--cart-3d` uses the tunnel camera. Existing `--reduced-motion` and `--size 600x800` exercise accessibility and narrow panes.

Validation after rebasing onto `8207c98`: `cargo fmt --check` passed; `cargo clippy --all-targets` passed with only the pre-existing `src/ui/theme.rs` warning; `cargo test` passed 2,439 library tests and 4 packaging tests (15 library tests and one doctest ignored).

Pulse frames: [early](../../artifacts/command-pulses/success-early.png), [late](../../artifacts/command-pulses/success-late.png), [failure](../../artifacts/command-pulses/failure.png), [surface](../../artifacts/command-pulses/surface.png), [reduced motion](../../artifacts/command-pulses/reduced.png). Cart streams: [read](../../artifacts/command-pulses/stream.png), [write](../../artifacts/command-pulses/stream-write.png). Additional captures after unlocking: [narrow pulse](../../artifacts/command-pulses/small.png), [stationary write cargo](../../artifacts/command-pulses/stream-reduced.png), [surface cargo](../../artifacts/command-pulses/stream-surface.png), [3D success](../../artifacts/command-pulses/3d-success.png), [3D failure](../../artifacts/command-pulses/3d-failure.png).

### Original cart implementation (limits updated above)

2026-10-30 · implementation bead `myr-jiv0` · Codex `/root`

Karl chose **one mine cart per tunnel**, shared by all its dwarves. The cart contains tools and gold. It represents that tunnel’s working files, including files its workers touch outside their worktree; it is not an inventory or a byte counter. No central file entity is added. Karl subsequently requested recognisable cargo instead of plain energy projectiles, then asked for a local merge.

Reads, greps, globs and lists send tiny **pickaxes, sandwiches and beer mugs** from the cart to a dwarf. Successful writes and edits return **gold bars and diamonds**. These are bounded, repeating visual variants, not representations of file contents. Travel follows a shallow arc for 650 ms and fades during its final 180 ms. Search also sweeps a subdued sage shimmer over the cart. A successful write immediately lights the cart’s cargo with a warm cross glint and a small second sparkle for 800 ms, extendable to 1.2 seconds. A saturated travel queue does not suppress that write cue.

### Layout, motion and cost

The existing mine-cart cutout supplies the 2D body and gold, with two tools protruding from the load. One free bay inside the chamber is chosen around the first row of dwarves. Its maximum bounds are **44×32 logical points**; denser layouts scale it down. When no bay fits, a tiny cart sits on the back wall and uses stationary endpoint cues. Resting rooms and empty tunnels receive no activity cart. No room grows and no dwarf slot, label or click target is added.

Projectiles are **9–15 points** across, with five shared 9×9 pixel patterns. Their shapes and direction distinguish reads from writes as well as colour. Reduced motion replaces travel and arcs with a stationary parcel by the dwarf and a cart accent. There is no shake, rotation, sound or idle animation. Both 3D walk and orbit views share the same limiter and parcel designs. The walk view reuses its existing chamber cart, replacing generic ore with gold and tools. Its effects are depth tested and culled by range, floor and occlusion.

Coalescing is 200 ms per dwarf, prioritising writes. Admission limits are **one travelling route per dwarf per second, two per tunnel per second, six across the hold per second, four live routes globally and one live route per tunnel**. Waiting parcels expire after 750 ms; idle/resumed or removed actors do not replay old travel. Admission is write-first, then oldest-first with stable ID ties. This supersedes the proposal’s suggested round-robin admission. The mailbox and pending actor map each cap at 256 entries. Cart effects request at most a 30 Hz animation cadence; existing unrelated animations may repaint faster.

Each parcel uses at most 81 coloured cells. Each admitted route now carries three parcels: four live routes add at most 972 2D rectangles, or 5,832 3D vertices for their billboards. 3D stationary write glints cap at 32 rooms. The new ingestion path is bounded at **256 KiB per wake, 32 KiB per file per wake, 256 bound files and 256 KiB per JSONL record**. Pathological incomplete records can retain up to 64 MiB across all bindings; normal complete lines are released immediately. These are enforced ceilings, not a claimed benchmark result. No per-file sprites, filesystem contents or filenames reach the renderer.

### Actual activity coverage

`src/file_activity/` incrementally tails **all uniquely mapped active sessions**, independently of which conversation is selected. It runs in a dedicated activity reader thread, never on the UI thread. The worker polls tails every 250 ms; the existing session mapping scan refreshes every three seconds. Expected latency after a bound session appends an event is 0–250 ms plus parsing/UI scheduling, with 200 ms additional coalescing before travel. A new session may wait for the mapping scan; slow provider flushes or a busy worker add latency. There are no per-tool subprocesses, network requests or new Claude hook registrations.

- **Claude Code:** `Read`, `Grep`, `Glob`, list tools, `Edit`, `Write`, `MultiEdit`, `NotebookEdit`; active child transcripts retain their own dwarf identity. Read/search calls produce cues immediately; writes wait for a matching successful `tool_result`.
- **Codex:** rollout `function_call`/`custom_tool_call` records and their outputs; recognised read/search/edit/patch names, simple direct shell reads/searches, and a single literal `tools.exec_command(...)` or `tools.apply_patch(...)` inside code-mode `exec`. Optional `text(await ...)` wrapping is recognised without evaluating JavaScript. Writes require an explicit success marker or zero exit code in the matching result.
- **Limits:** Codex has visual parity for recognised events, **not complete signal parity**. Arbitrary scripts, mixed or unknown shell chains, dynamic/batched code-mode calls, writes through general shell programs, unknown result envelopes and Codex subagents without an existing identity mapping remain unclassified. An outer `exec` call alone does not imply a file operation. Ambiguous Claude/Codex sessions are omitted instead of borrowing another dwarf’s cart. No screen-tail guessing is enabled.

On attachment, truncation, inode replacement or session rebinding, the reader establishes an EOF baseline and ignores history. Partial lines are buffered, oversized lines discarded, duplicate call IDs suppressed and pending writes and command continuations expire after ten minutes. The UI revalidates session binding and terminal incarnation before delivering a cue; expired events are discarded after 1.5 seconds. The historical proposal below describes alternatives considered, not additional implemented adapters.

### Native captures and validation

Before: [large](file-activity-pulses/cart-before-large.png), [small](file-activity-pulses/cart-before-small.png).

After: [read/tool](file-activity-pulses/cart-read-large.png), [read/sandwich](file-activity-pulses/cart-sandwich-large.png), [read/beer](file-activity-pulses/cart-beer-large.png), [write/gold](file-activity-pulses/cart-write-large.png), [write/diamond](file-activity-pulses/cart-diamond-large.png), [small write](file-activity-pulses/cart-write-small.png), [reduced motion](file-activity-pulses/cart-still-small.png), [3D write](file-activity-pulses/cart-write-3d.png).

Captures use the real native `examples/farm.rs` renderer with synthetic clans and events; they are not live-agent telemetry screenshots. Reproduce with `cargo run --example farm -- --workspace-counts 4,3,3 --lorekeeper --rubble-shot --heaps 1 --file-activity read --size 1280x800 --shot /tmp/cart.png`. Use `--parcel-index 1` for the second parcel, `2` for the third, `--file-activity write` for write cargo, `--reduced-motion` for still cues, or `--cart-3d` for the tunnel camera. A 600×800 pane exercises narrow layout. Native captures do not use a browser.

Tests cover history suppression, partial/oversized JSONL, rotation/truncation/rebinding, duplicate calls, failed writes, Codex parsing, ambiguous mappings, terminal replacement, bounded mailbox, child-identity delivery without opening a conversation, grep storms, write priority under saturation, per-room/global admission, expiry, small-pane containment and shared 3D/reduced-motion identity.

Validation after integrating local main’s textured PR celebration: `cargo fmt --check` passed; `cargo clippy --all-targets` passed with only the pre-existing `src/ui/theme.rs` warning; `cargo test` passed **2,414 library tests and 4 packaging tests**, with 14 library tests and one doctest ignored. The final cargo, narrow-pane, reduced-motion and 3D native captures were inspected. Karl’s final instruction was to merge locally; installation/restart is outside this final handoff.

## Original Phase 1 proposal (superseded by Karl’s choice)

2026-10-30 · proposal only · bead `myr-i7zs` · Codex `/root`

**Recommendation: one shared inscribed rock face per tunnel.** Every dwarf in the myrstack tunnel reads from, searches and writes to the same face. A stone tablet rack is the runner-up. A write makes a warm, unmistakable chisel mark and two small glints; a read is a tiny cool pulse. Nothing crosses between tunnels.

**Karl’s decision: Which entity should I build?**

This incorporates Karl’s correction: one object **per tunnel**, not per dwarf. No file-activity feature has been implemented. Only synthetic, static proposal art was added to the examples harness. Installation, restart and local merge remain in Phase 2, after the choice.

## See it in the real hold

These are native egui/wgpu screenshots of `examples/farm.rs` with proposal-only vector art overlaid on the real layout, based on local main `f0dba32`. Each scene contains three tunnels with 4, 3 and 3 dwarves, an archive, Envoy, runestone and the single portal rubble pile. Only myrstack emits an event; the other objects stay quiet. Read and write frames deliberately select different dwarves in myrstack, sharing one object.

| Candidate | Read | Search | Write | Small pane | Reduced motion |
| --- | --- | --- | --- | --- | --- |
| A. Inscribed rock face | [Read](file-activity-pulses/seam-read-large.png) | [Search](file-activity-pulses/seam-search-large.png) | [Write](file-activity-pulses/seam-write-large.png) | [Read](file-activity-pulses/seam-read-small.png), [write](file-activity-pulses/seam-write-small.png) | [Still write](file-activity-pulses/seam-still-small.png) |
| B. Tablet rack | [Read](file-activity-pulses/tablets-read-large.png) | [Search](file-activity-pulses/tablets-search-large.png) | [Write](file-activity-pulses/tablets-write-large.png) | [Read](file-activity-pulses/tablets-read-small.png), [write](file-activity-pulses/tablets-write-small.png) | [Still write](file-activity-pulses/tablets-still-small.png) |

![Shared rock face, visible write](file-activity-pulses/seam-write-large.png)

![Shared tablet rack, visible write](file-activity-pulses/tablets-write-large.png)

The PNGs show proposed peak moments, not working event plumbing or a completed animation. Pane sizes are 1280×800 and 480×360 logical points; the native captures are Retina resolution. The large-pane overlay uses the existing spare space near the tunnel mouth; the dense small-pane captures use a roughly 8×6-point wall inset with stationary cues so no dwarf is covered. A production version must explicitly reserve that bay, handle crowded/wrapped layouts, and use the actual camera transform. The mockup does not establish collision safety, zoom behavior, timing or 3D rendering.

## Activity signals: what exists and what would change

Stronghold already knows the terminal/session identities, tails local conversation files, and draws message traffic. No model calls, file-content indexing or filesystem-wide access monitor are needed. A file modification watcher alone would miss reads and cannot reliably identify the actor.

Measured from source, not a latency benchmark: `ClaudeWorkerConfig` currently scans the clan’s Claude/Codex sessions every **3 seconds**. Its **300 ms** transcript poll serves the watched conversation, not every dwarf. Orca terminal discovery is **2 seconds**; the selected screen is **500 ms**. Thus simply adding a classifier to the current general scan would feel up to three seconds late, plus producer buffering and initial discovery.

| Source | Coverage and attribution | Latency and incremental cost | Assessment |
| --- | --- | --- | --- |
| Claude transcript JSONL | `message.content[].type=tool_use`, name/input/id; pair `tool_result` by id. Main transcripts and separately mapped child transcripts. Existing SessionStart mapping provides exact Orca pane/session matches when installed; heuristic matches need confidence checks. | Current scan up to 3 s. Proposed dirty-file wake or 250 ms active-tail fallback: target 100–500 ms after the record reaches disk, plus up to 200 ms coalescing. Incremental local reads; no process per operation. Writer flush time is unmeasured. | Recommended baseline, reusing existing tail machinery. |
| Claude tool hooks | PreToolUse provides invocation intent; PostToolUse / PostToolUseFailure provide completion. Match Read/Grep/Glob/Edit/Write/MultiEdit/NotebookEdit and recognized Bash file commands. Identify by session id, tool-use id and pane context. | Proposed target 50–250 ms after hook delivery. Adds a process per matching hook, potentially two per call. Cost must be measured before making this the default. | Optional lower-latency adapter if transcript buffering disappoints; current installed hook handles only SessionStart. |
| Codex rollout JSONL | Existing locator maps interactive sessions by worktree/recency; multiple terminals in one worktree are marked ambiguous. `response_item` function/custom calls and outputs preserve `call_id`. | Same current 3 s scan; proposed same active-tail path as Claude. No per-call subprocess or API cost. Rollout flushing can add delay. | Support direct structured file tools and recognized shell calls. Actual coverage is conditional; see parity below. |
| Codex app-server events | `item/started` and `item/completed` expose commandExecution/fileChange items with status and identity. | Stream delivery avoids file polling for sessions whose stream Stronghold/Orca actually owns. New integration work; does not attach to every existing CLI automatically. | Future stronger source, not a prerequisite or a claim that Stronghold already receives it. |
| Rendered screen tail | Any displayed agent, but tool names may be abbreviated, old, wrapped or absent. Attribution is to that screen only. | Existing selected-screen cadence 500 ms; background idle checks are 10 s with a five-screen budget and 20 s idle threshold. Sampling every busy dwarf would add Orca calls. | Last resort on already-received screens only. Low-confidence neutral activity; no confirmed-write spark from text alone. |

Claude’s documented hook payload includes session/tool identity; async command hooks avoid waiting for the observer but still spawn a process. Keep any observer silent, bounded and unable to deny the tool. Read actual events rather than hook stdout. The existing installer would need separate tool-event entries and tests that preserve unrelated settings. [Claude hook reference](https://code.claude.com/docs/en/hooks)

Codex documents command/file-change lifecycle events through app-server. Those are a separate interface from the on-disk rollout schema; do not treat them as interchangeable. A started item can still be declined, so a successful write cue belongs at completion. [Codex app-server reference](https://learn.chatgpt.com/docs/app-server)

### Does Codex get parity?

**Visual parity: yes. Complete observation parity on Karl’s current runtime: not yet.** Both providers feed the same operation enum and renderer. Direct `apply_patch`, read/search/list tools and unambiguous shell operations can use identical visuals.

A read-only sample of all 11 local rollouts dated 2026-10-30 found 630 custom calls named `exec`, six `sleep`, and eight `wait`; it did not expose direct `exec_command` or `apply_patch` calls at that outer level. Only names/field shapes were inspected for this report; no prompts or file contents are copied here. Code-mode `exec` can contain loops, conditionals and nested tool calls. Grepping its JavaScript for `apply_patch` or `rg` would animate code that might never run.

Proposed adapter policy:

- Direct named tools and structured command events are supported first. Recognize namespace-qualified aliases by an explicit allowlist.
- A simple, single literal nested `tools.exec_command({...})` or `tools.apply_patch(...)` wrapper may be supported only with a constrained parser and an identifiable matching result. Never evaluate the JavaScript. Arbitrary `exec`, dynamic arguments, branching, batches without per-call outcomes and opaque scripts stay unknown.
- A read/search tool invocation is activity intent; a **write accent requires a successful result**. Pending, failed, declined or cancelled edits do not change the face or grow the stack. Shell grep exit 1 means no matches, not no search activity.
- Full code-mode parity needs the host’s individual executed-tool events with call identity and outcomes. Investigate that stream in Phase 2; if unavailable, ship clearly documented partial detection rather than pretend a rollout string is an execution trace.
- Suppress dwarf-targeted effects for ambiguous mappings. Codex subagent forks and `codex exec` rollouts are excluded by the current locator; covering them needs explicit parent/child identity, not attribution to the busiest dwarf. Claude children must similarly resolve to their own displayed node, not duplicate the parent’s animation.

### Normalization and delivery

Proposed event: provider, session id, tool call id, dwarf node id, operation (`Read`, `Search`, `List`, `Write`), phase/outcome, observed time, confidence, and optional path scope (`workspace`, `external`, `unknown`). The renderer receives identities and kinds, not paths, source text or command output. A write means the observed tool succeeded, not that the change is committed or semantically correct.

Read → Read and explicit `cat`/`head`/`tail`/read-only `sed` forms. Grep/Glob/`rg`/`grep`/`find`/`fd` → Search; `ls`, `tree`, `rg --files` → List with the same visual family. Edit/Write/MultiEdit/NotebookEdit/`apply_patch` → Write. Shell classification must parse executable and flags: `sed -i` is not a read; a build tool is not automatically a write event; a quoted example containing `rg` is not a search. Unknown commands and arbitrary scripts remain unknown. Explicit file-operation tools from other agents can be registered later.

Keep the 3 s discovery loop; add an independently scheduled active-file lane so a 250 ms activity refresh does not rescan session directories. Reuse a shared per-file tail/dispatcher where practical, instead of independently parsing the same large transcript for every feature. `notify` is already a dependency; watch bound files, coalesce dirty notifications and recover with periodic stats. Keep all reads/parsing off the UI thread.

On first attachment, establish an EOF baseline and do not replay history. Handle partial JSONL lines, truncation, same-size replacement (file identity), resume/compaction and late completion. Deduplicate by `(provider, session, tool_call_id, phase)` across adapters. Hooks and transcript records for one call become one cue. Expire old pending calls; cap their map. Ignore stale observations, and clear decorative queues when hidden or resuming after a pause. Do not send file activity through the global envelope-flight model.

## Four shared tunnel entities

All dimensions below are proposed logical points, not Retina pixels. A shared bay belongs to the current `TunnelKey`, with one entity regardless of dwarf count or wrapped room rows. Current tunnels group by run, otherwise repo: this is a visual workspace representation, not a new attempt to reorganize the clan by physical directory. Two separate run tunnels from the same repo retain separate visual objects. Parked/resting rooms and empty tunnels do not need one.

The surface archive–runestone–temple row, full-width throne room, ladder/access passages and single rubble pile stay available. These candidates occupy tunnel scenery space. No filenames or new permanent labels appear; a hover can say “Files · myrstack”. Existing dwarf click targets take priority.

| Entity | Placement, size and clutter | Read / search / write | Tradeoff |
| --- | --- | --- | --- |
| **A. Inscribed rock face — recommended** | One shallow cut face in the rock near the tunnel mouth, beside the shared work area. Up to **52×42** in a large pane; **18×15** compact. At extreme density use a **6–8×5–6** wall rune instead of enlarging the room. Reuse an existing spare bay when free; otherwise a flush wall inset. | Read: one pale sage fleck goes face → dwarf. Search/list: a narrow sage sweep across the inscription then a fleck. Write: amber fleck returns dwarf → face, a clear diagonal chisel cut lights for 650 ms with two tiny glints. Optional nearby dwarf chisel pose only when it can reach; distant workers do not teleport. | Closest to existing rock/mining art, lowest silhouette noise. Needs a deliberate inscription to distinguish actual file writes from ambient mining. |
| **B. Stone tablet rack** | One shared low rack of three slabs in the same bay. Up to **48×36**, compact **17×13**; dense fallback is a **6–8×5–6** three-line plaque. Fixed footprint: no unbounded pile. | Read: one cool edge glint then a fleck to the dwarf. Search/list: one horizontal scan across slab edges. Write: return fleck, bright amber engraving on the upper slab, two glints; one slab can settle by 1–2 points in normal motion. | Clearest “documents” metaphor. More constructed detail than A, and can resemble the Ledger unless slabs remain plain stone. |
| **C. Shared scribe’s workbench** | One timber/stone bench with a flat slate in a reserved bay, up to **48×28**, compact **18×11**. Dense fallback is the wall-mounted slate alone (**7×4**). Cannot consume a dwarf slot opportunistically without reserving it. | Read: a tiny slate corner glows and sends a fleck. Search/list: a low sweep along the top. Write: short stamp/chisel impact, amber corner flare for 650 ms, two sparks, 1-point tabletop dip. | Most explicit “working on files”; larger floor footprint and more collision/layout work. No extra worker NPC. |
| **D. Small rune forge** | One cold stone forge recessed into the wall; up to **40×32**, compact **15×12**, dense fallback **6×5** anvil rune. No permanent flame or smoke. | Read: cool rune fleck. Search/list: a thin sweep around the anvil edge. Write: a brief warm core, one hammer-shaped impact cue, two sparks, then cold again. | Strongest write affordance, but risks confusion with builds and the existing torch/mining effects. Requires the most restraint. |

Each uses matte stone/wood, the current dark outlines, pixel-aligned geometry and the active palette. Suggested read tint `#91C0B8` at 45–65% opacity; write tint `#F5C668` at 85–100% at impact. Distinction also comes from direction, stroke width, duration and shape, so colour is not the only signal. No sound, screen shake, burst cloud or idle breathing.

### Motion, batching and writes that stay visible

The same policy applies to A–D:

- A route stays clipped to its own chamber. Render only a **2-point head plus at most 8–16 points of tail**, never a persistent connecting beam. Read/search travel entity → dwarf; writes dwarf → entity. Travel 250–650 ms, with speed adjusted to room span; fade the final 180 ms. In wrapped rooms, follow that room’s interior; do not go through another tunnel. No route is drawn when the actor has left its room.
- Coalesce operations for **200 ms per dwarf**. Retain separate pending-write information so reads cannot overwrite a write. Search/list share one cue family; never one pulse per match or per returned filename. A thousand grep matches still represent one operation.
- Admission caps: **1 travelling pulse/s per dwarf, 2/s per tunnel, 6/s for the whole visible hold**, at most **4 travelling pulses alive**, and at most **one route per tunnel at a time**. Use monotonic time, a round-robin queue between tunnels and write priority. Pending reads expire after 750 ms; do not play a backlog after a storm.
- Successful writes always set the tunnel’s pending write latch, even if no travelling slot is available. Show a stationary amber cut/slab mark by the next UI update and hold it **650 ms**, extending on a burst up to **1.2 s** before settling. Coalesce multiple writes into that one clearly visible accent, not multiple sparks. Limit animated impacts to **2/s per tunnel** and the global admission cap. This preserves write visibility under search load without bypassing the travel budget.
- A bounded three-notch “recent work” inscription may accumulate once per admitted write burst, then reset after 30 s idle. It never measures file count, diff size, progress or durable storage. My recommendation is to begin with the transient cut only; permanent growth can falsely imply progress and gradually clutter a busy hold.
- If a file lies outside the worktree, keep the cue local and optionally use a hollow endpoint/notch. This also handles mixed/unknown paths without guessing. Existing explicit Ledger MCP traffic can retain its separate central meaning; no new cross-hold flight for ordinary external files is proposed.

### Small panes, reduced motion and 3D parity

**Small panes:** fit the shared entity to a real scenery reservation, not every dwarf’s slot. Below 16 points of available bay width, use the wall-rune fallback and stationary endpoint accents; suppress travel if actor and entity endpoints cannot be separated by 12 points. Writes remain a brighter, thicker mark for 650 ms. Hide decorative sparks before shrinking dwarves or overlapping name tags. Reuse one anchor for all wrapped rows. Test both empty and 30/100-dwarf fixtures; the ten-dwarf mockups alone do not prove these layouts.

**Reduced motion, every candidate:** no travel, sweep, tool swing, bounce, settling or flying sparks. A read gives a dim stationary corner mark for 350 ms; search/list shows three fixed short ticks for 450 ms; a write shows a thicker amber cut/stamp at the object plus a small stationary mark by its actor for 650 ms. Gentle fade is optional; no repeated flashing. Honour the existing system Reduce Motion path in both views. The `still` screenshots show the proposed write mark and actor accent with stationary glints and no route. In the dense small fixture, normal-motion frames also omit travel to preserve space; the large images show its direction.

**3D, every candidate:** one corresponding prop per room identity in the first-person world and in orbit, driven by the same normalized/coalesced events. A becomes a shallow wall mesh, B three slab cuboids and a rack, C a bench/slate mesh, D a recessed anvil. Reserve it against existing furnishings; keep walking/ladder clearance. Pulses are depth-tested within the room, never HUD arrows or through-wall lasers. A small emissive-looking unlit patch is enough; no dynamic point light, bloom or shadow map. If the actor is occluded or on another floor, show only an in-view object accent or suppress the cue. Switching view must not replay events. The mockups are 2D; 3D appearance and geometry still require Phase 2 validation.

**Performance budget, every candidate (targets, not measured claims):** zero new model/network calls; no directory-wide scan per pulse; zero idle repaint wakeups. Target ≤0.25 ms added CPU render work/frame at 100 visible dwarves, ≤0.5 ms additional 3D GPU time, and ≤2 ms active-tail work per 250 ms slice under ordinary load. Bound pending events to 256, active routes to 4 and dedup identities to 4096 with expiry. Limit parsing per wake to 256 KiB and reschedule fairly; overlong records are skipped safely without retaining unbounded buffers. Under sustained overload drop obsolete reads and collapse writes to one latch per tunnel. Profile memory and oversized logs before choosing exact byte limits. Cache static prop geometry; target ≤100 triangles per 3D prop, ≤16 per pulse, reuse materials. At most 30 Hz while effects are visible and focused; no animation wakeups for hidden/offscreen views. B/C/D add a few more static shapes but use the same effect budget.

## Why the rock face wins

It belongs naturally in a tunnel and has a low-cost wall-inset fallback when the room is crowded. A sage reading fleck remains quieter than existing mail, while the amber carved stroke makes a successful edit visibly different. It can serve four or forty dwarves without multiplying props. The tablet rack is the stronger choice if Karl wants “files/documents” to be legible immediately rather than inferred from the mining metaphor.

## Phase 2 acceptance after Karl chooses

Build the selected shared entity and normalized event path. Add deterministic tests for classification, successful/failed writes, unknown code-mode scripts, identity ambiguity, subagent attribution, partial/truncated/replaced logs, resume baselines, hook/transcript deduplication, and write-priority rate limiting with a fake clock. Include a grep storm with a simultaneous write: the write latch must remain visible and travel limits must hold.

Validate one object per tunnel with several dwarves, wrapped rows, removal/repacking, camera zoom, tiny and large panes, Reduce Motion, first-person/orbit depth and hidden-view resume. Capture before/after screenshots in both views. Benchmark the stated budgets rather than report them as achieved.

Run `cargo fmt --check`, `cargo clippy --all-targets` (no new warnings), and `cargo test`. Commit on this branch; merge locally into main using the repo’s prescribed `--no-ff` workflow; install and restart only after approval and the implementation gates. Then `report_to_karl(kind=done)`. Never message the King.

## Evidence and reproduction

Local source inspected at `f0dba32`:

- `src/claude/hook.rs`, `hooks/stronghold-session-hook.sh`: SessionStart installation and pane/session map, currently no tool-use hook.
- `src/claude/worker.rs`: 3 s session refresh, 300 ms watched history, shared Claude/Codex worker.
- `src/claude/activity.rs`, `usage.rs`, `subagents.rs`: existing building boolean, incremental tails and child transcript traversal. The boolean cannot represent distinct read/search/write events.
- `src/codex/rollouts.rs`, `usage.rs`, `history.rs`: heuristic session mapping, excluded forks/exec sessions, incremental usage and call/result field parsing.
- `src/poller.rs`: terminal/screen/background sample cadences.
- `src/traffic/ledger.rs`, `src/app/traffic.rs`: existing activity-to-animation precedent, freshness and identity handling. Its central envelope path is unsuitable for local file pulses.
- `src/ui/farm/layout.rs`, `rooms.rs`, `surface.rs`, `rubble.rs`: room identity, spare-slot packing, compact surface and portal rubble.
- `src/ui/farm/three_d/`, `docs/3d-preview.md`: separate 3D room/world placement and Reduce Motion behavior.
- `examples/support/file_activity_proposal.rs`: static proposal overlay only. The app never invokes it.

Reproduce one capture after `cargo build --example farm`:

```sh
STRONGHOLD_DATA_DIR=/tmp/file-activity-proposal-data \
  target/debug/examples/farm --workspace-counts 4,3,3 --lorekeeper \
  --rubble-shot --heaps 4 --size 1280x800 \
  --file-proposal seam --proposal-event write \
  --shot /tmp/seam-write-large.png
```

Change `seam` to `tablets`, `write` to `read`, `search` or `still`, and size to `480x360`. Add `--reduced-motion` for the still fixture. No real session activity is consumed by this example.

Phase 1 validation: the example builds and produces native captures; `cargo fmt --check` and `cargo clippy --all-targets` pass with only the existing `src/ui/theme.rs` warning. `cargo test` passed 2,392 unit tests and four packaging tests; 14 unit tests and one doctest were intentionally ignored. No event-plumbing or rate-limiter tests are claimed: that code is still a proposal. Subsequent edits only adjusted static example geometry and were rebuilt and checked with clippy.
