# Files in Stronghold

Click a file or folder path in a report, status summary, chat message, agent detail, notification,
terminal screen, or scrollback to read it inside Stronghold. The **Files** button also
accepts a pasted path. The reader fills the main window below the toolbar; **Back to
Hold** restores the existing dock arrangement. **Pop out** uses Stronghold's existing
native pane windows, including their Dock back button and saved geometry.

Press **⌘⇧H** (Command–Shift–H) for Hold and **⌘⇧F** (Command–Shift–F) for Files.
These shortcuts work while typing and from popped-out panes; they raise the relevant
window when needed. Both appear in keyboard help and the command palette and can be
changed in Settings → Keyboard.

**Tabs** keep different reports, images, and folders open together. Links from agent
messages open a tab or focus an existing one for that path. Folder clicks navigate
inside the current tab; Command-click, middle-click, or **Open in new tab** in the
filename menu opens a separate tab. Use **+ Tab** or Command–T for a blank tab, **×**
or Command–W to close it, and Control–Tab / Control–Shift–Tab to switch tabs. The last
tab closes to an empty reader, never the app window. Tabs are kept for this launch;
recent paths remain saved between launches. At most twelve tabs can be open.

Each tab remembers its navigation history, document scroll position, image zoom,
and folder filter, selected file, hidden-file setting, and scroll position. Back
and Forward restore that context. In the main Files view or its pop-out,
Command–[ / Command–] navigate history and Command–Up opens the parent folder.
Arrow keys select folder entries and Enter opens the selection; text inputs keep
their editing keys. The **?** menu lists these shortcuts. Existing configurable
Hold/Files switching shortcuts retain priority.

Breadcrumbs jump to parent folders; **…** reveals earlier ancestors in long paths.
The optional **Folder sidebar** previews siblings without repeatedly navigating
Back. It is resizable and appears when the content area is at least 640 points wide;
narrow windows retain the full-width preview. Images support **− / +** zoom from
10% to 800%, plus drag-to-pan and scrolling.

The active tab watches its file or folder and refreshes automatically, including
files saved through atomic replacement. Reloads keep the current reading position
and keep the old content visible until the new read finishes. Watch failures show
a message and leave manual Reload available. Inactive tabs retain their places
and histories, release decoded content and watches, and reread when selected.

This full-width reading view avoids adding another narrow column to the Hold. It
reuses the chat CommonMark renderer and the native pane-window lifecycle rather than
introducing a browser or a second Markdown implementation.

- Folders: a read-only explorer, sorted with folders first and then by name. Click a
  file to preview it or a folder to browse it. **Back**, **Forward**, and **Up** navigate
  within Files; Up also returns from a file preview to its containing folder. Filter
  names and use **Show hidden files** to include dotfiles. Reload refreshes the listing.
  Listings are non-recursive and capped at 5,000 entries, with a message when truncated;
  filtering then covers only the loaded subset. Links are labeled and followed only
  when clicked. Missing or inaccessible targets show an error; special files stay inert.
- Markdown (`.md`, `.markdown`, `.mdx`, case insensitive): headings, lists, blockquotes,
  tables, emphasis, links, and monospaced code blocks. Images appear as labeled links;
  local image links open the image preview when clicked. Images are not fetched automatically.
- PNG, JPEG, GIF, WebP, BMP, TIFF, and ICO: native image previews, detected by content.
  **Fit image** preserves the aspect ratio; **Actual size** allows scrolling around
  large screenshots. Animated and multipage files show the first frame or page.
  SVG remains plain source text.
- HTML (`.html`, `.htm`, `.xhtml`, case insensitive): an explicit file open sends the
  document to the default web browser, which handles its layout, CSS, and scripts.
  Stronghold keeps a tab with **Open in browser** and an inert **Source** view. Reloads,
  automatic refreshes, history navigation, and tab switches never relaunch the browser.
  A `:line` link opens source directly. Missing and special files never launch a browser.
  Oversized or non-UTF-8 HTML can still open in the browser; its source view explains
  the display limit. The native egui UI has no HTML/CSS engine, so this fallback avoids
  adding an embedded webview and keeps active HTML outside Stronghold.
- Other UTF-8 text and source code: monospaced, numbered lines. A
  `:line` or `:line:column` suffix opens source view at the line (columns are ignored).
- The last twelve files or folders are saved between launches. **Reload** rereads the current
  file. **Reveal in Finder** and **Open in default app** require an explicit click.
- Relative Markdown links resolve beside the open document; agent Markdown links use
  the sending dwarf's worktree when available. HTTP(S) links open the default browser
  only when clicked. Stronghold never executes file content or renders HTML/scripts internally.
- Reads and parsing happen off the UI thread. The reader accepts regular UTF-8 files
  up to 512 KiB and 10,000 lines, with Markdown nesting capped at 64. Missing, binary,
  oversized, and special files show a message. Images have separate limits of 20 MiB
  encoded, 16 megapixels, and 8192 pixels per side (or the renderer’s lower texture
  limit). Malformed images show a decoding error. Source rows are virtualized, Markdown
  is parsed once per load, and stale reads cannot replace a newer navigation.

Paths with spaces should be quoted, backticked, percent encoded in a `file://` URL,
or used as an angle-bracket Markdown destination: `[report](</tmp/My report.md>)`.
Bare whitespace ends an unquoted path. Trailing prose punctuation is excluded while
balanced filename brackets are preserved. Local `file://localhost/…` URLs work;
remote file hosts and executable URL schemes stay inert.

Detection follows the installed Orca helpers in
`Orca.app/Contents/Resources/app.asar.unpacked/out/shared/`:
`terminal-markdown-file-links.js`, `terminal-file-uri-link.js`, and
`explicit-file-link-target.js`. Stronghold opens local targets in Files; HTML documents also request the default browser
on explicit open. The egui macOS browser backend selects the browser registered for HTTPS,
even when the target is a local file URL, rather than the default HTML editor.

## Verification

```sh
cargo fmt --check
cargo clippy --all-targets
cargo test
cargo run --example file_viewer -- docs/assets/tests/file-viewer
```

The example uses `examples/support/headless.rs`: an offscreen wgpu target with no
window or browser. It renders the real reader with fixtures under `tests/fixtures/files`.

- [HTML browser fallback, desktop](assets/tests/file-viewer/html-desktop.png)
- [HTML browser fallback, narrow window](assets/tests/file-viewer/html-narrow.png)
- [Inert HTML source](assets/tests/file-viewer/html-source.png)
- [Tabs and folder sidebar, desktop](assets/tests/file-viewer/tabs-desktop.png)
- [Tabs, narrow window](assets/tests/file-viewer/tabs-narrow.png)
- [Image zoom](assets/tests/file-viewer/image-zoom.png)
- [Folder explorer, desktop](assets/tests/file-viewer/folder-desktop.png)
- [Folder explorer, narrow window](assets/tests/file-viewer/folder-narrow.png)
- [Rendered report, desktop](assets/tests/file-viewer/report-desktop.png)
- [Rendered report, narrow window](assets/tests/file-viewer/report-narrow.png)
- [Image preview, desktop](assets/tests/file-viewer/image-desktop.png)
- [Image preview, narrow window](assets/tests/file-viewer/image-narrow.png)
- [Actual-size image with scrolling](assets/tests/file-viewer/image-actual-size.png)
- [Source and line link](assets/tests/file-viewer/source.png)
- [Missing file](assets/tests/file-viewer/missing.png)

Install from the main checkout with `just install`, then reopen Stronghold.
