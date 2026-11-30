# Slice 8a: dialogs and windows

Bead `myr-u70g.9` (and the `primary_button` switch of `myr-u70g.10`), run `run_45aaf5c48e1e`.
Mr. Knobsworth, Karl's AI agent.

The ⌘K palette, the spawn dialog and the Codex model picker, the close and wrap-up dialogs, the
recovery banner and "Raise the fallen" window, the keyboard shortcuts window, Orca automations,
broadcast, decisions (gates), the update and health menus, Linear issues and the playbook line
are now built on `src/ui/tokens.rs` and `src/ui/kit.rs`. Behaviour, labels, ids, focus and Tab
order are unchanged. Windows share one chrome: a title-less `kit::window_frame`, a
`kit::dialog_header` (title, optional subtitle, close ✕), a `kit::dialog_body` of cards and
rows, and a `kit::action_bar` footer.

Captures come from the real code, headless, at 2×: `examples/ui_audit.rs` (`--only search`,
`dialogs`, `panels`) and `examples/recovery.rs`. Before = the same harness drawing `main`'s code
from before the slice. `panels` is new in this slice.

| View | Dark | Light |
|---|---|---|
| ⌘K palette | [before](before/search-dark.png) · [after](search-dark.png) | [before](before/search-light.png) · [after](search-light.png) |
| ⌘K results | [before](before/search-results-dark.png) · [after](search-results-dark.png) | [before](before/search-results-light.png) · [after](search-results-light.png) |
| New dwarf (spawn) | [before](before/dialog-spawn-dark.png) · [after](dialog-spawn-dark.png) | [before](before/dialog-spawn-light.png) · [after](dialog-spawn-light.png) |
| Close | [before](before/dialog-close-dark.png) · [after](dialog-close-dark.png) | [before](before/dialog-close-light.png) · [after](dialog-close-light.png) |
| Wrap up | [before](before/dialog-wrap-up-dark.png) · [after](dialog-wrap-up-dark.png) | [before](before/dialog-wrap-up-light.png) · [after](dialog-wrap-up-light.png) |
| Keyboard shortcuts | [before](before/dialog-keyboard-dark.png) · [after](dialog-keyboard-dark.png) | [before](before/dialog-keyboard-light.png) · [after](dialog-keyboard-light.png) |
| Orca automations | [before](before/dialog-automations-dark.png) · [after](dialog-automations-dark.png) | [before](before/dialog-automations-light.png) · [after](dialog-automations-light.png) |
| Recovery banner | [before](before/recovery-banner-dark.png) · [after](recovery-banner-dark.png) | [before](before/recovery-banner-light.png) · [after](recovery-banner-light.png) |
| Raise the fallen | [before](before/recovery-dialog-dark.png) · [after](recovery-dialog-dark.png) | [before](before/recovery-dialog-light.png) · [after](recovery-dialog-light.png) |
| Raising | [before](before/recovery-running-dark.png) · [after](recovery-running-dark.png) | [before](before/recovery-running-light.png) · [after](recovery-running-light.png) |
| Raise result | [before](before/recovery-result-dark.png) · [after](recovery-result-dark.png) | [before](before/recovery-result-light.png) · [after](recovery-result-light.png) |
| Broadcast, decisions, Linear, health, update | [before](before/panels-dark.png) · [after](panels-dark.png) | [before](before/panels-light.png) · [after](panels-light.png) |

Graphite, spawn dialog: [dark](dialog-spawn-graphite-dark.png) ·
[light](dialog-spawn-graphite-light.png) (`UI_AUDIT_PALETTE=graphite`).

## What changed

- **⌘K palette:** window frame at 560 pt; a search field with the magnifier icon; captioned
  sections; `kit::row`s with an icon, title, subtitle and kbd shortcut, the ↑↓ cursor drawn as
  the selected row; state dots (live dot while working) and a "hidden by filter" pill on dwarf
  results; a footer of kbd hints. Disabled actions keep their reason as the subtitle.
- **New dwarf:** header "New dwarf"; a "Where" card (mode segmented, coordinator toggle, repo,
  worktree, run and agent pickers on `kit::select_groups` with placeholders, name, base ref,
  task title, suffix toggle) and a "Dwarf" card (label, source link, Linear issue, agent
  segmented, model); the initial prompt as a `kit::text_area` under a section header with the
  "Recent prompt" button; planned commands in a code block; the quota warning as a callout with
  "Use Codex"; job progress with icons and tones. Footer: the hint left, Launch (primary, ⌘↩)
  right. Launch is `kit::button(Kind::Primary)` instead of `widgets::primary_button`.
- **Codex model picker:** `kit::select_groups` (default, listed models, custom) and a
  `kit::field` for a custom id; reasoning effort on `kit::select`.
- **Close:** a 480 pt modal with the header; targets and steps under section headers, commands
  in small mono, warnings and refusals as callouts, "Include coordinators" as a kit checkbox.
  Footer, in reading (and Tab) order: Kill (danger), Close whole tab (danger, default focus),
  Cancel (ghost). The status bar's log menu uses `kit::menu_item` rows.
- **Wrap up:** header; "Done dwarves" with a count; a card per dwarf (Skip pill, step, warning
  callouts, worktree path in mono, note); footer Confirm wrap up / Cancel, in the old Tab
  order. The window itself is
  in `src/app/wrap_up.rs` (coordinator-approved: only its `Window` call changed).
- **Recovery:** the banner is a warning-tinted strip with an icon and small Raise…/Dismiss…
  buttons; the "needs attention" box is a card. "Raise the fallen" has the header with the
  subtitle; each fallen dwarf is a card with a kit checkbox, hints, warning callouts and a
  "Launch and wake text" ghost toggle (caret) over a code block. Footer: Raise N (primary, or
  secondary as "Update the plan"), Confirm (primary), Choose others and Refresh (ghost); the
  dismiss confirmation uses a held danger button. Labels and the `fallen-modal` id are unchanged.
- **Keyboard shortcuts:** header with "Change shortcuts in Settings → Keyboard."; one card of
  rows, the action left and kbd chips right.
- **Orca automations:** header and subtitle; a status row with Refresh; a card per automation
  (Enabled/Disabled pill, Run now), runs with ghost "Open terminal"/"Open worktree".
- **Broadcast:** repo filter on `kit::select`, ghost Select all/none, kit checkboxes, state
  pills, a `kit::text_area` for the message, Send… on `kit::button(Kind::Primary)` (was
  `widgets::primary_button`), the confirmation in a card, results with tone icons.
- **Decisions:** "Decisions for you" section header; a card per gate with secondary option
  buttons, a text area and a primary Resolve; delivery feedback and errors as callouts.
- **Update menu:** kit text and hints, "Not installed from main" caption, primary Restart and
  Install & restart, the build log in a code block.
- **Health menu:** a caption, a row per check (tone dot, name, detail, "Fix:" under the name),
  ghost Check now / Open log.
- **Linear issues:** title with ghost Refresh, a search field, a card per issue (key in mono,
  title as a link, Linear's state colour dot, priority, project), the selected issue outlined in
  the accent; Send to King (ghost) and Start dwarf (secondary) stay inline, in their old order
  (the test and the flow click Start dwarf directly, so no ··· menu).
- **Playbook line:** small text in the tertiary or warning tone; the older-playbook rows in the
  warning tone.
- **Open Reports** gets ⌘⇧R (`KeyCommand::OpenReports`), listed in Settings → Keyboard, the
  shortcuts window and the palette. `src/app.rs` has only its handler branch and match entry.

## Kit additions (end-of-file blocks in `kit.rs`, with tests)

- `align_right` draws its contents once (remembered width, one discard when it grows): fixes
  lost focus in fields, id clashes and tooltips shown during the old sizing pass.
- `select_groups` (headed groups, skips empty ones) with a placeholder; the popup scrolls
  (420 pt) and closes on a click outside or on a pick. `select` delegates to it.
- `Input`: `.align()`, `.suffix()` (unit inside the field), `.icon()` (leading glyph), `.kbd()`
  (trailing chip), `.char_limit()`; the text stays clear of each.
- `checkbox` toggles from its label too (`click_label` test).
- `menu_item` (icon, label, shortcut, danger) and `Reveal` (hover-revealed row actions, kept
  while their menu is open or focus is inside), from slice 6's agent reports.
- `window_frame`, `dialog_header`, `dialog_body`, `action_bar`: the shared window chrome.
  `align_right` returns what its contents return.
- `tabs_except` (disabled tabs), `Button::held` (drawn pressed), `state_tone` (moved from
  sidebar.rs/terminal.rs; subagent.rs now uses it too).
- `state_dot` (the live dot's 10 pt slot, used by the sidebar and the palette), `tint_dot` (a
  dot in any colour, for Linear's state colours) and `DOT`; `dot` draws through `tint_dot`.
- `widgets::hint` (small dim text), shared by the dialogs; `settings::form::hint` re-exports it
  and `form::callout` uses `widgets::callout_text`.
- `test_util::click_label_in_view` (scrolls a label into view, then clicks), promoted from
  Settings' tests; the click helpers share one headless runner.

## Deliberate differences

- `kit::select` options have no per-option hover text, so the model picker's alias notes are in
  the group headings instead.
- The palette no longer dims finished dwarves; the state dot carries it.
- Health checks drop egui's grid for rows; the menu keeps its 360 pt width.

## Not captured headless

The quick-commands palette mode, the Linear "Start dwarf" handoff into spawn and the update
menu while installing need the app's state; their pieces are covered by the panels view and
unit tests.

## Left-overs

- `agent_reports.rs` keeps its local reveal/menu item, and `terminal.rs` its tabs/Button/Input
  workarounds; both can now use the kit versions.
- Sweep B's list not taken here: `widgets::fold` and `widgets::callout_text` into the kit, pick
  chips, a clickable tint pill, a pill-height constant, a variable-height hover row. Chronicle's
  filters can move to `kit::select` now that it scrolls; Gisli's dialog title row can use
  `kit::dialog_header`.
- `widgets::primary_button` remains for `envoy.rs`, `chat.rs` and `message_list.rs`.
- `kit::Reveal`, `tabs_except`, `Input::kbd` and `Input::char_limit` have no callers outside
  the kit's tests yet: they are for agent_reports/sidebar, terminal.rs and the Graveyard and
  agent_reports `char_limit` edits.
- Selects build their option lists every frame, also while closed; a lazy variant would help
  long lists (spawn's worktrees, voices). Spawn's window height and footer hint width are
  still sized by hand (`+ 160`, `- 180`) rather than from the header/footer heights.
