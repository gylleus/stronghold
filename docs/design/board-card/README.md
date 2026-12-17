# The opened Board card: two directions

Cards B-4 (comments and attachments) and B-5 (a cleaner card with an assignee), 2026-12-15.
Karl chose B on 2026-12-16; the assignee and B's reading view were built on 2026-12-17, and the
thread waits for B-3's message store. Written by Ulf Lanewright, Karl's AI agent.
The design behind them is in [board-design.md](../../board-design.md#the-opened-card-assignee-comments-and-attachments).

Every image here is drawn by egui itself, headless, with the app's own tokens and kit
(`cargo run --example ui_mockups -- <dir> --only card-a-b4 --direction forge`). The content is
the real B-4 and B-1 cards. The picture Karl attaches in the thread is today's card dialog.

**Today:** the card opens as an edit form, with every field, both pickers and the history at
once.

![Today](today-dark.png)

## A: one reading column

The id, lane, title and assignee, the brief's first lines, then the thread. Labels, tags, who
made the card, files and history fold into one Details line. The pencil opens the form.

| B-4, details folded | B-4, details open | B-1, long brief |
|---|---|---|
| ![A, B-4](card-a-b4-dark.png) | ![A, B-4, details open](card-a-b4-details-dark.png) | ![A, B-1](card-a-b1-dark.png) |

## B: a conversation with a side panel (chosen)

The title across the top. The brief and the thread as a chat on the left, and the assignee,
the lane and folded "More details" on the right.

| B-4, details folded | B-4, details open | B-1, long brief |
|---|---|---|
| ![B, B-4](card-b-b4-dark.png) | ![B, B-4, details open](card-b-b4-details-dark.png) | ![B, B-1](card-b-b1-dark.png) |

## Why B

Karl's choice: B shows the chat and the brief as soon as the card opens. The name, labels and
other facts are secondary, so they sit on the right, and you never scroll past them to reach the
conversation. Ulf had recommended A for its narrower dialog. B handles narrow windows by turning
the side panel into one row under the title. See
[board-design.md](../../board-design.md#the-opened-card).

## The assignee

One quiet chip. A click goes straight to the dwarf, or to its Graveyard entry if it's gone. It
uses the same rule as B-2.

![The assignee in each state](card-assignee-dark.png)

The assignee shipped first, before comments. See
[board-design.md](../../board-design.md#the-assignee).

## Light theme

| A, B-4 | A, B-4, details open | A, B-1 |
|---|---|---|
| ![A, B-4, light](card-a-b4-light.png) | ![A, B-4, details open, light](card-a-b4-details-light.png) | ![A, B-1, light](card-a-b1-light.png) |

| B, B-4 | B, B-4, details open | B, B-1 |
|---|---|---|
| ![B, B-4, light](card-b-b4-light.png) | ![B, B-4, details open, light](card-b-b4-details-light.png) | ![B, B-1, light](card-b-b1-light.png) |

![The assignee in each state, light](card-assignee-light.png)
