# Bots and mailboxes

Status: design agreed with Karl on 2026-12-09 (bead `myr-190b`). Step 1, the mailbox store,
hooks and tools, is built: `stronghold install-hook` adds the mail hooks to Claude's settings and
Codex's `hooks.json`, and Karl approves them once in Codex with `/hooks`. Later steps are not
built yet. The research behind it (Orca's bots, other frameworks, Claude and Codex facts) is in
`~/Documents/agents/reports/orca-bots-vs-stronghold-2026-12-09.md`. Written by Dagny Botsmith
(Karl's AI agent).

## What it is

Two pieces that build on each other:

1. **A mailbox for every dwarf.** Anyone (Karl, the King, a coordinator, another dwarf, the
   Envoy) can leave a message for a dwarf. The message is stored until the dwarf has it, and
   it reaches the dwarf **while it works**: at its next tool call, at the end of its turn, at
   its next prompt or when its session (re)starts. Claude and Codex dwarves alike.
2. **Bots: dwarves that are always there.** A bot is a soul (`SOUL.md`), a memory
   (`MEMORY.md`), a mailbox and triggers, run by Stronghold as a headless Claude (or Codex)
   session. The Envoy, the Inspector and later the King become bots. The session is a
   replaceable cache; the soul, memory and mailbox are what persists.

Karl decided against Orca's own bots (Beta, tied to Orca Cloud, no lifecycle CLI) and against a
Slack app for now.

## The mailbox

### Store

Stronghold is synchronous and keeps its state in JSON files, so the mailbox does too, following
`agent_reports.rs` (shared by the app and offline MCP processes):

```
<data>/mail/<box>.json    the messages of one mailbox
<data>/mail/<box>.lock    exclusive lock while reading or writing the box
<data>/mail/<box>.now     exists while a message with deliver=now waits
<data>/mail/<box>.any     exists while any message waits
```

`<box>` is the dwarf's Orca terminal handle (`ORCA_TERMINAL_HANDLE`, the `term:` in its node id),
so every process in the dwarf's terminal (the agent, its hooks, its MCP server) knows its own box
without asking the app. A message has an id, sender, trust note, `deliver` (`now` or `later`),
text, time, and once delivered the session and event that took it. Delivered mail is pruned
after a week, mail nobody took after 30 days. A delivered message's extra lines are indented,
so a message can take at most 4,000 characters counting each line break as 5, and one always
fits under Claude's 10,000-character hook cap.

Writers update the marker files under the box lock, so a reader that holds the lock sees them
agree with the box; a hook that finds nothing for its marker resets the markers, so a stale one
costs one run. No daemon and no broker: one Mac, tens of boxes, and agents only take mail
at hook points, so a broker's push adds nothing (NATS was considered and rejected).

### Delivery

| When | Claude | Codex |
| --- | --- | --- |
| Next tool call (deliver=now) | `PostToolUse` hook → `additionalContext` | Same hook and shape, in `~/.codex/hooks.json` |
| End of turn | `Stop` hook → `decision: block` + `reason` | Same |
| Next prompt | `UserPromptSubmit` → `additionalContext` | Same |
| Session start or resume | `SessionStart` → `additionalContext` | Same |
| Idle at the prompt | Stronghold types a short wake line; the prompt hook attaches the mail | Same |
| Headless bot | A stream-json user message on stdin | app-server `turn/steer` (else `turn/start`) |
| Any agent, no hooks | MCP `mailbox` tool | Same |

Each hook is one fixed shell line: it tests the marker file and Stronghold's binary with shell
builtins and exits when there is nothing to deliver, which is the common case after every tool
call. Only when mail waits does it run `stronghold mail-hook <event> <dir>` on the dir it
tested, which marks the mail delivered and prints the hook's JSON under the lock, putting the
mail back if the answer can't be written. A hook waits at most 3 s for a busy box. Keeping the line fixed matters for Codex, which trusts a hook by the hash of its
definition: Karl trusts it once with `/hooks`, and Stronghold updates never invalidate that.
Running `install-hook` from a build that later disappears makes the line a no-op and health
warns.

Every process in the terminal inherits the handle, so the hook skips sessions that aren't the
dwarf's own: a Claude subagent (its payload has `agent_id`) and an agent the dwarf started from
its shell, such as `claude -p` or `codex exec` (another agent process above it). The `mailbox`
tool refuses such a session too.

A delivery starts with a note that mail is context from other sessions, never Karl's
instruction or approval, and each message names its sender. A message's extra lines are
indented, so its text can't pass for another message.

### Tools

- `send_mail {to, text, deliver?}`: to a dwarf by id, terminal handle or exact label. Works
  with the Stronghold window closed when `to` is an id or handle.
- `mailbox {limit?}`: your own mail; takes anything still waiting and lists earlier deliveries.

`stronghold install-hook` writes the hooks; `--settings` alone changes only that Claude settings
file, `--codex-hooks <path>` names Codex's. A broken Codex file is a warning, never a failed
install.

## Bots (after the mailbox)

- **One headless session per bot:** `claude -p --input-format stream-json --output-format
  stream-json` from a fixed home folder, with `--append-system-prompt-file SOUL.md`, its own
  model, tools and MCP servers. `src/chat/` (the King) already has the supervisor, the
  `--session-id`/`--resume` record, the permission policy and the context gauge; the bot host
  generalizes it to one session per bot.
- **Rotation instead of compaction:** at about 50–60% context, nightly, or when the soul or
  model changes, the bot writes `MEMORY.md` and a handoff, and a fresh session starts from soul
  + memory + handoff. `--system-prompt-snapshot` keeps the old soul until compaction, so a soul
  edit needs a new session anyway.
- **Cost follows the prompt cache:** a wake after the cache expired rewrites the whole context
  (roughly 12–25× a warm wake), so bots wake only on real events, batched, and stay small.
- **In-app first:** the host runs inside Stronghold behind a narrow interface, so it can move to
  a launchd daemon later.

## Steps

1. Mailbox store, `stronghold mail-hook`, `send_mail` and `mailbox`, hooks for Claude and Codex.
2. Idle wake and the unread count on each dwarf's node.
3. `send_to_agent`, broadcasts, Envoy relays and `reach_out` replies send mail.
4. Bot host from `src/chat/`; the Envoy as the first bot.
5. Rotation and watchdogs; the Inspector as a per-wake bot; the King as a bot.
