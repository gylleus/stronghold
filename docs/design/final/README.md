# Design pass: before and after

The UI design pass (bead `myr-u70g`) as it landed on `main` at `dd2db785`, 2026-11-20. Each
image puts the audit's "before" capture (`../audit/`, same synthetic data) next to a capture
of the same view on `main`, drawn headless by `examples/ui_audit.rs` in the default Forge
palette. The main window's "before" is the real-window capture from
`docs/assets/tests/popout-windows/main-after-pop.png`, which is dark only.

| View | Dark | Light |
|---|---|---|
| Main window | [shell-dark](shell-dark.png) | — |
| Hold | [hold-dark](hold-dark.png) | [hold-light](hold-light.png) |
| King chat | [king-chat-dark](king-chat-dark.png) | [king-chat-light](king-chat-light.png) |
| Dwarf pane with a prompt | [terminal-prompt-dark](terminal-prompt-dark.png) | [terminal-prompt-light](terminal-prompt-light.png) |
| Dwarf pane, plain output | [terminal-output-dark](terminal-output-dark.png) | [terminal-output-light](terminal-output-light.png) |
| Reports (sidebar list) | [attention-dark](attention-dark.png) | [attention-light](attention-light.png) |
| Reports window | [attention-window-dark](attention-window-dark.png) | [attention-window-light](attention-window-light.png) |
| Clan sidebar | [sidebar-dark](sidebar-dark.png) | [sidebar-light](sidebar-light.png) |
| Notifications | [notifications-dark](notifications-dark.png) | [notifications-light](notifications-light.png) |
| ⌘K palette | [search-dark](search-dark.png) | [search-light](search-light.png) |
| ⌘K palette, results | [search-results-dark](search-results-dark.png) | [search-results-light](search-results-light.png) |
| Settings · General | [settings-general-dark](settings-general-dark.png) | [settings-general-light](settings-general-light.png) |
| Settings · Whip | [settings-whip-dark](settings-whip-dark.png) | [settings-whip-light](settings-whip-light.png) |
| Settings · Notifications | [settings-notifications-dark](settings-notifications-dark.png) | [settings-notifications-light](settings-notifications-light.png) |
| Graveyard | [graveyard-dark](graveyard-dark.png) | [graveyard-light](graveyard-light.png) |
| File viewer | [file-viewer-dark](file-viewer-dark.png) | [file-viewer-light](file-viewer-light.png) |

Views the audit didn't cover have their own before/after in each slice's folder under
`../slices/`: the other nine Settings sections, the dialogs (spawn, close, wrap-up, keyboard,
automations, broadcast, decisions, Linear, health, update, recovery), the treasury, worktrees,
the worktree card, whip log, Review Bench, Ledger, Chronicle, the narrow top bar and status
bar, and Graphite captures.

Notifications and the Envoy views belong to Orrin Beaconhall's Envoy UX track; they changed
here only through the tokens and kit.

| Slice | Merge | Evidence |
|---|---|---|
| 1 Tokens, fonts, theme, palette setting | 584410e3 | `../slices/01-tokens/` |
| 2 Component kit (+ interactive inputs) | 20bca36f, ddf09035 | `../slices/02-kit/` |
| 3 Top bar, status bar, dock tabs (+ narrow widths) | 376b8122, 59020463, 1c009e0c | `../slices/03-shell/` |
| 4 King chat and transcripts, dwarf names (+ King tab strip) | 9a35b63c, cc791dcc | `../slices/04-chat/` |
| 5 Dwarf pane and prompt card | cafea94c | `../slices/05-dwarf-pane/` |
| 6 Reports and Clan sidebar | 3102cbe4 | `../slices/06-reports/` |
| 7 Settings, all sections | 2fb62783 | `../slices/07-settings/` |
| 8a Dialogs and windows, kit follow-ups | dd2db785 | `../slices/08a-dialogs/` |
| 8b Panels and lists, app carry-overs | 68079887 | `../slices/08b-panels/` |
| 8c Treasury, Graveyard window, worktrees | ec0b18d7 | `../slices/08c-treasury-worktrees/` |

Final gates on `dd2db785`: `cargo fmt --check` clean, `cargo clippy --all-targets` with zero
warnings, `cargo test` 3529 + 25 + 4 passed, 0 failed.
