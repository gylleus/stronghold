# Dwarf Messages: three clickable directions

Open [mockups.html](mockups.html#design=c&dwarf=dvalin&theme=dark) directly in a browser. It is a single offline file; no server or network is needed. [Compare A, B and C](shots/overview.png).

| Design | How to answer |
| --- | --- |
| A · Inbox | Open a waiting thread, answer, then choose **Next**. |
| B · Stream | Use an option directly, or select a question chip / **Reply** before typing. Click a quote to isolate its thread. |
| C · Now and before · recommended | Answer in an open card. Threads with the dwarf and finished threads unfold from a row. |

The bottom **New message to Dvalin…** field starts a new thread. **Enter** sends; **Shift+Enter** adds a line. Focus a question card and press **1** or **2** to choose. **Reset** restores all four dwarves; reloading also starts fresh.

## Links and screenshots

The fragment accepts `design=a|b|c`, `dwarf=dvalin|dagny|orrin|tova`, `theme=dark|light`, optional `frame=pane`, and the instantaneous demo states `show=replying|answered|history`. UI choices update the fragment; arbitrary composed text and attachments remain local to the current page.

- [C, reply drafted](mockups.html#design=c&dwarf=dvalin&theme=dark&show=replying)
- [C, answer received](mockups.html#design=c&dwarf=dvalin&theme=dark&show=answered)
- [C, history expanded](mockups.html#design=c&dwarf=dvalin&theme=dark&show=history)
- [Tova's history](mockups.html#design=c&dwarf=tova&theme=dark)
- [Whole window](shots/c-window.png) · [Mobile](shots/c-mobile.png) · [Light](shots/c-dvalin-light.png)

## Build and verification

Edit `mockups.src.html`, then rebuild the self-contained HTML and refresh the screenshots:

```sh
uv run --with fonttools --with brotli --with pillow python docs/design/dwarf-messages/build.py
uv run --with playwright python docs/design/dwarf-messages/verify.py
uv run --with pillow python docs/design/dwarf-messages/compose_shots.py
```

Playwright needs an installed Chromium. `verify.py` always runs headlessly; set `PLAYWRIGHT_CHROMIUM_EXECUTABLE` to use an existing executable. `--shots-only` refreshes captures without the interaction suite. Results are in [verification.json](verification.json).

To refresh bundled assets, pass `--reference-root /path/to/stronghold` to `build.py` with a checkout containing the Forge design files.
