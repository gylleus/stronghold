# Slice 4: King chat and the shared transcript

Bead `myr-u70g.5`, run `run_45aaf5c48e1e`. Sir Parley, Karl's AI agent.

The King's chat pane (`src/ui/chat.rs`, `src/ui/chat/*`) and the conversation list
(`src/ui/message_list.rs`) restyled to the approved mockups
(`../../mockups/king-chat-forge-{dark,light}.png`) on the tokens and the kit. The same
conversation draws every dwarf's Chat tab and the subagent pane, so those change too; their
chrome (header, tabs, input, prompt card) belongs to the dwarf-pane slice.

Every image is the real pane code on the harness's synthetic data
(`cargo run --example ui_audit -- docs/design/slices/04-chat --only <view>`), Forge unless named.
"Before" is `main` at ddf09035 (slices 1, 2 and the kit inputs), captured into `before/`;
"after" is this branch merged with `main` at 376b8122 (the shell slice).

| View | Dark | Light |
|---|---|---|
| King chat | [before](before/king-chat-dark.png) · [after](king-chat-dark.png) | [before](before/king-chat-light.png) · [after](king-chat-light.png) |
| King chat, whole conversation | [after](king-chat-full-dark.png) | [after](king-chat-full-light.png) |
| King chat in the shell | [after](shell-dark.png) | [after](shell-light.png) |
| King chat, Graphite | [after](king-chat-graphite-dark.png) | [after](king-chat-graphite-light.png) |
| Dwarf pane, output | [before](before/terminal-output-dark.png) · [after](terminal-output-dark.png) | [before](before/terminal-output-light.png) · [after](terminal-output-light.png) |
| Dwarf pane, prompt card | [before](before/terminal-prompt-dark.png) · [after](terminal-prompt-dark.png) | [before](before/terminal-prompt-light.png) · [after](terminal-prompt-light.png) |
| Report cards (markdown) | [before](before/attention-dark.png) · [after](attention-dark.png) | [before](before/attention-light.png) · [after](attention-light.png) |
| Reports window (markdown) | [before](before/attention-window-dark.png) · [after](attention-window-dark.png) | [before](before/attention-window-light.png) · [after](attention-window-light.png) |
| Notifications (markdown) | [before](before/notifications-dark.png) · [after](notifications-dark.png) | [before](before/notifications-light.png) · [after](notifications-light.png) |
| Graveyard (markdown) | [before](before/graveyard-dark.png) · [after](graveyard-dark.png) | [before](before/graveyard-light.png) · [after](graveyard-light.png) |
| File viewer (markdown) | [before](before/file-viewer-dark.png) · [after](file-viewer-dark.png) | [before](before/file-viewer-light.png) · [after](file-viewer-light.png) |

`king-chat-full` is new in the harness: the same conversation in a 560×1400 window, so the first
turn (speaker line, the tool group) shows above the permission card.

## What changed

**Header.** Crown avatar, "King" over "`<model>` · speaks for the clan", the state as a pill
(ready success, running info, starting/stopped neutral, crashed/unavailable danger; the crash
reason on hover). Right: "Auto" and a kit toggle (label or switch flips it, same tooltip), New
chat (secondary, small, plus icon) and `···` with *Compact conversation* (enabled when the
King is idle) and *Stop this turn* (while he answers). The AUTO badge is gone: the switch shows
the state. An unavailable session is a danger callout with Retry under the header.

**Conversation.**
- The user's messages are right-aligned neutral bubbles (`active`, radius 14/14/14/4, 14 pt),
  their time on hover; long ones keep Show more/less. Voice messages carry the mic icon.
- The speaker's turns: a speaker line (avatar, name, the time the turn began) above everything
  they did until the user speaks again, indented under the avatar. The King is the crown;
  a dwarf's transcript is "Agent" with a robot until its pane sets `TranscriptView::speaker`.
- Consecutive tool calls are one quiet hairline container, "N tool calls", which folds. One row
  each: icon by tool, name, mono summary (a report's summary in prose), an `auto` pill when auto
  mode ran it, ✓/✗/hourglass. A click shows Input/Result in sunken mono blocks with a copy button.
  A lone tool call is a bare row.
- The permission card is a kit card with no coloured border: shield in the warning tone,
  "Allow …?", the description, a sunken key/value well (ids, paths and commands in mono, a node id
  followed by its dwarf's name), *Full input* inside the well, then Approve (primary), Always allow
  in this chat (secondary), Deny (ghost). An answered card is one quiet line with ✓/✗.
- Agent mail is a card (robot, sender, kind pill, a link to the node, `queued`, its time);
  errors are danger callouts; Stronghold's own notes carry a gear; the "working…" row has a quiet
  spinner. The say-line is an accent callout with the speaker icon.
- Rows keep a scrollbar gutter on the right, and rows sit 12 pt apart.

**Markdown** (`chat/markdown.rs`, shared with reports, notifications, the graveyard, the ledger,
the file viewer, status summaries and the prompt card). It reads the size of the scope's Body
style; the chat sets 14 pt and the primary text colour inside the conversation only. Lines are
1.5× the size, list items one line apart (they were a 28 pt control height apart), bullets are
painted dots and numbers sit right-aligned in their column, bold is Inter 600, headings are
+6/+3/+1 pt at 600. Inline code is a rounded chip (code wider than a line wraps on a flat
background). Code blocks have a header with the fence's language and a copy button. Quotes have a
2 pt bar, tables a hairline frame with hairlines between rows.

**Dwarf names (Karl's decision 4).** A node reference (`term:w-tax`, in code or prose) shows the
dwarf's label ("Dvalin Copperkey") as an accent link; hover shows the handle, a click still
selects the node. A node with a blank label shows its handle. The King chat gets the names from
`chat::node_names(snapshot)` in `src/app/chat.rs`.

**Composer.** One raised field (radius 12, border, accent border and focus ring while typing):
`kit::text_area` (2 to 8 rows, 14 pt) with, inside at the bottom, the mic and ⌘ icon buttons on
the left and the hint "⏎ send · ⇧⏎ new line" with the accent send button on the right. While
the King answers, the send button is a Stop button (it interrupts the turn) and the hint says
so; before the session is up it says "Waiting for the session…". Enter sends, Shift+Enter adds a
line, as before.
Below it, a quiet footer: auto mode (warning dot and note), context in use (with a dot past
80%, the token counts on hover) and this chat's cost on the left; *Speak replies on/off* on the
right, which flips the setting. Past 80% context, a callout above the composer offers Compact and
New chat.

**Wiring** (`src/app/chat.rs`). Mic starts dictation into the King's draft, ⌘ opens the command
palette, the footer flips Speak replies: `AppChat::ui` queues them and
`StrongholdApp::poll_chat` runs them on the next frame, so no `app.rs` change was needed.

**Kit** (`src/ui/kit.rs`, agreed with the coordinator): `Input::bare()` (no frame, padding or
glow, for an input inside a container that draws them) and `Input::body()` (the 14 pt reading
font). Existing looks and defaults are unchanged; a test covers both.

## Deliberate differences from the mockup

- **No ⏎ hint on Approve** (coordinator's call): there is no Enter-to-approve, and approving an
  action that reaches agents stays a deliberate click.
- **Speaker line rule.** The mockup draws the first tool group unindented above the speaker line;
  here the speaker line opens the turn and everything the King does in it (tools, text, a
  permission card) sits under it. A permission card after the user's message therefore gets a
  "King" line above it.
- **The node id stays in the permission well**, with the dwarf's name under it: what is approved
  must be exact.
- **Cost reads "this chat"**, not "today": the pane only knows the cost of its own turns.
- **Docked, the pane keeps its own header.** The shell mockup drops it and puts the state pill,
  New chat and `···` in the dock's tab strip. That strip is `src/app/panes.rs` (the shell
  slice), which offers only its own pane menu today, so the header stays until the strip
  carries those controls. The pane then has two `···` menus (the dock's: Status report,
  Automations, Chronicle; the header's: Compact, Stop), which the sweep can fold into one.

## For other slices and the sweep

- **Dwarf pane** (terminal slice): `transcript_conversation` keeps its signature (ids as
  accent links, "Agent" as the speaker). For names, call
  `chat::transcript_conversation_with_names(ui, id_salt, view, running, &chat::node_names(snapshot), base)`
  (`node_names(snapshot: Option<&ClanSnapshot>) -> impl Fn(&NodeId) -> Option<String>`), and set
  `view.speaker = Some(node.label.clone())` for the speaker line. The snapshot is in
  `app.rs:579`, where the dwarf pane's `is_node` is built.
- **Reports** can show names with `chat::markdown_with_names(ui, text, &chat::node_names(..), base)`.
- **Markdown elsewhere** reads 13 pt (the panes' Body); reading panes such as the file viewer
  can set Body to `ty::BODY` as the chat does. H1 there is now 19 pt (was 22).
- Edits outside the owned files, all forced by the `ChatView` change: one line each in
  `src/app/input_focus/tests.rs`, `examples/chat_history.rs`, `examples/chat_theme_poc.rs`
  (also its exhaustive `ChatAction` match), and the shell capture's `ChatView` in
  `examples/ui_audit.rs`.
- The mic (dictation), ⌘ (palette) and Speak replies are wired here, so the sweep needn't.
  A dictation already recording keeps its destination when the mic is clicked; the palette's
  Dictate still clears it (`start_dictation` in `src/app/dictation.rs`).
- A rare scroll reset remains: if a turn's second tool call and its end arrive in the same poll,
  the row count drops by one and the list re-follows the bottom.
