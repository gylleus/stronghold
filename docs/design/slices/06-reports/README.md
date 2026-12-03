# Slice 6: Reports window and Clan sidebar

Bead `myr-u70g.7`, run `run_45aaf5c48e1e`. Gisli Tallyroll, Karl's AI agent.

The Reports window (`src/ui/agent_reports.rs`) and the Clan sidebar (`src/ui/sidebar.rs`) now
use the tokens and the kit, following `../../mockups/attention-forge-*.png` and the sidebar in
`../../mockups/shell-forge-*.png`. Everything below comes from the real pane code on the
harness's synthetic data (`cargo run --example ui_audit -- <dir> --only attention|sidebar`),
rendered headless at 2×.

| View | Dark | Light |
|---|---|---|
| Report cards (window body) | [before](../../audit/attention-dark.png) · [after](attention-dark.png) | [before](../../audit/attention-light.png) · [after](attention-light.png) |
| Reports window | [before](../../audit/attention-window-dark.png) · [after](attention-window-dark.png) | [before](../../audit/attention-window-light.png) · [after](attention-window-light.png) |
| Done row, hovered, `···` open | [after](attention-done-menu-dark.png) | [after](attention-done-menu-light.png) |
| Sidebar | [before](../../audit/sidebar-dark.png) · [after](sidebar-dark.png) | [before](../../audit/sidebar-light.png) · [after](sidebar-light.png) |
| Sidebar, filters open | [after](sidebar-filters-dark.png) | [after](sidebar-filters-light.png) |

Graphite, Reports window: [dark](attention-window-graphite-dark.png) ·
[light](attention-window-graphite-light.png) (`UI_AUDIT_PALETTE=graphite`).

## What changed

**Reports window**
- No stock title bar. The header holds "Reports" with a count badge, the sort as a segmented
  control (Priority / Newest / Oldest), a `···` menu and a close button, over a hairline. The
  body scrolls under the fixed header. The window opens at the top right, below the top bar,
  so it no longer covers the top-bar buttons. Its default size is 520×640, up from 480×420.
- The sections and their membership, order and sort are unchanged. They use kit section
  headers: For you to do, Snoozed (folded), Reports (with "Wrap up all (n)"), Waiting to wrap
  (folded) and Expired (folded). The folded sections use a caret instead of egui's triangle.
- **Todo card:** key avatar, the dwarf's name and "repo · age", the summary, then the step in a
  sunken mono well with a copy button. Below that: Done (primary), Run in terminal (secondary,
  with an icon), Snooze 1 h (ghost) and `···` (Copy command/step, Start dwarf, and Dismiss
  when the dwarf is gone).
- **Question and blocker cards:** warning or danger tone avatars replace the bare `?` / `!`.
  The summary is indented under the title. The actions are Answer (questions) or Open dwarf
  (blockers), both selecting the dwarf, then Acknowledge/Dismiss and `···` (Start dwarf).
- **Done rows:** a compact row with a success check, the summary, and "dwarf · age · link" on
  one line. A GitHub PR link reads `repo#N`, any other link is shown as is and cut short last.
  Wrap up and `···` (Acknowledge/Dismiss, Park, Start dwarf) are painted on hover, while the
  menu is open, or when Tab reaches them. They are always laid out, so the keyboard can reach
  them.
- **Envoy cards** keep their content and behaviour (Orrin Beaconhall owns their look). Only
  the frame, header avatar, buttons and hairlines are kit components now.
- Any card can be the focused item (accent outline, scrolled into view once a pass has drawn
  it), not just Envoy items.
- Status text is small tertiary text or a callout, never raw coloured text.

**Clan sidebar**
- **Needs you** comes first. Its rows are compact, with tone avatars, a title and
  "who · age". It reads the app's `NeedsSummary` (Orrin Beaconhall's
  `src/attention/needs.rs`, Envoy group first), the same summary the top bar's pill shows. A
  click returns the item's `NeedsTarget`, and `panes.rs` passes it to the existing
  `open_needs`. "All reports" opens the Reports window. Lists longer than five fold behind
  "N more".
- **Repos:** a caption header with the repo and run counts and a funnel button. Each repo row
  has a caret, a folder icon, the name and a dwarf count; "+" (new dwarf) shows on hover or
  keyboard focus, and the per-state breakdown moved into the row's tooltip. Run rows have a state dot, the
  objective, the task summary and the coordinator's state text. Dwarf rows have a state dot,
  the name and the state text. The selected node's row is tinted.
- **Filters** sit behind the funnel and are closed by default. An accent dot on the funnel
  shows when a filter is active. Every control is kept: the search (`kit::field`), Loose
  terminals, Recently released, Repo checkboxes (the label toggles too), State and Kind chips,
  "n of m shown", Reset and Close shown….
- Run failures show as a danger pill with Show/Hide failures.

**Outside my files (approved by the coordinator):** in `src/app/panes.rs` `sidebar_pane`:
dropped the "Reports & attention" heading and the 260-pt report list (Needs you replaces both),
switched to `sidebar_selected` with the selection and `&self.needs.summary`, and handled the
two new `SidebarResponse` fields. `agent_reports::Panel` gained `open()` and `toggle()` for
the shell slice's palette entry, and `button()` stays until the shell slice removes its caller.

## Follow-ups for the kit (not changed here; `kit.rs` belongs to the kit slice)

- `kit::checkbox` only toggles on its 16 pt box; the sidebar wraps it so the label toggles too
  (`check` in `sidebar.rs`).
- Hover-revealed row actions (`agent_reports::Reveal`, used by done rows and repo rows) and
  the `···` menu entries (`menu_item`, on `kit::row`) are candidates for the kit.

## Deliberate differences from the mockup

- **No All / Needs you / Done tabs and no "Questions and blockers" / "Done" split.** The
  coordinator kept the existing grouping in this slice. Orrin Beaconhall's Envoy slice B
  changes the grouping next.
- **Card titles are the dwarf's name.** A report has a single summary and no separate
  headline, so the summary is the card body instead of a made-up title.
- **Ages keep the shared wording** ("age 4m", plus "active … ago · due in …" for asks) from
  `AskMeta::describe`. The mockup shows a bare "4m".
- **Audience slots are not listed in Needs you.** The needs rule leaves them out, and the hold's
  Audience room shows them.
- **No sort tooltips.** `kit::segmented` returns only the picked index.
- **The Repos section no longer folds as a whole.** Each repo still folds on its own caret.
  Saved per-repo fold state resets once, because the ids changed.
