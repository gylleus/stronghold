# Slice 5: the dwarf pane and its prompt card

Bead `myr-u70g.6`, run `run_45aaf5c48e1e`. Ottar Runecard, Karl's AI agent.

A dwarf's pane is now built from the kit (`src/ui/kit.rs`) and tokens (`src/ui/tokens.rs`), as in
`../../mockups/terminal-forge-{dark,light}.png`. Files: `src/ui/terminal.rs`,
`src/ui/terminal/prompt_card.rs`, the dwarf-pane status line in `src/status_summary/mod.rs`
(`show_chat`; `show()`/`show_pane()` are unchanged), one `src/persist.rs` test, and the
`ui_audit`/`prompt_pane` examples. The transcript inside the Chat tab (`ui::chat`) and the Screen
tab's terminal rendering (`styled_view`) belong to other slices and are unchanged.

## Captures

Every image is the real pane code on synthetic data, rendered headless. **Before** = main at
`20bca36f` (slices 1–2) with the same fixtures.

| View | Dark | Light |
|---|---|---|
| Pane at a choice prompt | [before](before/terminal-prompt-dark.png) · [after](terminal-prompt-dark.png) | [before](before/terminal-prompt-light.png) · [after](terminal-prompt-light.png) |
| Pane with agent output (mission + status) | [before](before/terminal-output-dark.png) · [after](terminal-output-dark.png) | [before](before/terminal-output-light.png) · [after](terminal-output-light.png) |
| Graphite, choice prompt | [after](terminal-prompt-graphite-dark.png) | [after](terminal-prompt-graphite-light.png) |

Every prompt state, from `prompt_pane` (760 pt dark unless noted; before in `before-states/`):

| State | Before | After |
|---|---|---|
| Choice with free text and Chat about this | [before](before-states/choice.png) | [after](states/choice.png) |
| Multi-select, light, 360 pt narrow (wrapped actions, header on two rows) | [before](before-states/multi-light-narrow.png) | [after](states/multi-light-narrow.png) |
| Multi-question with notes (Codex, "Question 1 of 2", Add a note) | [before](before-states/multi-question.png) | [after](states/multi-question.png) |
| Review step | [before](before-states/review.png) | [after](states/review.png) |
| Permission (Bash), plain and in a normal session | [before](before-states/bash.png) · [before](before-states/bash-normal-session.png) | [after](states/bash.png) · [after](states/bash-normal-session.png) |
| Edit with diff | [before](before-states/diff.png) | [after](states/diff.png) |
| Option previews | [before](before-states/preview.png) | [after](states/preview.png) |
| Long question, scrolled to the options | [before](before-states/long-question.png) · [before](before-states/long-question-options.png) | [after](states/long-question.png) · [after](states/long-question-options.png) |
| Tall plan, scrolled to the options | [before](before-states/tall-plan.png) · [before](before-states/tall-plan-options.png) | [after](states/tall-plan.png) · [after](states/tall-plan-options.png) |
| View-only (unverified) prompt | [before](before-states/screen-only.png) | [after](states/screen-only.png) |
| Refusal outcome ("The prompt changed. Nothing was sent.") | [before](before-states/refusal.png) | [after](states/refusal.png) |
| Queued question | [before](before-states/queued.png) | [after](states/queued.png) |
| Prose wait (no prompt) | [before](before-states/prose.png) | [after](states/prose.png) |
| Screen tab with the raw key row | [before](before-states/screen.png) | [after](states/screen.png) |
| Back to Chat from Screen | [before](before-states/back-to-chat.png) | [after](states/back-to-chat.png) |

## What changed

- **Header:** state-tinted avatar with initials, the name (Title) over "repo · branch · model"
  (only the branch truncates), then the state pill, **Open in Orca** (secondary, small, icon,
  ⌘O), `···` and ×, one 40 pt row with a hairline under it. `···` holds **Review in Orca** (its
  submenu) and **Scrollback**. Below 420 pt, Open in Orca and `···` move to a second row.
- **Status line:** mission and status in one quiet `hover`-tinted box: sparkle, "Status ·
  updated N min ago · source", the summary; clicking the line (caret on the right) collapses it.
  The mission keeps its rewrite ↻.
- **Tabs:** kit underline tabs with a hairline under the strip; an unavailable tab is greyed and
  inert. The dwarf's PR links sit at the strip's right end.
- **Prompt card:** kit card with a warning-tinted border; "<name> is asking" in the warning
  tone, "Question N of M" on the right; the question in semibold; options as full-width rows with
  a number chip, title, description and preview (path links still open); multi-select rows have
  a checkbox chip and the accent tint when checked; the free-text option is a chip, title and a
  `kit::field`; Codex notes are a ghost "Add a note" toggle with a field and "Send with note".
  Actions at the bottom-left: one primary (Submit selections, Open queued question, Send answer
  ↵, or Open Screen when there is nothing to answer here), then Chat about this; Cancel and Open
  Screen as ghost buttons on the right. Plan and permission rows sit in sunken wells. View-only,
  stuck and reconnect notes are a toned icon with secondary text.
- **Reply box:** `kit::text_area` (one line, grows to six) with the ⌘L chip; while a prompt or a
  dead terminal blocks sending it shows a lock and the reason, and a draft keeps a lock + reason
  line under it. Key row: Send (primary), Esc, and on Screen ⏎, Shift-Tab, Keys… (ghost, small);
  Interrupt in the danger style on the right, filled with the danger tint while it waits for its
  confirming click. Digits/arrows on Screen as small ghost keys. Rows wrap on narrow panes.
- **Status lines:** sending, sent, failed and answer outcomes are a spinner or a toned icon
  (success, warning, danger) with secondary text, never coloured text; the "✓" left the strings.
- **Smaller chrome:** the bottom panel lost its top rule; the Screen view sits in a sunken,
  hairline box; the command-review modal uses the popover frame, a code block and kit buttons;
  the details column uses kit buttons, a tone pill and tertiary grid keys.

## Deliberate differences from the mockup

- **One click answers** (the coordinator chose this over select-then-send): no single-choice
  row looks selected; the accent tint marks checked multi-select rows only. "Send answer" sends
  the free-text field, and Enter in that field sends it too.
- **No "Press 1–3 to choose":** the card has no digit shortcut, and adding one would compete with
  the hold's keys. The number chips show the option ids the terminal's own digits select.
- **Full name in "<name> is asking"**, not the first word: titled names ("Sir Parley") would break.
- **Free-text option not boxed** like the other rows: its field is its own frame, and a field in
  a row in a card would nest three frames.
- **Keys… only on Screen**, as before: on Chat a blind key could answer a prompt nobody read
  (enforced by a test). Send stays visible (disabled) while a prompt blocks it.
- **↵ in the Send answer chip**, not ⏎: "⏎" is the raw-Enter key's label, which a test keeps off
  the Chat tab.
- **The model in the subtitle** ("repo · branch · model"), the **mission in the status box**, and
  the **collapse caret** there: the mockup's fixture has no model, mission or collapse.
- **PR links in the tab strip**, so the header keeps one pill, one secondary button and `···`.

## Left for the sweep and the kit

- **Kit gaps this slice worked around locally:** `kit::tabs` has no disabled item (one tab per
  call in a disabled scope); `Button` has no held-on state (the armed Interrupt's fill is painted
  under it); `Input` has no kbd chip or leading icon (the ⌘L chip is drawn over the empty
  `text_area`, the lock is a glyph in the placeholder); no `paint_checkbox` (the multi-select
  chip redraws `kit::checkbox`'s box); no shared node-state → tone map (`terminal.rs` and
  `sidebar.rs` each have a private `state_tone`); no row helper for "toned icon + text"
  (`notice`, `status_row`) or the left/right wrapping row (`split_row`).
- **`widgets::orca_button`** has no callers left outside its own test; delete it.
- **`chat::markdown`** sizes paragraph rows by `interact_size.y` (28 pt), so short text gets
  control-height rows; the status line and the card's plan override it locally.
- **`review::agent_pr_buttons`** estimates button widths in the Button font but draws them
  Small; the tab strip gives it the whole free width so the estimate can't fold one PR away.

## Tests

New: state tones and initials; a disabled tab doesn't switch; the blocked composer names its
reason (in the field, or under a draft); an armed Interrupt is filled; hovering an enabled Send
shows only its own tooltip; a dwarf's PR link stays a link in the tab strip; Enter in the free-text
field answers (and a replaced prompt gets nothing, the composer draft is untouched); a click on an
option's description answers, a path link in it doesn't, Chat about this answers. Changed: tests
that clicked "×"/"⋯" use the kit glyphs; "Review in Orca" is asserted in the `···` menu; the
blind-key list drops "1" (option chips are numbered; "9" still catches the digit row);
`persist.rs` clicks the caret glyphs.

## Regenerate

```bash
cargo run --example ui_audit -- docs/design/slices/05-dwarf-pane --only terminal
UI_AUDIT_PALETTE=graphite cargo run --example ui_audit -- /tmp/graphite --only terminal
STRONGHOLD_DATA_DIR=/tmp/prompt-pane cargo run --example prompt_pane -- --shot docs/design/slices/05-dwarf-pane/states
python3 -I docs/design/quantize.py docs/design/slices/05-dwarf-pane   # needs Pillow, see its docstring
```
