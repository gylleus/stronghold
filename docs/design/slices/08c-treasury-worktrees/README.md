# Slice 8c: treasury, Graveyard window, worktrees, worktree card

Bead `myr-u70g.13`, run `run_45aaf5c48e1e`. Ottar Runecard, Karl's AI agent. **The Graveyard
window's restyle is Gisli Tallyroll's** (commit 3cd1d1e9, cherry-picked, reviewed and fixed up
here).

The token-spend treasury, the Graveyard window, the worktree cleanup panel with its census menu,
and Orca's worktree card now build on `src/ui/kit.rs` and `src/ui/tokens.rs`. Same actions, data,
enable rules, hovers and Esc handling. Files: `src/ui/token_spend.rs` (+ the one call in
`src/ui/farm/mod.rs`, approved by the coordinator), `src/ui/graveyard.rs`, `src/ui/worktrees.rs`,
`src/ui/worktree_card.rs`, their tests, and `examples/ui_audit.rs` (new views: `treasury`,
`worktrees`, `worktree-card`).

## Captures

Headless (`ui_audit`). **Before** = main at cafea94c on the same fixtures; the treasury and
graveyard before-shots are Gisli's, taken on 3102cbe4 (same UI for these views).

| View | Dark | Light |
|---|---|---|
| Treasury window | [before](before/treasury-dark.png) · [after](treasury-dark.png) | [before](before/treasury-light.png) · [after](treasury-light.png) |
| Treasury, below the fold (providers, models, dwarves) | [after](treasury-breakdown-dark.png) | [after](treasury-breakdown-light.png) |
| Treasury, empty | [after](treasury-empty-dark.png) | [after](treasury-empty-light.png) |
| Treasury, an unpriced model | [after](treasury-unpriced-dark.png) | [after](treasury-unpriced-light.png) |
| Treasury, still counting, with a read error | [after](treasury-scanning-dark.png) | [after](treasury-scanning-light.png) |
| Treasury, Graphite | [after](treasury-graphite-dark.png) | [after](treasury-graphite-light.png) |
| Graveyard window | [before](before/graveyard-dark.png) · [after](graveyard-dark.png) | [before](before/graveyard-light.png) · [after](graveyard-light.png) |
| Worktree cleanup, review | [before](before/worktrees-dark.png) · [after](worktrees-dark.png) | [before](before/worktrees-light.png) · [after](worktrees-light.png) |
| Worktree cleanup, Keep open | [after](worktrees-keep-dark.png) | [after](worktrees-keep-light.png) |
| Worktree cleanup at its 260 pt minimum | [after](worktrees-narrow-dark.png) | [after](worktrees-narrow-light.png) |
| Worktrees census menu | [before](before/worktrees-census-dark.png) · [after](worktrees-census-dark.png) | [before](before/worktrees-census-light.png) · [after](worktrees-census-light.png) |
| Worktree card (details, hover card, bare) | [before](before/worktree-card-dark.png) · [after](worktree-card-dark.png) | [before](before/worktree-card-light.png) · [after](worktree-card-light.png) |

Not captured: the cleanup's Evaluating, Failed, ArchiveConfirm, Running and Finished stages (the
stage is private to the panel; `every_stage_reads_as_text_with_its_actions` asserts their text
and actions), and the hold's gold tooltip, which uses `token_kinds`/`estimate_label` but is drawn
by private farm code (it gets the same type and colours). The census menu is opened from a stand-in
button; in the app the shell's status bar opens it.

## What changed

- **Treasury:** a title-less window (`Dashboard::window`, centred, 620×740 clamped to the screen,
  min 420×360) with a header ("The treasury", Display; the sources line; a close icon) over a
  scrolling body. Two kit cards for Today and All time (caption with icon, the output count big
  in the accent text colour, the rest as UI/small text that wraps). "Daily usage" is a section
  header with an Output | All tokens segmented control; the chart keeps its geometry and clicks,
  with hairline grid, small tertiary axis labels, an accent-tint hover/selected column and the
  providers as data series in token colours (Claude Warning, Codex Info) with a dot legend. The
  period is a segmented control (Today | All time | the picked day). Token kinds: icon + small
  label over an 18 pt value. Providers, Models and Top dwarves are section headers, Models and Top
  dwarves folding (open by default) like slice 6's; ranked rows put the name left and share and
  estimate right, over a pill bar. Notes are small tertiary text.
- **Graveyard (Gisli Tallyroll):** header with a close icon, `kit::field` search, `kit::select`
  repo filter, kit rows, label/value facts, kit buttons (Forget… Danger), the forget confirmation
  as a danger callout with a labelled checkbox, consult and summon as cards, commands and launch
  as code blocks, warnings and refusals as callouts. **Fixed here:** PR facts are links; the
  eulogy's first line no longer sits lower than the rest (markdown rows sized to the text);
  restore conflicts are a warning icon, not coloured text; the list is 320 pt so subtitles fit;
  the list paces rows as `show_rows` expects; spinners are the small tertiary ones.
- **Worktree cleanup panel:** a panel-coloured side panel with a "Clear worktrees" header and a
  close icon; the review's summary and policy note; "Clear", "Keep" and "Unregistered folders"
  folds (same open defaults); each row a labelled kit checkbox (the name clicks too, path on
  hover) with size and an "unlisted" pill on the right and its reasons, notes hover and souls
  under it; kept rows with "Archive & remove" (ghost) or "Cannot archive". Footer bar: "Clear N
  worktrees (size)" (Danger, trash icon), Re-check, Cancel. Stages: a spinner line, danger
  callouts, an accent progress bar, outcomes as toned icon lines (✓/✗ prefixes gone), the archive
  destination in a code block. The hammer's progress text uses the small tertiary type.
- **Census menu:** repo, count and size as plain grid cells (no truncation), small notes; the
  pixel hammer "Clear…" / "Show cleanup…" button stays an image button.
- **Worktree card:** a kit card captioned "From Orca" (was a teal frame: `orca_color` isn't a
  token), the comment as label text, the board as an Info pill, PR and Linear lines as links
  (`is_web_url`).

## Deliberate differences

- **Provider colours are status tones** (Claude Warning orange, Codex Info blue: a colour-blind
  safe pair); the tokens have no chart series yet.
- **The gold figures follow the accent**, so in Graphite they're indigo.
- **Collapsibility kept** for Models, Top dwarves and the cleanup's sections, as folds, not
  stock collapsing headers.
- **The census trigger** belongs to the shell's status bar (slice 3); only the menu is styled here.
- **The Graveyard modal** keeps the theme's modal frame (raised, bordered); the summon card holds
  code blocks and callouts (frame in a card in a modal), as Gisli built it.
- **Request/question boxes** keep the ghost API's character limit by truncating after an edit
  (`kit::Input` has no `char_limit`): typing in the middle of a full box trims the end instead of
  refusing the key.

## Left for the kit (Mr. Knobsworth) and others

Local parts in `src/ui/worktrees.rs`, also used by the treasury and the Graveyard window, are kit
candidates: `fold` (slice 6's `fold_header` has the same look), `check` (a `kit::checkbox` whose
label clicks; the sidebar and graveyard had copies), `note`/`strong`/`callout` (as
`settings/form.rs`'s private `hint`/`callout`), `bar` (a progress/share meter), `spinner`/`busy`,
`close_button`. Also: `Input::char_limit`; a `kit::window` (frame, header, close, Esc, body) for
Settings, Reports, treasury and Graveyard; focus rings on `kit::checkbox` and fold headers;
keyboard activation of `kit::segmented`; chart series colours in `tokens.rs`. In `chat/markdown.rs`,
paragraph rows take `interact_size.y` (28 pt) as their minimum height; the eulogy, the status line
and the prompt card's plan override it locally.

## Tests

Changed: the cleanup tests click the close icon instead of "Close", the Keep fold's caption
("KEEP"), and the souls note lost its "· " prefix. New: every stage's text and actions; the period
control round-trips and shows a picked day; PR facts link each address.

## Regenerate

```bash
for v in treasury worktrees worktree-card graveyard; do
  cargo run --example ui_audit -- docs/design/slices/08c-treasury-worktrees --only $v
done
UI_AUDIT_PALETTE=graphite cargo run --example ui_audit -- /tmp/graphite --only treasury
python3 -I docs/design/quantize.py docs/design/slices/08c-treasury-worktrees   # needs Pillow
```
