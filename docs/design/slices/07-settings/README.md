# Slice 7: Settings window

Bead `myr-u70g.8`, run `run_45aaf5c48e1e`. Mr. Knobsworth, Karl's AI agent.

The Settings window and all twelve sections, restyled to `docs/design/mockups/settings-forge-*.png`
on `src/ui/tokens.rs` and `src/ui/kit.rs`. Same actions, data, save semantics and `PaneOutput`.

Every image is the real pane code, headless, on the same fixtures before and after:
`cargo run --example ui_audit -- <dir> --only settings` (the harness now captures every section,
1000×900 pt at 2×). Before = `main` at 20bca36f; after = this branch with `main` at ddf09035
(interactive kit inputs) merged.

| Section | Dark | Light |
|---|---|---|
| King | [before](before/settings-king-dark.png) · [after](settings-king-dark.png) | [before](before/settings-king-light.png) · [after](settings-king-light.png) |
| Envoy | [before](before/settings-envoy-dark.png) · [after](settings-envoy-dark.png) | [before](before/settings-envoy-light.png) · [after](settings-envoy-light.png) |
| MCP servers | [before](before/settings-mcp-servers-dark.png) · [after](settings-mcp-servers-dark.png) | [before](before/settings-mcp-servers-light.png) · [after](settings-mcp-servers-light.png) |
| Lorekeeper | [before](before/settings-lorekeeper-dark.png) · [after](settings-lorekeeper-dark.png) | [before](before/settings-lorekeeper-light.png) · [after](settings-lorekeeper-light.png) |
| Inspector | [before](before/settings-inspector-dark.png) · [after](settings-inspector-dark.png) | [before](before/settings-inspector-light.png) · [after](settings-inspector-light.png) |
| Whip | [before](before/settings-whip-dark.png) · [after](settings-whip-dark.png) | [before](before/settings-whip-light.png) · [after](settings-whip-light.png) |
| Notifications | [before](before/settings-notifications-dark.png) · [after](settings-notifications-dark.png) | [before](before/settings-notifications-light.png) · [after](settings-notifications-light.png) |
| Voice | [before](before/settings-voice-dark.png) · [after](settings-voice-dark.png) | [before](before/settings-voice-light.png) · [after](settings-voice-light.png) |
| Keyboard | [before](before/settings-keyboard-dark.png) · [after](settings-keyboard-dark.png) | [before](before/settings-keyboard-light.png) · [after](settings-keyboard-light.png) |
| Art | [before](before/settings-art-dark.png) · [after](settings-art-dark.png) | [before](before/settings-art-light.png) · [after](settings-art-light.png) |
| Worktrees | [before](before/settings-worktrees-dark.png) · [after](settings-worktrees-dark.png) | [before](before/settings-worktrees-light.png) · [after](settings-worktrees-light.png) |
| General | [before](before/settings-general-dark.png) · [after](settings-general-dark.png) | [before](before/settings-general-light.png) · [after](settings-general-light.png) |

Graphite, after: [Whip dark](settings-whip-graphite-dark.png) ·
[Whip light](settings-whip-graphite-light.png) (`UI_AUDIT_PALETTE=graphite`).

## What changed

- **Window:** no egui title bar. A rounded (14) panel with the popover shadow and border; a close
  icon button in the header; 880×840 by default (clamped to the screen), centred, resizable,
  min 640×420, so Whip no longer clips. It has its own window id, so a size remembered from the
  old 680×460 window doesn't override the new default.
- **Nav:** "Settings", a search field that filters the sections by name, then **Clan** (King, Envoy, MCP servers, Lorekeeper, Inspector, Whip)
  and **App** (Notifications, Voice, Keyboard, Art, Worktrees, General) captions; `kit::row`s
  with Phosphor icons, the selected one in the active fill with an accent icon. A warning dot
  marks MCP servers (an endpoint failed or needs OAuth in the last snapshot), Notifications (last
  delivery failed), Voice (hotkey error or a failed model) and General (socket not listening or
  no playbook).
- **Header:** Display title, a state pill from the applied settings (Whip Off / Dry run / Live;
  Envoy, Lorekeeper and Inspector Dry run / Live; King "Auto mode"; Notifications "Quiet";
  Worktrees "Automatic"), the section's one-line description (today's intro sentence where there
  was one).
- **Content:** live status as a quiet line under the header with its action on the right (Whip
  all stalled now, Run now, Inspect now, Refresh); settings in kit cards of rows: title and help
  on the left, the control right-aligned, inset hairlines between rows; captions between groups;
  explanatory text as small notes under the cards; warnings and errors as callouts. Toggles
  replace checkboxes, segmented controls replace selectable labels and radios for small enums
  (palette, default agent, maintenance agent and mode, Lorekeeper schedule, severity thresholds,
  pixel size, outline); `kit::select` for longer lists (models, effort, hotkey, sounds,
  palette, cleanup interval); `kit::slider` for volume and speed; `kit::field` for names,
  shortcuts, the palette import and custom paths; numeric fields are a fixed-width
  `kit::field` with the unit inside ("900 s"), each valid number applying as it is typed.
- **Footer save bar:** a dot and "Unsaved changes" (or the last save message, errors first) and
  the settings path on the left; Revert (ghost) and Save (primary, ⌘S) on the right, enabled
  while the section's draft differs. ⌘S saves while the window is open. Save keeps each
  section's wording ("Save and restart the King", "Save for new dwarves", "Save Envoy settings",
  "Save for future runs", "Save for future passes", "Save keybindings", "Save name") and its
  semantics; sections that saved at once still do (Art, Worktrees, General except the name,
  King's Auto mode and Speak replies). King's one Save writes the King, then the dwarves; a
  refused King stops there, so its error stays on screen.
- **Audit items fixed:** grey title band and centred title; section-width selection pill;
  checkboxes that read as radios; controls as wide as their values; four control columns in
  Notifications; section title lighter than its subheadings; Whip clipped at the bottom and the
  raw "NeedsInput"; disabled Save/Revert beside a grey path.
- **MCP servers:** each server is a card; endpoint states are `kit::pill`s by tone; "Details" is a
  ghost button instead of a collapsing triangle.
- **Envoy (Orrin Beaconhall's controls):** only the frame and rows changed. The Grid rows are
  setting rows in cards (Agent, Fact-finders, Sources, Asks, Approval policies, policies list,
  Mode); every control is the same widget with the same hover text. The live-mode and Codex
  notes are warning callouts. `source_rows`, `approval_rows` and `auto_reply_checkbox` keep their
  signatures.

## Shared helpers: `src/ui/settings/form.rs`

`card`, `row`, `toggle_row`, `block`, `group`, `note`, `hint`, `callout`, `status_line`, `value`,
`unit_field`, `segmented`, `action`, `agent_picker`, `last_run`. A card gives its rows an
explicit id, so text focus and select state survive a callout appearing above it.

Rows draw each control **once**, placed from its size remembered from the last pass. A new,
wider or taller control asks egui to redo the pass before it shows (`request_discard`, as
egui's `Grid` does); a narrower one lands on the next frame, so dragging a number doesn't redo
every frame. `kit::align_right` measures by running its closure twice, once in an invisible
sizing pass. That doesn't fit a row, which needs the control's size before it wraps the help
text, and the two copies share egui's stable id: salted widgets clash, a disabled copy gives
up text focus, its disabled-hover tooltips can show, and controls that keep state in
`ui.data` (the Codex model picker) measure differently.

## Deliberate differences from the mockup

- **Unit fields** keep the digits left-aligned (`kit::field` has no text alignment); the unit
  sits inside on the right as in the mockup.
- **Voice picker** stays an egui `ComboBox`, with its "Other languages" heading: it lists every
  Kokoro voice, and `kit::select`'s popover doesn't scroll.
- **Model picker** (`king::model_picker`, also the spawn dialog's through
  `spawn_model_picker`) is a `kit::select` without the old "Aliases" and "Model ids" headings,
  which the select has no slot for; aliases come first, then the full ids. The Codex picker
  (`src/ui/codex_model.rs`, not this slice's file) is still a `ComboBox`.
- **Envoy** keeps Orrin Beaconhall's stock controls (combo boxes, drag values, text edits,
  checkboxes) inside the new rows and cards.
- **A row that grew taller stays tall** until Stronghold restarts (e.g. after "Custom…" in a
  model picker is switched back): rows centre their control in the remembered height, so a
  shorter control can't be measured. Cosmetic.
- **The window is 840 tall** (not the mockup's 864) so it fits a 13" screen; Whip's last note
  scrolls. Long sections (Envoy, Keyboard, Notifications) scroll inside the window; the header
  and the save bar stay put.
