# Slice 8b: panels and lists

Bead `myr-u70g.12`, run `run_45aaf5c48e1e`. Gisli Tallyroll, Karl's AI agent.

The whip log, whip-now, the Review Bench and the dwarf header's PR links, the Ledger, the
Chronicle and the "while you were away" card, the quota chips and the subagent view are now
built on `src/ui/tokens.rs` and `src/ui/kit.rs`. Behaviour, labels, keyboard handling and data
are unchanged. The carry-overs are also done: dwarf names in the dwarf pane's Chat tab and the
dead-code removals. The token spend/treasury, the Graveyard, the worktrees and the worktree card
moved to slice 8c (Ottar Runecard) partway through.

Captures come from the real pane code, headless, at 2×, using `examples/ui_audit.rs` fixtures.
This slice adds the `whip-log`, `reviews` and `chronicle` views. Before = this branch's harness
drawing `main`'s panel code.

| View | Dark | Light |
|---|---|---|
| Whip log | [before](before/whip-log-dark.png) · [after](whip-log-dark.png) | [before](before/whip-log-light.png) · [after](whip-log-light.png) |
| Review Bench | [before](before/reviews-dark.png) · [after](reviews-dark.png) | [before](before/reviews-light.png) · [after](reviews-light.png) |
| Chronicle | [before](before/chronicle-dark.png) · [after](chronicle-dark.png) | [before](before/chronicle-light.png) · [after](chronicle-light.png) |
| Dwarf pane, Chat tab (speaker name) | [before](../05-dwarf-pane/terminal-output-dark.png) · [after](terminal-output-dark.png) | [before](../05-dwarf-pane/terminal-output-light.png) · [after](terminal-output-light.png) |

Graphite, Review Bench: [dark](reviews-graphite-dark.png) · [light](reviews-graphite-light.png)
(`UI_AUDIT_PALETTE=graphite`).

## What changed

- **Whip log:**
  - The section header is the kit's caret and label instead of egui's triangle. The title, id
    and default (open) are the same.
  - The status line is small secondary text.
  - Filters are wrapping kit chips: bordered when picked, ghost otherwise. A segmented control
    would widen the narrow sidebar.
  - Rows lose the boxed group frame and get a hover fill.
  - Action badges are tone pills: Nudge info, Escalate and Failed danger, Needs input warning,
    Manual accent, Dry run neutral.
- **Whip-now:**
  - The confirmation has no grey title band. It has a Title header with a close icon, a
    primary "Whip N" and a ghost Cancel.
  - Warnings are in the warning tone.
  - The toast sits on the popover surface, with a warning icon for errors.
  - "Whip all stalled now" is a small secondary button.
- **Review Bench:**
  - Sections use the same kit-styled collapsing header, keeping their titles and defaults.
  - Each PR is a card.
  - Status chips are tone pills: CI, Ankra, marker, pushed since review, decision, agent gone,
    GitHub error, age.
  - The state dot is `kit::dot`. The title is an accent link.
  - Actions are small kit buttons: Open secondary, the rest ghost.
  - The GitHub-unavailable note is a warning pill.
- **Dwarf header PR links (`review.rs`):**
  - The links are chips in the PR colour's tint, clickable, with hover and focus.
  - The width check that sends extra PRs to the "+N PRs" menu now measures the same galley it
    draws. It used to measure in the Button font while drawing Small.
  - The menu sits on the popover surface.
- **Ledger:**
  - Display header with "Linear issues", the key hint and a close icon (Esc unchanged),
    followed by a hairline.
  - `kit::field` search; it keeps the `ledger-query` id and focus.
  - "Search by" mode chips (kit buttons, reachable from the keyboard) that search again only
    when the mode actually changes.
  - Results are `kit::row`s with title and meta, the selection follows the ↑↓ cursor, and each
    keeps its accessibility info. The snippet, with its clickable paths, sits under the row.
  - Errors are callouts, the server fallback a warning pill with its hover, and the maintenance
    section is restyled.
  - "Ledger maintenance" and "Last report details" keep their titles, so
    `examples/ledger_report.rs` still finds them.
- **Chronicle:**
  - Title and subtitle, day captions, and event kinds as tone pills (merged and finished
    success, run failure danger, report info, summoned and raised accent).
  - Meta is in tertiary text, "Read report" a ghost button, and the incomplete-history note a
    callout.
  - The away card is a kit card with a ghost Dismiss.
- **Quota chips and subagent view:** tone text in place of `warn_fg`/`error_fg`, `kit::dot` by
  state tone, a tertiary label column, a hairline.
- **Dwarf names (carry-over):**
  - `src/app.rs` passes `chat::node_names(snapshot)` into the dwarf pane, and the Chat tab
    draws through `chat::transcript_conversation_with_names`, so `term:…` references read as
    dwarf names.
  - The speaker line uses the same name (`names(&node.id)`), read each time the pane is drawn.
  - The subagent view takes the same `names`, so its transcript shows names too.
  - `PanelInput.is_node` became `names`. Its constructors in tests and examples changed
    mechanically.
  - Test: `terminal::tests::chat_tab_names_node_references`.
- **Dead code removed (myr-u70g.10 and the shell merge):**
  - `widgets::orca_button`.
  - `agent_reports::Panel::button`. `open()` and `toggle()` stay; `examples/wrap_up.rs` toggles
    instead.
  - `reviews::review_badge` (with one line of `examples/reviews_shot.rs`).
  - The unused `state_pop::Cue::color`.
  - `widgets::primary_button` stays until its callers move: sweep A (broadcast, spawn), the chat
    slice (chat, message list) and Orrin Beaconhall's `envoy.rs`.

## Deliberate differences and follow-ups

- **Chronicle filters stay egui ComboBoxes:** `kit::select`'s popup doesn't scroll, and the
  dwarves list can be long.
- **Kit candidates (for Mr. Knobsworth):**
  - From this slice: `widgets::fold` (a kit-styled collapsing header), `widgets::callout_text`, the
    pick-chip pattern (bordered when picked), a clickable tint pill (the PR chip), a pill-height
    constant, a hover-fill row of variable height and a dialog title-and-close row.
  - From slice 6: the checkbox label click, hover-reveal and menu item.
- **Chronicle list:** it still lays out every event each frame; a windowed or cached list would
  help long histories. This predates the slice.
- **`state_pop`'s pops** are painted by the hold in `world::GOLD`, part of the art, so nothing
  changed there except the dead colour table.
- **`history.rs`, `columns.rs` and `envelope.rs`** draw nothing of their own after the shell
  merge.
