# Messages: what a dwarf tells Karl, and what Karl answers

Status: Board card B-3. Karl chose design **A, Inbox** on 2026-12-17 and wants no extra tools or tool calls on the
dwarves, so replies need none. Being built. Written by Solveig Threadloom, Karl's AI agent.
Mockups: [design/dwarf-messages/](design/dwarf-messages/). Cards use the same messages and attachments; how the
Board uses them is in [board-design.md](board-design.md) (B-4).

**In short.** A dwarf's reports and questions become threads Karl can answer, next to its status now and before.
Stronghold saves each reply, then types it into the right dwarf's terminal, or holds it and says why. The dwarf
just answers as usual, and Stronghold reads that answer from its session: **no new tools, no extra calls.**
Everything is kept in one new file that cards use too. Needs you stays the only list of what waits on Karl.

## Words

- **Message:** one note from a dwarf to Karl, or from Karl (or the King) to a dwarf.
- **Thread:** a first message and the replies to it. A new report starts a new thread unless the dwarf
  names the one it continues.
- **Status:** the one line saying where the dwarf is. Never needs an answer, never notifies.

A thread *waits on Karl*, *waits on the dwarf* or is *settled*. Stronghold works that out from its
messages; nobody sets it.

## What counts as a message

| Shown in Messages | Stays in Chat |
|---|---|
| `report_to_karl`: question, blocked, todo, done | The dwarf's running text and reasoning |
| `ask_user` questions | Tool calls |
| `notify`, when a dwarf sends it | Coordinator and worker traffic, `Clan event` lines, mail, whip nudges |
| `finish_session`'s last line | What Karl types in Chat, unless it answers an open question |
| Karl's replies, and the closing message of the turn that answers one | The closing message of every other turn |

- **Statuses** come from `set_status` and the automatic summary. Today each one overwrites the last, so
  Stronghold starts keeping them: all that the dwarf wrote itself, and at most one automatic one an hour.
- **Permission prompts and menus** aren't messages. Today's prompt card shows on this tab too.
- **Answered in Chat:** an answer Karl sends from Stronghold's composer is copied into the thread. If the
  question was settled some other way, the thread only says "settled in Chat" and links there, because the
  words may be another agent's.
- **Old reports** since 20 October are already in the history log, so the view has a past on day one, dead
  dwarves included. Earlier statuses and Karl's old answers were never saved there.

## How a reply reaches the dwarf

The reply is saved first. Then Stronghold types it into the dwarf's terminal, as if Karl had typed it there,
naming the message it answers. Pictures follow as file paths:

```
Karl answers your question "Round tax per order or per line?" (M-12): Per order. This receipt is the one to check.
Picture: /Users/…/Stronghold/attachments/3f9c….png
```

That text is all a reply costs the dwarf. There is nothing to look up and nothing to call.

| The dwarf is | What happens | What Karl sees |
|---|---|---|
| idle | Typed right away | Read 16:12 |
| working | Typed right away; Claude and Codex pick it up as soon as they can, without dropping their work | Reads it at the next step |
| at a permission prompt or menu | Held until that is answered; nothing is ever typed into a menu | Waits for the prompt above |
| parked | Woken, then typed | Wakes Dagny |
| lost in a restart | Held until it's raised | Waits until Dagny is raised |
| dead | Held. Karl picks: bring it back with the reply, or ask its ghost | Tova is gone |

- **Never to the wrong dwarf, never into a menu.** Right before typing, Stronghold reads the screen and checks
  that the same session is still there. A dwarf that asked a question counts as "needs input", but sits at an
  empty prompt, so the screen decides, not the state.
- **Sent at least once, and it survives a restart of Stronghold.** A reply counts as read when the dwarf's
  session shows it. Until then Stronghold tries again, and says so in the thread if it can't get through.
- **The dwarf answers by answering.** Stronghold follows the session from the typed message to the end of that turn,
  and puts the dwarf's closing message in the thread. It already reads both Claude and Codex sessions this way
  for the suggested next input. A long answer shows its first lines, and a click opens the rest.
- **If it reports instead.** When the dwarf sends a report or a question in that same turn, that becomes the answer in
  the thread and the closing message is left out, so nothing shows twice.
- **On a card,** Karl's comment is a message with that card, sent to whoever owns the card when it's delivered.
  Comments on cards nobody is working on are saved for the next owner. Details: board-design.md.
- **Why not the dwarf mailbox?** It marks mail as "never Karl's instruction", and its hook isn't installed on
  this Mac, so mail only arrives when a dwarf is idle or looks.

## Keeping threads

- **One new file**, `messages.jsonl` in the data folder: append-only, locked and written to disk before
  anything is shown, like the history log. It can't go into an existing file, because dwarves started
  before an update rewrite those and drop what they don't know.
- **Restarts and resumed sessions.** A raised dwarf gets a new terminal id and a summoned one a new session
  too. Today the summon link is dropped once that terminal closes. The new file keeps both links and answers one
  question for everyone: *which terminal is this dwarf in now?* Old threads follow the dwarf, waiting
  replies go to the new terminal, and a card's owner stays the same dwarf.
- **Several open questions.** Today a dwarf's new report replaces its previous one, so a second question
  hides the first, and clearing one clears them all. Threads and Needs you will read the new file, where each
  message is settled on its own.

## Pictures and files

- Stronghold copies each file to `attachments/<checksum>.<type>` in the data folder. It never changes and
  survives worktree cleanup. Limit 20 MB a file.
- The dwarf gets the path. Claude opens it with `Read`, Codex with `view_image` (tested with Codex 0.162.1).
- The files stay on this Mac. A picture a dwarf opens goes to its model provider, like one pasted today.

## No second inbox

- **Needs you** lists the messages that wait on Karl. Answering, in either place, clears the item. Dismissing
  one there only hides it there: the thread still waits in Messages, as Dismiss works since B-2.
- **Notifications** open the dwarf on Messages, at that message. A dwarf's plain reply notifies quietly
  and doesn't enter Needs you, unless it asks something.
- **No list of all threads** and no unread counter, only a dot on the tab when something new has come.
  Messages belong to a dwarf or a card.

## First version

1. The Messages tab in design A, with statuses, threads and old reports.
2. Replies to a message, delivered as in the table, and the dwarf's answer back in the thread.
3. Pictures in a reply: paste, drag, or choose a file.

It works for dwarves that are already running, old reports included.

**Later:** card threads (B-4), pictures from a dwarf, other file types, decision gates as messages, "Latest screenshot",
search, and bringing a dead dwarf back straight from a reply.

## Risks

- **A closing message can be long or off the point,** because the dwarf may do an hour of work after Karl's reply.
  The thread shows "Read 16:12" until the turn ends, then the first lines.
- **The same event shown twice.** A report is one message; its notification and its Needs you item point at it.
