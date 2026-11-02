# Headless browser QA

Browser QA uses a headless, isolated Chrome DevTools MCP session. Desktop windows require
an explicit request from the user for that session. An unavailable tool or login is a blocker,
not a reason to launch a visible browser or switch to Orca's embedded browser.

## Machine setup

Karl's Claude and Codex configurations use the same locally installed server:

- Node: `~/.nvm/versions/node/v22.22.1/bin/node`
- Package: `~/.local/share/qa-browser/node_modules/chrome-devtools-mcp` (pinned to `1.12.0`)
- Entry: `build/src/bin/chrome-devtools-mcp.js`
- Arguments: `--headless --isolated --no-usage-statistics --no-performance-crux`

The config stores **absolute paths** for both Node and the entry point. This avoids depending
on an interactive shell's nvm/PATH or an npm download at session startup. Reconnect the MCP
server or start a fresh agent session after changing its launch configuration; running servers
retain their old settings. `~/.config/cd4a/config.json` also sets `headless` and `isolated` to
`true` for direct launches of compatible Chrome DevTools MCP versions.

To reinstall the pinned package:

```sh
npm install --prefix "$HOME/.local/share/qa-browser" --save-exact --no-fund --no-audit chrome-devtools-mcp@1.12.0
```

Update the absolute Node path in both `~/.claude.json` and `~/.codex/config.toml` if that Node
installation is removed. Back up those files first; change only the browser MCP definition.

## Evidence workflow

1. Use `new_page` on the real preview URL. Keep its page ID for subsequent calls.
2. Use `emulate` with `viewport: "1440x1000x1"`, then `"390x844x1,mobile,touch"`.
   Set the relevant color scheme in the same call when checking themes.
3. Take a snapshot and exercise the changed interaction. Read `list_console_messages` and
   `list_network_requests`; use `get_network_request` to inspect failures and response status.
4. Use `take_screenshot` at both sizes before and after the change. Save artifacts inside the
   worktree and inspect the images. If the MCP client does not advertise workspace roots,
   this server permits file writes only under the OS temporary directory: capture to a path
   from `mktemp -d`, then copy the PNG into the worktree. Keep that path restriction enabled.
5. Attach screenshots and report the preview URL, console/network findings and any blockers.
   An isolated profile has no login state. Never borrow a personal profile or claim verification
   from an authentication page; request an approved test session when needed.

## Explicit visible-browser opt-in

Only after Karl asks, use a **session-specific** MCP launch override with the same absolute Node
and entry paths, replacing `--headless` with `--headless=false` and retaining `--isolated`.
Keep the saved configurations headless. Close that disposable session after the requested check.
The local investigation scripts that expose `QA_BROWSER_HEADED` accept
`QA_BROWSER_HEADED=1 node investigation/<script>.cjs` for the same explicit opt-in;
otherwise they run headless. `make open-ui` is a manual opt-in for the load-test dashboard;
`make start-load` only prints its URL.

Configuration references: [Chrome DevTools MCP options](https://github.com/ChromeDevTools/chrome-devtools-mcp/blob/main/docs/configuration.md)
and [Codex MCP configuration](https://developers.openai.com/codex/mcp/).
