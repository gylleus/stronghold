# The Board

One board of cards in lanes: Backlog, To do, In progress, In review, Ready to merge and Done.
The plan for agents that work on cards is in [board-design.md](board-design.md). So far cards
are manual: nothing starts or moves by itself.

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

Agents can read the Board with the `board` MCP tool ([mcp.md](mcp.md)); only you change it.

Headless captures: `cargo run --example board -- <output directory>`.
