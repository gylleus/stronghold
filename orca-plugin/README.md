# Clan: the clan inside Orca

An Orca plugin that shows every dwarf across your Orca workspaces in one place, without
Stronghold:

- **The hall:** a pixel-art strip with every live dwarf, animated by state. Dwarves waiting on you
  wave under a `!`; working dwarves hammer at an anvil; finished ones rest their hammer. Hover
  for the name, click to select, double-click to jump to the dwarf.
- **The list:** Needs you, Working, Finished and Resting. Each dwarf shows its repo, agent, how
  long it has been in that state, what it is doing or last said, and its PR with checks. Click
  to select it, double-click to open its terminal (or its workspace when it has none).
- **Reply:** a box at the bottom sends text to the selected dwarf's prompt.
- **New dwarf:** pick a repo, an agent and a name (one is suggested), write the kickoff, and the
  plugin creates a worktree named after the dwarf and starts the agent there with your prompt.
- **Status bar:** how many dwarves need you.

Everything is drawn in the panel. The worker reads `orca worktree ps --json` when an agent's
status changes, and every 4 seconds, then sends the panel a few KB of JSON when the clan changes.

For delegation, run the King as an Orca bot: see [docs/orca-king.md](../docs/orca-king.md).

## Load it

```sh
just orca-plugin        # orca plugin dev load orca-plugin; approve the fingerprint it prints
```

Then open **Clan** (hammer icon) in Orca's right sidebar.

## Files

- `orca-plugin.json`: the manifest (panel, status bar item, events, capabilities).
- `src/worker.ts`: reads the clan from Orca and runs focus, reply and new dwarf.
- `src/hall.html`, `src/hall.ts`: the panel.
- `src/sprites.ts`: the pixel dwarves, one look per name, the coat in its agent's colour.
- `src/protocol.ts`: the panel ↔ worker contract.
