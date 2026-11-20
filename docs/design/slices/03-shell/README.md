# Slice 3: the shell (top bar, status bar, dock tabs)

Bead `myr-u70g.4`, Captain Lintel. The main window's chrome as approved in
`docs/design/mockups/shell-forge-{dark,light}.png` and the README's "The top bar" mapping.

## Before and after

| | Image |
|---|---|
| Before (real window, the only capture of today's shell) | [`docs/assets/tests/popout-windows/main-after-pop.png`](../../../assets/tests/popout-windows/main-after-pop.png) |
| After, Forge dark | [shell-dark.png](shell-dark.png) |
| After, Forge light | [shell-light.png](shell-light.png) |
| After, Graphite dark | [shell-graphite-dark.png](shell-graphite-dark.png) |
| After, Graphite light | [shell-graphite-light.png](shell-graphite-light.png) |

The audit could not capture the shell, because the top bar was drawn by private
`StrongholdApp` methods. Now both bars come from pure functions that take plain data and
return what was clicked: `src/ui/top_bar.rs` and `src/ui/status_bar.rs`. `ui_audit` gets a
`shell` view (1728×1080, the window width the default dock was sized for). It draws both
bars from fixtures, the dock in its default arrangement with the real style and
`TabChrome`, and the real Clan, Hold and King panes on the audit's synthetic clan. The Clan
and King pane contents belong to other slices and appear as they are on `main` today.

## What changed

- **One 48 pt top bar** replaces the four wrapping rows of stock buttons:
  - Left: the crown avatar and "Stronghold", back and forward as small icon buttons, and a
    Hold / Files switch.
  - Centre: a search field that opens the ⌘K palette.
  - Right, in reading order: Orrin's needs-you pill, the Claude and Codex meters, Broadcast,
    Whip, Notifications (with an unread badge, crossed out when quiet), Settings, and the King.
- **Right-cluster layout:** the right cluster is laid out right to left in a single pass, so
  each item is drawn once a frame. The pill must be drawn once a frame, and must be a real
  allocation there, because `needs_pill::anchor` positions the approve panel under it.
- **Narrow windows:** the meters drop out when they don't fit beside a 160 pt search field.
  Below that width the field becomes an icon button.
- **A 26 pt status bar:**
  - Left: working and idle counts (hover: every state and the terminal count), "Updated
    5s ago" (warning or danger tone when stale or failing; click refreshes), the first Orca
    error when there is one, the worktrees and their size (the census and Clear… menu), and
    "Whip: dry run" (click opens whip settings).
  - Right: "Closed (n)" and "N to review" when there are any, then the health item ("2
    issues", or "Healthy", with the checks menu) and the update item ("1 merge not
    installed", with the Restart / Install & restart menu).
- **Dock tabs** take their style from the tokens (`ui::dock::style`):
  - underline tabs on the pane surface, text / text_secondary / text_tertiary;
  - one `border_subtle` hairline under the tab bar and between panes, with no frames or
    rounding around panes and no tab-bar scrollbar.
  - `ui::dock::TabChrome` adds what egui_dock can't style, after the dock is drawn: the 2 pt
    accent underline under each group's front tab, a close cross in the gap after a hovered
    closeable tab (egui_dock's own close buttons stay off, so tabs space evenly), and a
    `···` icon button in room kept at the tab bar's right end.
  - The `···` button opens the front pane's menu: Hold:
    Fit hold, Toggle resting area, Refresh. Clan: New dwarf…, Clear filters, Open Reports,
    Open Graveyard. King: Status report, Orca automations, Open Chronicle. A dwarf's
    conversation: Open in Orca, Close. Envoy: Start / Stop Envoy. Every pane: Pop out to
    window, Reset panes. Right-click keeps Pop out and gains Close; middle-click closes.
- **The Envoy tab sits beside the Clan.** It is in the default layout, and saved layouts
  without it gain it once on load. It is no longer closeable. Its header carries Start /
  Stop Envoy and a status pill above Orrin's pane, with the error label when there is one.
- **Orrin's pill draws `kit::needs_pill`.** The coordinator and Orrin agreed to restyle the
  body of `src/ui/needs_pill.rs`; its signature, `anchor()` and its allocation are
  unchanged. Two tests in `src/ui/needs_pill/tests.rs` were updated to the kit look:
  - `the_pill_reads_nothing_one_many_and_urgent`: the zero state is now "Nothing needs
    you", with its icon drawn separately.
  - `the_urgent_pill_is_danger_and_the_waiting_pill_warning`: asserts the drawn fill is the
    solid Warning / Danger tone, not its tint.

  A new test, `the_pill_allocation_is_pinned`, pins the allocation at 26 pt high and the
  label width plus 34 pt. That is 2 pt lower than the old 28 pt pill.

## Narrow widths (bead myr-u70g.14)

At narrow widths the bar used to overlap itself: at 390 px the pill covered the title and
Hold/Files ran into the icon buttons. Now `top_bar` measures both clusters in an invisible
sizing pass and folds one step at a time until they leave the search its room:

1. The search field shrinks, then becomes an icon button that still opens ⌘K. It is a field
   again at any step where its gap is at least 160 pt.
2. The quota meters become one hourglass icon. It shows a dot in the worst tone, and its
   tooltip lists every meter.
3. "Stronghold" drops; the crown stays.
4. Hold / Files show icons only.
5. Broadcast, Whip and Settings move into a `···` menu.
6. Back / Forward, the quota lines, Hold / Files, the King's label and the search join that
   menu in turn, in that order.

The needs-you pill, Notifications and the King toggle never fold. The pill stays a real
allocation at the row end, so `needs_pill::anchor` stays valid; the sizing pass measures a
stand-in `kit::needs_pill`, because the real one keeps state.

`top_bar::tests::no_widgets_overlap_and_the_pill_shows_at_any_width` checks 390, 640, 900 and
1440 pt, with a waiting pill and with an urgent one. At each width no two enabled widget
rects overlap, apart from containers holding their children, and the pill lies fully inside
the bar. Forcing the bar never to fold turns that test red.

| Width | Dark | Light |
|---|---|---|
| 390 | [dark](narrow/top-bar-390-dark.png) | [light](narrow/top-bar-390-light.png) |
| 390, `···` open | [dark](narrow/top-bar-390-menu-dark.png) | [light](narrow/top-bar-390-menu-light.png) |
| 640 | [dark](narrow/top-bar-640-dark.png) | [light](narrow/top-bar-640-light.png) |
| 900 | [dark](narrow/top-bar-900-dark.png) | [light](narrow/top-bar-900-light.png) |
| 1440 | [dark](narrow/top-bar-1440-dark.png) | [light](narrow/top-bar-1440-light.png) |

Regenerate with `cargo run --example ui_audit -- docs/design/slices/03-shell/narrow --only top-bar`.

**The status bar (bead myr-u70g.16)** folds the same way: it measures both rows in a sizing
pass and folds one step at a time into a `···` menu at the end of the left row:

1. Whip mode, then the worktrees, then "Updated …" while the data is fresh.
2. "Closed (n)" when every close succeeded, then "Healthy", then reviews with nothing
   needing a look.
3. The Orca error shortens to "Orca error"; its hover keeps every message.
4. The counts lose their words ("● 6 ● 4").
5. Stale data, failed closes and reviews needing a look join the `···`.
6. The update item shortens to "Update".

Items with menus open them as submenus from the `···`. The clan counts, the Orca error, the
update and the health issues never fold. The bar now draws every item's menu itself, through
a callback the app passes in. `status_bar::tests::no_widgets_overlap_at_any_width` checks
390, 640, 900 and 1440 pt with a typical bar and a crowded one (stale data, a long Orca
error, a failed close). Forcing the bar never to fold turns it red.

| Width | Dark | Light |
|---|---|---|
| 390 | [dark](narrow/status-bar-390-dark.png) | [light](narrow/status-bar-390-light.png) |
| 390, `···` open | [dark](narrow/status-bar-390-menu-dark.png) | [light](narrow/status-bar-390-menu-light.png) |
| 640 | [dark](narrow/status-bar-640-dark.png) | [light](narrow/status-bar-640-light.png) |
| 900 | [dark](narrow/status-bar-900-dark.png) | [light](narrow/status-bar-900-light.png) |
| 1440 | [dark](narrow/status-bar-1440-dark.png) | [light](narrow/status-bar-1440-light.png) |

Regenerate with `cargo run --example ui_audit -- docs/design/slices/03-shell/narrow --only status-bar`.

## Every control that left the top bar

| Today | New home |
|---|---|
| Stronghold title, ← → | Top bar, left |
| Files toggle | Top bar, left: Hold / Files switch; palette "Switch to Hold/Files" (⌘⇧H / ⌘⇧F) |
| Fit | Hold `···` menu; palette "Fit hold" (F) |
| 18 terminals | Status bar: hover on the working/idle counts |
| 55 worktrees · 101 GB (menu) | Status bar item with the same menu |
| Automations | King `···` menu; palette "Orca automations" |
| updated 5s ago | Status bar "Updated 5s ago" |
| Refresh | Click "Updated…" in the status bar; Hold `···` menu; new palette "Refresh clan now" |
| Broadcast… | Top bar megaphone; palette "Broadcast…" |
| ⚙ | Top bar gear; palette "Settings" (⌘,) |
| Whip… + OFF/DRY RUN/LIVE | Top bar lightning (whip settings); mode in the status bar |
| Bell + count | Top bar bell with a count badge |
| For Karl to do (N), Reports (N) | Needs-you pill and its panel; the sidebar's Needs you section and its "All reports"; Clan `···` menu and new palette "Open Reports" (the Reports window) |
| Envoy inbox (N) | Needs-you pill (its popover ends with "Open Envoy pane"); Envoy tab; new palette "Open Envoy pane" |
| Start Envoy · stopped · dry run (+ error) | Envoy tab header; new palette "Start Envoy" / "Stop Envoy" |
| King | Top bar right: opens his chat, or hides it when shown (⌘J) |
| Status report | King `···` menu; palette "Status report" |
| Chronicle | Chronicle dock tab; King `···` menu; new palette "Open Chronicle" |
| Review N · M | Status bar "N to review · M need a look" (opens Reviews); palette "Review queue" |
| ● 2 issues (health menu) | Status bar health item with the same menu |
| 1 merge not installed (menu) | Status bar update item with the same menu |
| Closed (n) (menu) | Status bar "Closed (n)" with the same menu |
| Orca error label | Status bar, left (danger dot, hover lists all) |
| Claude / Codex quota text | Top bar meters; hover lists every window, stale resets and fetch errors |

## Deliberate differences from the mockup

- **Hold / Files switch in the top bar.** The Files view postdates the mockup. It replaces
  the whole dock, so it needs a visible way back.
- **The default dock keeps four columns:** Clan|Envoy, Hold, Details|Reviews|Chronicle,
  King. The mockup folds Files/Reviews into the Hold column and Details/Chronicle into the
  King column. Saved layouts are the user's own, so re-arranging the default was left out of
  this slice.
- **The King button has no pressed look** while his chat is shown. The kit has no
  toggle-button state.
- **Status bar extras:** "Healthy" when every check passes. The error, review and closed
  items appear only when there is something to show.
- **Tab spacing:** tabs are 26 pt apart (text to text), and the close cross sits in that gap.

## Left for the sweep or other owners

- **Unused, in other slices' files (dead, no warning under `#![allow(dead_code)]`):**
  - `SettingsPane::{gear_button, button}` and `settings::whip::mode_badge` (settings slice)
  - `ui::notifications::bell_button` (Orrin)
  - `agent_reports::Panel::button` (Gisli)
  - `ui::reviews::review_badge`, still used by its own tests and `examples/reviews_shot.rs`
- **Duplicated start/stop code:** the palette's Start / Stop Envoy repeats about ten lines
  of `envoy_quick_actions`' start/stop (`src/app/envoy_session.rs`, Orrin's). A shared
  `start_envoy` / `stop_envoy` there would remove the copy.
- **Old split-column Envoy:** in an old saved layout where the Envoy is its own split
  column, that column can no longer be closed, only dragged into a group or reset.
- **Stock-styled farm banners:** the stale-data and hidden-selection banners in the Hold
  pane are still stock egui.

## Regenerate

```bash
cargo run --example ui_audit -- docs/design/slices/03-shell --only shell
UI_AUDIT_PALETTE=graphite cargo run --example ui_audit -- /tmp/graphite --only shell
cp /tmp/graphite/shell-dark.png docs/design/slices/03-shell/shell-graphite-dark.png
cp /tmp/graphite/shell-light.png docs/design/slices/03-shell/shell-graphite-light.png
python3 -I docs/design/quantize.py docs/design/slices/03-shell   # needs Pillow
```
