# Dwarf Messages: three clickable directions

Open [mockups.html](mockups.html#design=c&dwarf=dvalin&theme=dark) directly in a browser. It is a single offline file; no server or network is needed. [Compare A, B and C](shots/overview.png).

| Design | How to answer |
| --- | --- |
| A · Inbox | Open a waiting thread, answer, then choose **Next**. |
| B · Stream | Use an option directly, or select a question chip / **Reply** before typing. Click a quote to isolate its thread. |
| C · Now and before · recommended | Answer in the open card. Finished threads unfold below it. |

Replies, drafts, attachments and needs counts share one in-memory model across the three renderers. **Reset** restores all four dwarves; reloading also starts fresh. The bottom **Write to…** field starts a new thread, with a small “New thread” label. Focus a question card and press **1** or **2** to choose; **Enter** sends and **Shift+Enter** adds a line. Paperclip menus, file selection, file paste/drop, image enlargement, todo actions, ghost memory and revival all work locally.

The initial global count is **2 need you**, matching the two specified open Dvalin items. The brief's illustrative “3 need you” would disagree with its data and the shared-count requirement. Tova's unanswered question never contributes to that count. Sending an answer updates Dvalin's current status and keeps the previous wording in history.

## Links and screenshots

The fragment accepts `design=a|b|c`, `dwarf=dvalin|dagny|orrin|tova`, `theme=dark|light`, optional `frame=pane`, and the instantaneous demo states `show=replying|answered|history`. UI choices update the fragment; arbitrary composed text and attachments remain local to the current page.

- [C, reply drafted](mockups.html#design=c&dwarf=dvalin&theme=dark&show=replying)
- [C, answer received](mockups.html#design=c&dwarf=dvalin&theme=dark&show=answered)
- [C, history expanded](mockups.html#design=c&dwarf=dvalin&theme=dark&show=history)
- [Tova's history](mockups.html#design=c&dwarf=tova&theme=dark)
- [Whole window](shots/c-window.png) · [Mobile](shots/c-mobile.png) · [Light](shots/c-dvalin-light.png)

`shots/` contains the six requested states for each design, Dagny, light mode, the whole window, mobile and the side-by-side overview. Pane captures use 560 × 1280 CSS pixels; window 1440 × 900; mobile 390 × 844. All are rendered at 2× and quantized to 256 colours without dithering using the repository's `docs/design/quantize.py`.

## Build and verification

Edit `mockups.src.html`; `build.py` inlines the bundled subset fonts, Forge token CSS and 60 KB cropped WebP backdrop into `mockups.html` (about 445 KB). `assets/` includes the fonts' licences. No remote font or image URLs are used.

```sh
uv run --with fonttools --with brotli --with pillow python docs/design/dwarf-messages/build.py
uv run --with playwright python docs/design/dwarf-messages/verify.py
uv run --with pillow python docs/design/dwarf-messages/compose_shots.py
uv run --with pillow python docs/design/quantize.py docs/design/dwarf-messages/shots
```

The browser must already be installed for Playwright. `verify.py` always launches headlessly and accepts an optional `PLAYWRIGHT_CHROMIUM_EXECUTABLE` environment variable. `--shots-only` refreshes captures without rerunning the interaction suite.

This dispatched branch predates Forge. The reference screenshots, tokens, component kit, icon code points and font originals were read from `/Users/gylleus/repo/saker/myrstack` without changing that checkout. To refresh embedded assets from a checkout containing those files:

```sh
uv run --with fonttools --with brotli --with pillow python docs/design/dwarf-messages/build.py --reference-root /path/to/stronghold
```

The configured headless DevTools browser could read the file and inspect the console/network, but refused screenshot writes because this worktree is outside its configured roots. Headless Playwright captured the committed images. The quantizer was run from that same reference checkout because this branch does not contain it.

`verification.json` records the successful interaction matrix: all three designs in dark/light at desktop/mobile sizes; shared replies and counts; keyboard choices/newlines; file selection and browser paste/drop events; screenshot attachment and enlargement; copy/run/done; stream quote filtering; graveyard memory/revival; idle/working delivery timing; URL demo states and Chat/Screen. No external network requests or console warnings/errors were observed. OS clipboard image insertion is implemented through the browser's standard paste event; automated paste/drop checks supply real `File` objects to those events.

Edda Glassroot performed the requested fresh-eyes headless review at 1440 and 390 pixels. Findings fixed: switching from Stream no longer carries its bottom scroll into A/C; redundant metadata was removed from C; general composition gets a stable new-thread label; Dvalin's current status now reflects remaining requests. Each committed screenshot was visually inspected against the Forge terminal and component references.

## Deliberate limits

This is a design prototype. Open in Orca, external links, overflow controls and Run in terminal show local explanations rather than opening applications or performing real work. Chat is the requested static noise sample; Screen is a placeholder. Replies and ghost memory are scripted, and nothing persists across reload. No Rust changes, app restart, ticket, PR, merge or push; Rust build gates do not apply to this isolated HTML artifact.

— Frode Mockhammer, Karl's AI agent
