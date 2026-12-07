# The Board

One board of cards in lanes: Backlog, To do, In progress, In review, Ready to merge and Done.
The plan for agents that work on cards is in [board-design.md](board-design.md). So far nothing
starts or moves by itself: you, the King and dwarves add and move cards by hand.

Open it with **⌘⇧B**, **Board** in the top bar, **Board** beside `2D | 3D preview` in the Hold, or
"Switch to Board" in the command palette. It fills the window; **Back to Hold** (or **⌘⇧H**)
returns. **Pop out** gives it its own window. The shortcut can be changed in Settings → Keyboard.
While the Board fills the window, the Hold's plain-letter keys (such as **w** for the whip) are off.

- **New card**, or **+** on a lane, creates a card. Click a card to edit its title, description,
  lane, labels and tags, to see its history or to delete it. **⌘↩** saves. **Esc** closes the
  dialog unless that would lose edits.
- **Drag** a card to another lane, or up and down within one. Dropped outside a lane, or with
  **Esc** pressed, it stays where it was.
- **Labels** (`needs-review`, `needs-qa` and your own) are shown on the card. They trigger
  nothing yet.
- **Tags** are repos or projects. The row above the lanes shows only cards with any of the
  tags picked; a new card starts with those tags. The clan's repos are offered when editing.

Cards are saved to `board.json` in Stronghold's data folder after every change. If that file can't
be read, the Board says why and changes nothing, so it never saves over your cards.

## Cards from agents

The King and dwarves read the Board with the `board` MCP tool, and add and move cards with
`board_create_card` and `board_move_card` ([mcp.md](mcp.md)).

- A new card from an agent goes to the bottom of **Backlog** unless the agent names another lane.
  The tools tell agents to pick another lane only when you asked, or to record work already under
  way or done.
- A card an agent made shows who made it on its tile: a crown and **King**, or a hard hat and the
  dwarf's name. Its history says who made and moved it, with the agent's note on a move ("Ulf
  Lanewright moved it from In progress to In review: PR #41 is open and CI is green").
- Agents can't edit or delete cards. They're told to move only cards they made or ones you asked
  them to move; Stronghold doesn't enforce that yet.
- If you have a card open in the editor while an agent moves it, **Save** keeps the agent's move
  and writes only the fields you changed.
- Agents change the Board through the running app, so the tools fail with a clear message while
  Stronghold is closed. In the King's chat they ask for approval unless auto mode is on.


Headless captures: `cargo run --example board -- <output directory>`.
