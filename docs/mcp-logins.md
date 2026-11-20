# Stronghold MCP logins

In Settings → MCP servers, use **Log in** on an HTTP row. Stronghold discovers the
server's OAuth endpoints, registers its own public client and opens a PKCE login in
your browser. A successful login triggers an authenticated tool-list probe. **Log
out** revokes the refresh token (or access token) when supported, then removes Stronghold's local login.
A revocation failure is shown even when local logout succeeds.

Only public dynamic client registration with PKCE S256 is supported. Metadata and
OAuth requests do not follow redirects. HTTPS is required except for literal
`127.0.0.1` HTTP resources, whose endpoints may also use loopback HTTP.

## Header helper

```sh
stronghold mcp-headers example --url https://mcp.example.com/mcp
```

The helper works with the app closed and writes exactly one JSON object containing
`Authorization` on success. Claude can supply the URL through
`CLAUDE_CODE_MCP_SERVER_URL`; conflicting explicit and environment URLs fail closed.
Codex requires the explicit `--url` because its helper environment is restricted.
CLI configuration wiring is a separate step; logging in does not edit either config.

| Exit | Meaning | stdout |
| --- | --- | --- |
| 0 | Header available (possibly with a safe persistence warning on stderr) | Header JSON |
| 2 | Login missing, unusable, expired without refresh, or definitively refused | Empty |
| 1 | Keychain unavailable, timeout or another operational failure | Empty |

A running app receives a best-effort signal on exit 2 and notifies once per login
failure episode. Clicking it opens MCP settings. A successful login resets the
episode. Intentional logout suppresses alerts until the next login. A locked or unavailable Keychain does not trigger a login alert.

The canonical URL, including path and trailing slash, binds the login. URLs with
userinfo, query strings or fragments are rejected. The Codex URL argument protects
against accidental mismatch; a user able to edit the configuration can also edit
that argument. This is not a security boundary against the same local user.

## Storage and refresh

Tokens live only in macOS Keychain service `Stronghold MCP`. Private non-secret
metadata and locks live in the platform data folder's `Stronghold MCP` directory,
independent of `STRONGHOLD_DATA_DIR`. No client credential stores are read.

`/usr/bin/security` receives secret JSON as hex through stdin, never command-line
arguments. Its interactive command buffer limits the entire encoded command to
less than 4096 bytes, leaving roughly 2 KB for JSON. Oversize writes fail before
mutation; there is no plaintext fallback. New items trust `/usr/bin/security`;
updates preserve that ACL instead of asking to change it.

Refresh begins when remaining lifetime is below `min(120 seconds, lifetime / 2)`.
An unknown server expiry gets a 30-second local reuse window, not an inferred
server lifetime. A per-login file lock serializes refresh across processes. A
still-valid token can be served immediately while another process refreshes.

Before refresh, a fresh write-check proves Keychain writability. The helper reserves
HTTP and save time within its nine-second budget. After a valid refresh response it
always attempts persistence and returns the new access token, even if saving fails.
A screen lock or storage failure after server-side refresh rotation can still lose
the new refresh token; the warning is real and a later login may be required. The
helper never deletes credentials. Definitive refusal records a flag to prevent
repeated refresh attempts; a failure to save that flag is reported on stderr; explicit Log out owns deletion.

## First real login (Karl)

After the coordinator merges and you install/reopen Stronghold, log in to Sentry,
Linear and Cloudflare Observability from their HTTP rows. Confirm the browser's
requested resource/scopes and approve consent yourself. Check Connected and the
tool count after each return. Record each server's displayed token lifetime (the returned `expires_in`) for the
rollout review without copying any token or authorization code. Unknown expiry is
shown explicitly; record that if the server omits the field.

Codex may cache an initial helper failure for the life of its connection, including
when a session starts while the screen is locked. Reconnecting after unlocking may
be necessary. The CLI wiring rollout must explicitly decide whether to accept this
behavior; this implementation does not add a token server to work around it.

## Developer checks

Normal tests use memory or temporary fake stores and a local fake authorization
server. They never invoke the production helper or use the production Keychain
service. `cargo test --lib keychain_create_update_and_readback -- --ignored --nocapture` is a manual,
unlocked-desktop check using a random `Stronghold MCP Test …` service; it removes
its own dummy items on completion. The ACL names only `/usr/bin/security`, which performs every access.
The separate ignored `keychain_persist_across_rebuild` test retains a dummy item
between its create and verify stages; rebuilding the test executable between stages
checks that the new caller can read the same item. It then deletes that item.
Both stages require `STRONGHOLD_MCP_TEST_SERVICE="Stronghold MCP Test <random hex>"`;
set `STRONGHOLD_MCP_TEST_STAGE=create` for creation and `verify` for cleanup. Headless panel evidence is
produced by `cargo run --example mcp_logins -- --shot <png> [--light] [--narrow]`.
The second `-actions.png` capture follows clicks on Log in and Log out.
