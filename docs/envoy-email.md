# Envoy email (Gmail): design

Status: **proposal, waiting for Karl's go** (epic `myr-zobu`). Coordinator: Sir Postmark.

Goal: the Envoy treats Karl's Gmail as a second source next to Slack. It can

1. read and triage incoming mail,
2. propose a task from an email through the existing `envoy_propose_task` flow,
3. draft replies that are sent **only after Karl approves that exact draft**.

Hard rule: email never auto-sends. No ruling, policy, factual auto-reply or decision grant
applies to an email draft. Every send needs Karl's click on that exact draft.

## Recommendation: call the Gmail API from the app, not through the google-workspace MCP

The app ingests mail, keeps the drafts and sends after approval, the same way it handles
Slack. The Envoy session keeps its sandbox.

| | Gmail API in the app (recommended) | google-workspace MCP |
| --- | --- | --- |
| Who can send | Only the app, after Karl's click | Any session with the MCP loaded can call `send_gmail_message`. The Envoy, which reads untrusted mail, would hold a send tool. |
| Envoy sandbox | Unchanged. The Envoy runs with `--strict-mcp-config` and gets only `stronghold` and `ledger`. | Needs a third MCP server in the Envoy launch |
| Inbox, cursor, attention items | Gmail's `history` API is an exact incremental cursor. It fits the inbox's "events and checkpoints commit together" rule. | The app would need to act as an MCP client of a Python server and parse text written for an LLM |
| Noise | Filtered in the app before any tokens are spent | The Envoy reads every newsletter |
| Tokens at rest | Keychain, through the merged MCP login store | Plain JSON under `~/.google_workspace_mcp/` |
| Works today | No. It needs a one-time OAuth client from Karl. | No. Its `GOOGLE_OAUTH_CLIENT_ID` is the literal `REPLACE_ME` (Ledger finding, still true 2026-11-20) |

Cost: roughly 1.5–2k lines of Rust (HTTP calls, MIME parse/build, poller), plus tests.
`ureq` with rustls, `sha2` and `base64` are already dependencies.

Aside, not part of this campaign: once Karl has the OAuth client, he could point
google-workspace at it so dwarves can read mail. If he does, run it with
`--permissions gmail:readonly`. Otherwise every dwarf session gets `send_gmail_message` with
no approval gate.

## 1. Channel abstraction

Today `SlackChannel` owns the `Inbox`, and the worker thread polls only Slack.

- **One worker, one inbox, several channels.** The worker owns the `Inbox`. Each source
  implements `Channel` (`poll`, `send`, `health`) and polls into that inbox, so inserts and
  the source's cursor still save in one write. Slack keeps its own cursors. Gmail stores its
  `historyId` under `inbox.cursors["gmail"]`. Gmail polls every 60 s (setting), not on the
  worker's 2 s tick.
- **Health per source.** A Gmail outage or a missing login shows as "Gmail: login needed /
  error" on the Envoy node and in Settings. It never stops Slack, and the reverse holds too.
- **`InboundEvent` for mail.**
  - `channel_kind: "gmail"` and `kind: EventKind::Email` (a new variant).
  - `conversation: "gmail_<threadId>"`. No colon, because ask and thread keys split on the
    first `:`.
  - `ts`: the message's `internalDate`, written Slack-style (`seconds.micros`). Inbox order,
    dedupe and ask keys keep working.
  - `thread_ts`: the `ts` of the Gmail thread's first message, or `None` on that message
    itself, as with a Slack root. Every message in a thread then groups under one root for
    `Inbox::thread`, ask keys and the approval card's history. The poller reads the thread's
    first message once and caches it per thread.
  - `user`: the sender address. `user_name`: the display name.
  - `text`: the plain-text body, with quoted history trimmed and capped at 20k characters.
  - `permalink`: the Gmail web link for the thread.
  - A new optional `email: {message_id, rfc822_id, from, reply_to, to, cc, subject,
    references, labels, attachments: [name, size, type]}`. Slack events leave it `None`.
- **Thread reads.** `envoy_event` and `envoy_thread` read Gmail threads through
  `threads.get` with the same contract: root plus the latest 15 messages, each cut to 1,500
  characters.
- **Addressee.** If Karl is in To, the mail is for him. If he is only in Cc, the verdict is
  unclear (cc). If he is in neither (a list or Bcc), it is not for him.
- **No backfill.** As with Slack, nothing older than the moment Gmail is first enabled is
  ingested.
- **Karl's own replies.** Mail Karl sends himself is never an event. A new message from Karl
  in a thread marks that thread as one he replied in. Open asks on it expire as
  `karl_replied`. Pending drafts on it show "Karl replied in Gmail since this draft".

The interface between the poller and the HTTP client (so slices 1 and 2 can build in
parallel):

```rust
pub trait GmailIo: Send {
    fn profile(&mut self) -> Result<Profile, GmailError>;             // address, historyId
    fn history(&mut self, start: u64, page: Option<&str>) -> Result<HistoryPage, GmailError>;
    fn recent_inbox(&mut self, after_unix: i64) -> Result<Vec<String>, GmailError>; // 404 fallback
    fn message(&mut self, id: &str) -> Result<RawMessage, GmailError>; // format=full JSON
    fn thread(&mut self, id: &str) -> Result<Vec<RawMessage>, GmailError>;
    fn send(&mut self, approved: &ApprovedEmail) -> Result<SendReceipt, GmailError>;
}
```

`GmailError` separates `NeedsLogin`, `Unavailable` (Keychain locked or unreadable),
`HistoryExpired` (404, resync through `recent_inbox`), `RateLimited` and `Other`. Tests use a
fake `GmailIo` fed from JSON fixtures. No test touches a real mailbox.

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

**The Envoy's triage** uses the existing verdicts, with one email section added to the
Envoy playbook:

- `answer` makes a manual draft. There is never `auto_reply`, and there are no fact-finder
  shortcuts to a send.
- `ask_karl` is for decisions.
- `ignore` covers leftover automated mail.
- `fyi` and `note` record things worth knowing.
- Do not reply to automated senders.
- Say so when a reply would reach an external domain.

Event lines read `Envoy event: email from <name> in gmail_<thread>: <subject> — <snippet>
— id …`, with the addressee and the thread note, as for Slack.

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
at real retained mail. The dwarf that does the task cannot read Gmail. The proposal's
summary must therefore carry what the task needs, and Karl sees exactly that text before
anything reaches the King. There is no acknowledgement email to the sender unless Karl asks
for one.

## 4. Draft → approve → send

1. **Draft.** The Envoy calls `envoy_draft` with `in_reply_to` set to an email event, plus
   an optional `reply_all` (default false). The app builds the envelope; the model never
   supplies addresses.
   - To is the sender's Reply-To or From.
   - With `reply_all`, the original To and Cc are added, minus Karl's own addresses.
   - Subject is `Re: <subject>`.
   - `In-Reply-To` and `References` come from the thread.
   - The draft stores `email: {to, cc, subject, thread_id, in_reply_to, references}`.
   - Any `auto_reply: true` is refused with "email always waits for Karl".
2. **Review.** The approval card shows:
   - From (Karl's address), To and Cc, with external domains marked.
   - The subject and the exact body, including the footer.
   - The quoted original, collapsed.
   - Whether newer messages have arrived in the thread since the draft was made.

   The existing feedback → `envoy_revise` loop and the inline text edit work unchanged.
   `envoy_revise` gains an optional `reply_all`. Any edit or revision needs a fresh approval.
3. **Approve and send.**
   - Karl's click records `approved_at` and `approved_by`, as for Slack. The app renders
     the MIME message from that exact revision: `text/plain` UTF-8 with RFC 2047 headers,
     built with a small builder crate rather than hand-rolled encoding.
   - The worker sends it with `messages.send` and the `threadId`. The receipt stores the
     Gmail message id.
   - Dry-run records "would have sent" and sends nothing.
   - A failed or unknown send is never retried automatically, as for Slack.
4. **Guards.** The hard rule is enforced in code and in tests, not by the playbook alone:
   - `Draft::auto_eligible` refuses every email draft, so ruling, policies,
     `auto_reply_facts` and decision grants can never schedule one.
   - `envoy_route` refuses `gmail_*` destinations, so dwarves cannot email people through
     `reach_out` in this version.
   - The Gmail send path accepts only an `ApprovedEmail`. Only the manual-approval path can
     construct one, and only when `approved_by` is set.
   - A test matrix covers ruling on/off, `auto_reply_facts` on/off, a `*` auto policy and a
     fresh decision grant. Every email draft must stay pending in all of them.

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
- **Scopes:** `gmail.readonly` and `gmail.send` only. There is no `gmail.modify`, so the
  Envoy cannot archive, label or delete mail.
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
- **Karl's one-time setup** (sent as a `todo` once slice 1 is merged):
  1. In a Depict Google Cloud project, enable the Gmail API.
  2. Set the OAuth consent screen to **Internal**, so no Google verification is needed.
  3. Create an OAuth client of type **Desktop app**.
  4. Paste its id and secret into Settings → Envoy → Gmail, click Connect and approve the
     two scopes.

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
- **Untrusted content.** Mail is treated as untrusted. The Envoy has no tool that can send,
  so a prompt injection in an email can at most produce a draft, which Karl reads before
  anything goes out.
- **During development.**
  - Tests use fixtures only.
  - One live smoke test runs after slices 1 and 2. It checks that new mail is picked up and
    reports counts and ids only.
  - The first real send is a draft to Karl's own address that Karl approves with his own
    click.
  - No mail content goes into the Ledger, logs, reports or commits.

## 7. Needs-action view (with Orrin Beaconhall)

Orrin's Envoy attention campaign is building a source-agnostic "needs your action" view
keyed on drafts, Envoy asks and requests. Email drafts and asks are those same records, so
they appear there. This campaign adds:

- the recipient line (To/Cc/Subject) and a source badge,
- the Filtered email list as a "handled, hidden by default" section.

Email UI lands after Orrin's slices, using its components. Orrin's plan (tentative until Karl
approves its mockups) gives the integration points:

- `src/attention/needs.rs` builds the needs-Karl items from Draft, EnvoyItem, Request and
  reports, with no Slack fields.
- `src/ui/envoy/approval.rs` has `source_badge(channel_kind)` and
  `recipient_lines(draft, inbox)`. S4 adds their `"gmail"` arm (To, Cc and Subject from the
  draft envelope) with no layout change.
- The History tab holds a hook where the Filtered email list mounts.

## 8. Slices (phase 2)

Each slice gets its own worker and worktree. Each must pass `cargo fmt --check`,
`cargo clippy --all-targets` and `cargo test`, and is merged into local main.

| # | Slice | Risk | Main files | Depends on |
| --- | --- | --- | --- | --- |
| S1 | Google static-client login, `GmailClient` (HTTP), Settings → Envoy → Gmail, in-memory credential cache | gated (auth) | `src/mcp_auth/*`, `src/envoy/gmail/client.rs`, `src/ui/settings/envoy.rs` | — |
| S2 | Channel generalisation, Gmail poller, MIME parse, noise filter, email events, `envoy_event`/`envoy_thread` for mail, per-source health, Filtered list data | standard (read-only) | `src/envoy/{channel,inbox,worker,slack,addressee,session}.rs`, `src/envoy/gmail/{mod,poll,parse,noise}.rs`, `src/app/envoy.rs` | — (fake `GmailIo`) |
| S3 | Email drafts, envelope, never-auto guards and matrix, MIME build, approved send, dry-run, "Karl replied" detection | gated (outward-facing) | `src/envoy/{drafts,auto_reply,settings}.rs`, `src/envoy/gmail/mime.rs`, `src/app/envoy.rs`, `src/mcp/envoy.rs` | S1, S2 |
| S4 | `envoy_propose_task` by event, Ledger/relay refusals, Envoy playbook email section, email UI cards and Filtered list (after Orrin), headless screenshots, `docs/envoy-gateway.md` | standard | `playbook/ENVOY-PLAYBOOK.md`, `src/ui/envoy*`, `src/mcp/envoy.rs` | S3, Orrin's slices |

S1 and S2 run in parallel. S2 owns the `GmailIo` trait shown above, and S1 implements it.
Whichever slice merges second adds the glue.

## Decisions for Karl

1. **Gmail API from the app** (recommended) or the google-workspace MCP.
2. **What reaches the Envoy:** the inbox minus Gmail's Promotions, Social, Updates and Forums
   tabs and bulk mail (recommended), or the whole inbox.
3. **Footer on sent mail:** a short line such as "— drafted with Karl's AI agent"
   (recommended, matching the clan rule that agent messages say so), or no footer, since the
   mail goes from Karl's own mailbox after his approval.
4. **Where drafts live:** in Stronghold only (recommended; scopes `readonly` + `send`), or also
   mirrored to Gmail Drafts so Karl can edit them there (adds `gmail.compose`).
