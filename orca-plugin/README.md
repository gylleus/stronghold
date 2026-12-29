# Stronghold for Orca

An Orca plugin that brings Stronghold into Orca: the live pixel-art hold in Orca's right
sidebar, who needs you, and a message box for the selected dwarf. Stronghold keeps running in
the background and does all the work; you don't need to open its window.

## Use it

1. Install Stronghold (`just install`) so the running app can draw its hold for Orca.
2. Load the plugin: `just orca-plugin`, then re-run the `--approve` command it prints. It runs
   as you (Orca's `trusted-worker` profile), so Orca asks once.
3. Open **Stronghold** (the hammer) in Orca's right sidebar.

If Stronghold isn't running, the plugin starts it hidden (`open -g -j`). The status bar item
shows how many dwarves need you; clicking it starts Stronghold if it is down.

In the panel:

- **Click a dwarf** to select it and jump to its terminal in Orca.
- **Drag** to pan, **scroll or pinch** to zoom, **hover** for the dwarf's tooltip.
- **The top strip** lists who needs you; click a name to jump to its terminal.
- **The message box** types into the selected dwarf's terminal and presses Enter.

## How it works

```
Orca panel (src/hold.ts)  ──plugin.request──▶  worker (src/worker.ts)  ──control.sock──▶  Stronghold
   canvas, input                                 relays, terminal.focus                    hold_frame
```

- Stronghold draws a second hold offscreen on its GPU, with its own camera, fed the same clan
  and effects as the window's, and answers each `hold_frame` request with a PNG
  ([control API](../docs/control-api.md#hold_frame)). It frees that hold after two minutes
  without requests.
- The panel asks for the next frame as soon as one is drawn while you interact, and about
  eight times a second otherwise, sending the pointer events it saw since the last one. A
  sidebar frame takes about 15 ms in Stronghold.
- The worker polls `status`, `agents` and `attention_queue` every few seconds for the status bar
  and the needs strip, and focuses terminals with Orca's `terminal.focus`.

## Limits

- Right clicks aren't forwarded: the context menu's actions (close, whip, park) open dialogs
  in Stronghold's window. Use Stronghold's window or its MCP tools for those.
- Keyboard shortcuts in the hold (Cmd+], j/k) don't reach Stronghold.
- Plugin frames have no microphone, so voice stays in Stronghold.

## Develop

`orca plugin dev watch orca-plugin` reloads on save and streams the logs. To point a dev copy at
a test Stronghold (one started with its own `STRONGHOLD_DATA_DIR`):

```sh
orca plugin dev request orca-plugin stronghold.socket --data '{"path":"/path/to/control.sock"}'
```

An empty `path` goes back to the default socket. `orca plugin shot local.stronghold --panel hold`
saves a picture of the panel.
