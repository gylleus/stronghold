# Stronghold

Stronghold is a macOS desktop dashboard for agent clans running in the Orca agent IDE.
It turns agent sessions into dwarves in a live pixel-art hold, so you can see who is
working, idle, waiting for input, stalled or done without checking every terminal.
The King chat helps coordinate the clan, the whip nudges stalled agents, and the
review queue keeps finished PRs in sight. It exists to make a busy clan easier to
follow—and easier to help when someone gets stuck.

![A demo clan at work in Stronghold's pixel-art hold](docs/images/stronghold-demo.gif)

*A demo clan, with pauses between actions: a portal voice command, agent and
Ledger messages, Envoy replies, King status reads and worktree cleanup.
Two dwarves await review.
Resurrect 64 palette, native “Hold pixels”.*
[Watch or download the MP4](docs/images/stronghold-demo.mp4) ·
[Still image](docs/images/stronghold-demo.png)

## What you can do

- **Watch the clan.** See coordinators, workers and subagents in the hold. Select a
  dwarf to read its terminal and send input; filter by repo or run to find your work.
- **Cycle dwarves from the keyboard.** **Cmd+] / Cmd+[** select the next / previous
  dwarf and bring it into view. The order is top to bottom, left to right in the hold,
  wrapping at either end; visible parked dwarves and selectable subagents are included,
  with the live Inspector last. With no visible dwarf selected, either direction selects
  the first dwarf in that order. Walking animations do not change the order.
  Cmd+brackets also work from chat and other non-modal inputs without changing the draft.
  Option is accepted too for layouts such as Swedish; the physical bracket positions also
  work. The modifier is **Cmd**, not Ctrl. **j / k** require leaving the input first (**Esc**).
  Plain **[ / ]** select the previous / next repo; shifted Cmd+brackets are unbound.
- **Return to a selected dwarf.** **Cmd+Backspace** goes back through selection history;
  **Cmd+Shift+Backspace** goes forward. Text inputs keep these editing keys, including
  the terminal composer. Mouse side buttons also navigate history. See **?** for help.
- **Choose your keybindings.** Open **Settings → Keyboard** to change navigation, history,
  chat and Audience shortcuts. Enter keys such as `Cmd+]`, `Option+Down` or `F6`; use `;`
  between alternatives, or clear a field to disable it. **Save keybindings** applies them
  immediately and keeps them across restarts. Conflicts are reported before applying.
  **Default** resets a row; **Restore all defaults** resets the section, then Save applies it.
  The help overlay and command palette show your saved keys. Voice hotkeys remain in Voice.
- **Line up your next conversations.** Press **⌘1–⌘9** to jump to that Audience slot
  beside the King (1 nearest the throne) and bring its conversation forward, even while
  typing in chat or a terminal input or with nothing selected. If several dwarves share
  a slot, the first queued dwarf is selected. Pressing the selected dwarf's current
  ⌘number instead takes it out. An empty slot adds or moves the primary selected dwarf
  there; with nothing selected it does nothing. Occupied slots cannot be joined by keyboard.
  The **key left of 1** (§/° on Swedish Mac, backtick/tilde on US) takes it out;
  this plain key requires leaving the text input first (Esc). Its ⌘ variant is
  reserved for macOS window switching. Plain digits and **⌘0** are unbound.
  Command with numpad digits works too.
  The line survives restarts and clears a dwarf when you send input, park or close it,
  or it finishes or fails. The empty room disappears from the layout after two minutes.
- **Keep work moving.** The whip spots stalls, nudges agents and escalates when they
  need you. It starts in dry-run mode so you can inspect its decisions first.
  Connection recovery reuses idle screen samples for Claude Code and Codex and checks
  provider reachability with credential-free HTTPS HEAD requests (no LLM calls). When a
  provider responds again, affected dwarves receive only `continue`, staggered five seconds
  apart. New failed turns back off for 30, 60 and 120 seconds; after at most three nudges,
  one summary asks for help. An unchanged stopped turn is never nudged twice. User questions,
  parked/finished agents and nonempty composers are excluded, with a fresh screen check before
  sending. Turn it off under **Settings → Whip → Resume after connection errors**, or set
  `whip.network_resume` to `false` in `settings.json`. Recovery honors the whip's Enabled,
  Dry run and notification switches. Probes run every 30 seconds when healthy and back off
  up to 60 seconds offline; the Whip settings show how many dwarves are waiting to resume.
- **Talk to the King.** Use the built-in chat to inspect the clan, start dwarves and
  coordinate work. Agents can send updates and blockers to the King's inbox.
- **Plan on the Board.** Keep cards in lanes, label and tag them, and drag them along. The King
  and dwarves can add cards and move them, and each card shows who made it.
  **⌘⇧B** opens it; see [docs/board.md](docs/board.md).
- **Review finished work.** The review queue collects PRs agents mark ready and
  shows their GitHub status.
- **Stay in touch through the Envoy.** An optional Slack liaison routes messages
  between people and agents; routine sends go out on their own, the rest wait for approval.
- **Run the clan from Orca.** The [Clan plugin](orca-plugin/README.md) shows every dwarf
  across your Orca workspaces in a pixel-art hall in Orca's right sidebar: who needs you, who is
  working, what each last said. Reply in place or start a new dwarf in a fresh worktree; it reads
  Orca directly, so Stronghold needn't run. `just orca-plugin` loads it. To delegate from Orca,
  run [the King as an Orca bot](docs/orca-king.md).
- **Share context.** Search and read the Ledger, load role instructions from the
  playbook, or use Stronghold's MCP tools from your own agent chat.

## How it works

**Orca runs the agents.** Stronghold reads Orca's runs and terminals through the
`orca` CLI and watches Claude session transcripts for additional state. The hold
is a view of that work; selecting a dwarf connects you to its existing terminal.

**MCP connects your chats.** The `stronghold mcp` stdio server exposes clan status
and controls to Claude Code, Codex and other MCP clients. Live dashboard tools
connect to the running app through a local Unix socket. See the
[MCP reference](docs/mcp.md) and [control API](docs/control-api.md).

**The playbook gives the clan shared rules.** Markdown files in
[`playbook/`](playbook/README.md) describe coordinator, worker, attendant, Envoy
and Lorekeeper roles. Stronghold serves them directly from disk through MCP and
the CLI, even when the dashboard is closed.

## Quick start

With Orca, Rust/Cargo 1.95 or newer, Apple's command line tools, Python 3 and `just`
installed, run this from the repository root:

```bash
just install
```

Open **Stronghold** from `~/Applications`, keep Orca running, and select a dwarf.
After installing an update, quit and reopen Stronghold to use the new build.

See **[SETUP.md](SETUP.md)** for prerequisites, first launch, Claude Code and Codex
MCP connections, configuration and troubleshooting.
