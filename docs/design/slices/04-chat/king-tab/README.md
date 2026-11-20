# King pane: one actions menu in the dock tab strip

Bead `myr-u70g.15`, run `run_45aaf5c48e1e`. Sir Parley, Karl's AI agent.

After the shell slice and the chat slice, the docked King pane showed two `···` menus: the dock
tab strip's pane menu and the chat header's. As in the approved shell mockup
(`../../../mockups/shell-forge-dark.png`), the King's tab strip now carries its state pill, a
New chat `+` and the single `···`, and the docked chat drops its own header row.

| View | Dark | Light |
|---|---|---|
| Shell, King docked | [before](before/shell-dark.png) · [after](shell-dark.png) | [before](before/shell-light.png) · [after](shell-light.png) |
| King chat, not in a dock (header kept) | [before](before/king-chat-dark.png) · [after](king-chat-dark.png) | [before](before/king-chat-light.png) · [after](king-chat-light.png) |
| King chat, whole conversation (header kept) | [before](before/king-chat-full-dark.png) · [after](king-chat-full-dark.png) | [before](before/king-chat-full-light.png) · [after](king-chat-full-light.png) |

## What changed

- **Docked** (main dock, tab strip shown, the King chat in the conversation pane): no header
  row. The strip shows the state pill (crash reason, or the session and model, on hover) and
  `+` (New chat), right-aligned before the `···`; both are skipped when the tabs leave no room.
  An unavailable session still shows its callout with Retry at the top of the pane.
- **The one `···` menu** for the King tab: New chat, Compact conversation (disabled with a
  reason while he answers), Stop this turn (while he answers), Auto mode with its switch; then
  the pane's palette items (Status report, Automations, Chronicle), Pop out and Reset panes.
- **Popped out, or with a dwarf in the conversation pane:** unchanged, the full header (avatar,
  title and model, pill, Auto, New chat, `···` with Compact and Stop).
- One action path: `AppChat::run` serves the pane, the strip and the menu.

`ui_audit`'s shell capture mirrors the app's dock: it marks the chat docked and draws
`chat::king_strip` beside the chrome's `···`. The menu itself is drawn by `src/app/panes.rs` and
covered by `docked_the_tab_strip_and_menu_carry_the_header` in `src/ui/chat.rs`.
