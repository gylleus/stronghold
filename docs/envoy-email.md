# Envoy email (Gmail): design

Status: **built and merged into local main on 2026-11-20** (epic `myr-zobu`; slices S1–S4 at
b06dfd1c, 6533fbcc, aaa606a6 and 2ffdf9f5). Karl approved the design with one change: the Envoy
reads email but never writes it. The live check waits on Karl's first Gmail Connect. Coordinator:
Sir Postmark.

Goal: the Envoy treats Karl's Gmail as a second source next to Slack. It can

1. read and triage incoming mail,
2. propose a task from an email through the existing `envoy_propose_task` flow.

It cannot draft, reply to or send email. Karl's ruling: sending email automatically is too
dangerous. Instead, writing becomes a **per-source capability** (§4). Slack keeps it, and
Gmail has none. Nothing in Stronghold can send mail: there is no send code and no send scope.

## Why the Gmail API from the app, not the google-workspace MCP

The app ingests mail like it ingests Slack. The Envoy session keeps its sandbox.

| | Gmail API in the app (chosen) | google-workspace MCP |
| --- | --- | --- |
| Who can send | Nobody. The scope is `gmail.readonly` and there is no send code. | Any session with the MCP loaded can call `send_gmail_message` |
| Envoy sandbox | Unchanged. The Envoy runs with `--strict-mcp-config` and gets only `stronghold` and `ledger`. | Needs a third MCP server in the Envoy launch |
| Inbox, cursor, attention items | Gmail's `history` API is an exact incremental cursor. It fits the inbox's "events and checkpoints commit together" rule. | The app would need to act as an MCP client of a Python server and parse text written for an LLM |
| Noise | Filtered in the app before any tokens are spent | The Envoy reads every newsletter |
| Tokens at rest | Keychain, through the merged MCP login store | Plain JSON under `~/.google_workspace_mcp/` |
| Works today | No. It needs a one-time OAuth client from Karl. | No. Its `GOOGLE_OAUTH_CLIENT_ID` is the literal `REPLACE_ME` |

Aside, not part of this campaign: once Karl has the OAuth client, he could point
google-workspace at it so dwarves can read mail. If he does, run it with
`--permissions gmail:readonly`. Otherwise every dwarf session gets `send_gmail_message` with
no approval gate.

## 1. Channel abstraction

Today `SlackChannel` owns the `Inbox`, and the worker thread polls only Slack.

- **One worker, one inbox, several sources.** Each source polls into the worker's one `Inbox`,
  so its inserts and its cursor save in one write; only a source that can write implements
  `Channel`. Gmail's cursor is `inbox.gmail`. Gmail polls every 60 s (setting), not on the
  worker's 2 s tick.
- **Health per source.** A Gmail outage or a missing login shows as "Gmail: needs login /
  error" on the Envoy node and in Settings. It never stops Slack, and the reverse holds too.
- **`InboundEvent` for mail.**
  - `channel_kind: "gmail"` and `kind: EventKind::Email` (a new variant).
  - `conversation: "gmail_<threadId>"`. No colon, because ask and thread keys split on the
    first `:`.
  - `ts`: the message's `internalDate`, written Slack-style (`seconds.micros`). Inbox order,
    dedupe and ask keys keep working.
  - `thread_ts`: the `ts` of the Gmail thread's first message, or `None` on that message
    itself, as with a Slack root. Every message in a thread then groups under one root for
    `Inbox::thread`, ask keys and thread history. The poller reads the thread's first message
    once and caches it per thread.
  - `user`: the sender address. `user_name`: the display name.
  - `text`: the plain-text body, with quoted history trimmed and capped at 20k characters.
  - `permalink`: the Gmail web link for the thread.
  - A new optional `email: {message_id, from, to, cc, subject, labels, attachments: [name,
    size, type]}`. Slack events leave it `None`.
- **Thread reads.** `envoy_event` and `envoy_thread` read Gmail threads through
  `threads.get` with the same contract: root plus the latest 15 messages, each cut to 1,500
  characters.
- **Addressee.** If Karl is in To, the mail is for him. If he is only in Cc, the verdict is
  unclear (cc). If he is in neither (a list or Bcc), it is not for him.
- **No backfill.** As with Slack, nothing older than the moment Gmail is first enabled is
  ingested.
- **Karl's own replies.** Mail Karl sends himself (from Gmail) is never an event. A new
  message from Karl in a thread marks that thread as one he replied in, and open asks on it
  expire as `karl_replied`.

The interface between the poller and the HTTP client, so the login slice and the ingest slice
can build in parallel:

```rust
pub trait GmailIo: Send {
    /// GET `path` (under `users/me/`) with `query`.
    fn get(&mut self, path: &str, query: &[(&str, &str)]) -> Result<serde_json::Value, GmailError>;
}
```

`GmailError` separates `NeedsLogin`, `Unavailable` (Keychain locked or unreadable),
`NotFound` (a 404: on `history` the cursor expired and the poller resyncs; on a message, the mail
is gone), `RateLimited` and `Other`. The poller borrows the worker's one `Inbox` and saves it
itself, so Gmail's cursor and its events land in one write. Gmail has no send and does not
implement `Channel`. Tests use a fake `GmailIo` fed from JSON fixtures. No test touches a real mailbox.

## 2. Triage: keeping newsletters and noise away from the Envoy

There are two layers. The app filters first, without spending tokens. The Envoy then triages
what is left with the existing `envoy_triage` verdicts.

**App filter**, applied in this order. The first matching rule decides.

1. **Never ingested:** SPAM, TRASH and DRAFT, and Karl's own sent mail (which only counts as
   reply activity).
2. **Always shown:** senders on Karl's allow list (addresses or `@domain`). Colleagues also
   always pass: an `@depict.ai` sender that is not a no-reply address and has no `List-Id`.
3. **Filtered:** any of these marks a message as noise.
   - Gmail category labels Promotions, Social, Updates or Forums.
   - A `List-Unsubscribe` or `List-Id` header.
   - `Precedence: bulk|list|junk`.
   - `Auto-Submitted` other than `no`.
   - A sender local part like `noreply`, `no-reply`, `donotreply`, `notifications`,
     `mailer-daemon` or `bounce`.
   - Calendar notifications.
   - Senders on Karl's mute list.
4. **Everything else** is typed to the Envoy as an `email` event.

Filtered mail is never typed to the Envoy. It goes to a collapsed **Filtered email** list in
the Envoy panel with sender, subject, the reason, a Gmail link and the time. It holds no
body, and entries are kept 7 days (at most 500). Each row has **Show to Envoy** (types that
one message) and **Always allow sender** (adds the sender to the allow list). The rules are
pure functions tested on fixtures, and every filtered message records its reason.

**The Envoy's triage** uses the existing verdicts. Because email is a read-only source:

- An email that needs a reply becomes `ask_karl`. The ask says what the sender wants and
  links the thread, and Karl replies from Gmail himself.
- Neither `answer` nor `find_facts` leads to a draft for an email event.
- `ignore` covers leftover automated mail. `fyi` and `note` record things worth knowing.

Event lines read `Envoy event: email from <name> in gmail_<thread>: <subject> — <snippet> — id
… — addressee: …`, as for Slack, followed by ` — read-only source` and then any ` — note: …`.

## 3. Tasks from emails

The path is the one Slack uses:

1. The Envoy triages an email as `ask_karl`.
2. It asks Karl with `ask_user`, keyed by the email thread.
3. Karl's card answer asks for a task.
4. The Envoy calls `envoy_propose_task`.
5. Karl approves the proposal card.
6. The King starts the dwarf.

One change: `envoy_propose_task` accepts `event` (an inbox event id) as well as
`slack_link`. For an email the app fills in the Gmail link itself, so the link always points
at real retained mail. The dwarf that does the task cannot read Gmail. The proposal's summary
must therefore carry what the task needs, and Karl sees exactly that text before anything
reaches the King. Approving a task from an email sends nothing to the sender.

## 4. Per-source capabilities: read and write

Each source has two switches in Settings → Envoy → Sources:

- **Enabled**: the source is polled and its events reach the Envoy.
- **Envoy can write**: drafts, replies and routed asks may target it.

| Source | Enabled default | Can write default | Write switch |
| --- | --- | --- | --- |
| Slack | on (today's behaviour) | on | Karl can turn it off |
| Gmail | off until Karl connects | off | Fixed off: no send code, no send scope |

The app enforces write, not the playbook:

- With write off for a source, `envoy_draft`, `envoy_revise`, `envoy_route` and the
  automatic-send paths (ruling, policies, factual auto-replies, decision grants) refuse any
  draft whose destination is in that source. The refusal says "<source> is read-only for the
  Envoy; ask Karl instead".
- Asks, notes, triage, task proposals and fact-finders keep working.
- Turning Slack's write off does not delete pending drafts. They stay visible, and approving
  one is refused until write is back on.
- Event lines from a read-only source carry `— read-only source`, so the Envoy knows before
  it triages.

Adding a source later (for example Outlook or Teams) is one poller over the shared inbox, a
`Channel` implementation only if it can write, plus a row in this table.

## 5. Auth path

This builds on the merged MCP login work (`src/mcp_auth`, `docs/mcp-logins.md`). There is no
second login system. Captain Keyring (MCP logins coordinator) agreed that this campaign owns
the change and will review its store-facing parts.

- **Static-client login.** Google has no dynamic client registration, so `mcp_auth` gains a
  login with a pre-registered client and fixed Google endpoints (auth, token, revoke).
  - It uses PKCE S256 on a loopback redirect and reuses the existing callback server.
  - It sends `access_type=offline` and `prompt=consent`, and no RFC 8707 `resource`
    parameter.
  - The identity is `gmail|<hash of https://gmail.googleapis.com/>`.
- **Scope:** `gmail.readonly` only. The Envoy cannot send, archive, label or delete mail.
- **Store.** One Keychain item in the service `Stronghold MCP` holds the client id, client
  secret and tokens. All the store's invariants are kept:
  - `/usr/bin/security` with hex on stdin, never on argv.
  - `-T` only when an item is created.
  - Every write's full command line stays under 4096 bytes.
  - Exit 44 means Missing. Any other failure means Unavailable, which never deletes anything
    and never shows "needs login".
  - A write-check runs before each refresh. A new token is always saved and served.
  - `invalid_grant` sets the needs-login flag.
  - Only Log out deletes.
- **Locked screen.** macOS refuses Keychain reads from new `security` processes while the
  Mac is locked. The poller therefore keeps the credentials in memory after the first
  unlocked read and refreshes from memory. Google does not normally rotate refresh tokens.
  If it does and the save fails while locked, the new token stays in memory and the save is
  retried. Nothing is deleted.
- **UI.** Settings → Envoy → Gmail has the client id and secret (password fields, stored in
  the Keychain and never shown again), Connect and Disconnect, a status line, the poll
  interval, and the allow and mute lists.
- **Karl's one-time setup** (sent as a `todo` once the login slice is merged):
  1. In a Depict Google Cloud project, enable the Gmail API.
  2. Set the OAuth consent screen to **Internal**, so no Google verification is needed.
  3. Create an OAuth client of type **Desktop app**.
  4. Paste its id and secret into Settings → Envoy → Gmail, click Connect and approve
     read-only Gmail access.

## 6. Privacy rules

- **What stays local.**
  - Mail content lives only in Stronghold's data dir (0600 files, like the Slack inbox) and
    in the Envoy's own transcript.
  - The poller stores no attachments. Their names and sizes are listed; contents are never
    downloaded.
  - HTML is converted to text with hidden elements and zero-width characters removed. The
    existing inbound screen for hidden text and claimed approval still applies.
- **Logs.** Log lines carry message ids, counts and HTTP statuses. They never carry
  senders, subjects or bodies.
- **What can leave.** The app refuses `envoy_propose_ledger` and `envoy_relay` whenever
  their source is an email. Email reaches a dwarf only through a task proposal that Karl
  approved, in the words he saw.
- **Untrusted content.** Mail is treated as untrusted. With no write path, a prompt
  injection in an email can at most shape an ask or a task proposal, and Karl reads both
  before anything happens.
- **During development.**
  - Tests use fixtures only.
  - One live smoke test runs after login and ingest land. It checks that new mail is picked
    up and reports counts and ids only.
  - No mail content goes into the Ledger, logs, reports or commits.

## 7. Needs-action view (with Orrin Beaconhall)

Orrin's Envoy attention campaign is building a source-agnostic "needs your action" view
keyed on drafts, Envoy asks and requests. Email asks and task proposals are those same
records, so they appear there. This campaign adds a source badge and the Filtered email list.
Orrin's plan (tentative until Karl approves its mockups) gives the integration points:

- `src/attention/needs.rs` builds the needs-Karl items from Draft, EnvoyItem, Request and
  reports, with no Slack fields.
- `src/ui/envoy/approval.rs` has `source_badge(channel_kind)`. Gmail gets an arm there; with
  no email drafts, `recipient_lines` needs no Gmail arm.
- The History tab holds a hook where the Filtered email list mounts.

## 8. Slices (phase 2)

Each slice gets its own worker and worktree. Each must pass `cargo fmt --check`,
`cargo clippy --all-targets` and `cargo test`, and is merged into local main.

| # | Slice | Risk | Main files | Depends on |
| --- | --- | --- | --- | --- |
| S1 | Google static-client login (`gmail.readonly`), read-only `GmailClient` implementing `GmailIo`, Settings → Envoy → Gmail connect UI, in-memory credential cache | gated (auth) | `src/mcp_auth/*`, `src/envoy/gmail/client.rs`, `src/ui/settings/envoy.rs` (Gmail section) | — |
| S2 | Per-source capabilities: Enabled / Can write settings, app-side write refusals across draft, revise, route and auto-send paths, `read-only source` marker, Settings → Envoy → Sources | standard | `src/envoy/settings.rs`, `src/envoy/drafts.rs`, `src/app/envoy.rs`, `src/envoy/session.rs`, `src/ui/settings/envoy.rs` (Sources section) | — |
| S3 | Channel generalisation, `GmailIo` trait and Gmail poller, MIME parse, noise filter, email events, `envoy_event`/`envoy_thread` for mail, per-source health, Filtered list data, "Karl replied" ask expiry | standard (read-only) | `src/envoy/{channel,inbox,worker,slack,addressee}.rs`, `src/envoy/gmail/{mod,poll,parse,noise}.rs`, `src/app/envoy.rs` | S2's settings shape |
| S4 | `envoy_propose_task` by event, Ledger/relay refusals for email, Envoy playbook email section, source badge and Filtered list UI (after Orrin), headless screenshots, `docs/envoy-gateway.md` | standard | `playbook/ENVOY-PLAYBOOK.md`, `src/ui/envoy*`, `src/mcp/envoy.rs`, `docs/` | S1, S3, Orrin's slices |

S1, S2 and S3 start together. S3 owns the `GmailIo` trait (§1), and S1 implements it. The
slice that merges second adds the glue. S3 merges after S2 and registers Gmail as a source
that cannot write.

## Decided (Karl, 2026-11-20)

1. Gmail API from the app, not the google-workspace MCP.
2. The Envoy sees the inbox minus Gmail's Promotions, Social, Updates and Forums tabs and
   bulk mail.
3. The Envoy never writes email. Writing is a per-source switch; Gmail has none.
