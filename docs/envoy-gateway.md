# Envoy gateway

Agents reach people through `reach_out`. The app stores the request, the Envoy routes it,
and the draft goes out under the user's ruling (below) or their destination approval policy,
or waits for their Send. Replies arrive at the asking
terminal when its agent is idle at an empty prompt; `reach_out_status` also retains them.
The user remains on `ask_user` / `notify`.

## Tools available to every dwarf

Origin comes from the MCP process, not a tool argument. A nonblank terminal Origin is required.

| Tool | Arguments | Result |
| --- | --- | --- |
| `reach_out` | Required `to`, `ask`, `why`; optional `karl_asked` (quoted user instruction, 1–500 Unicode characters), `thread` (Slack permalink), `request_id`, `urgency` (`normal`, `soon`, `blocking`; default `normal`), `expect_reply` (default `true`) | `request_id`, `status`, `turn_id`, `merged`, `follow_up` |
| `reach_out_status` | Optional `request_id` | `requests`: the caller's requests, turns, drafts, thread binding and recorded deliveries |

Requests can queue while the Envoy is stopped. Without the app, the tool reports an error;
it does not authorize posting directly. Blocking urgency raises an app notification.
New requests are limited to six per hour per terminal. A follow-up identified by an owned
open `request_id` or the same owned thread has a separate 30/hour conversation allowance.
Exact duplicate asks with the same `karl_asked` merge without spending either budget;
omitting the quote on a retry keeps the original claim. Retrying a declined ask on an open request creates a new turn and spends the applicable allowance. A settled request stays closed: start a new `reach_out` without that `request_id`. Follow-ups wait for the earlier
turn and a confirmed root thread; a failed or unknown send is never automatically retried.

Errors include missing Origin, invalid/oversized text, invalid urgency/permalink, the user as
destination (use `ask_user`), foreign/settled request, conflicting thread, ambiguous thread,
rate limit and unavailable storage. Foreign and unknown request ids both report
`Request unavailable`.

## Envoy-only tools

These require the persisted Envoy terminal identity. They are in its launch allowlist;
`reach_out` and `reach_out_status` are not. The user must restart an existing Envoy session to
pick up the new launch tools after installing the app.

| Tool | Arguments | Result |
| --- | --- | --- |
| `envoy_request` | `id` | `request` with all original asks, requester identity, turns and replies |
| `envoy_route` | `id`, `conversation` (Slack C/D/G id), `destination_kind` (`agent`/`person`), `rationale`; optional `turn_id`, `thread_ts`, `draft_text`, `manual_approval` | `request_id`, `turn_id`, `draft` |
| `envoy_decline` | `id`, `reason`; optional `turn_id` | Updated `request`; rejection is queued for safe delivery to the asker |
| `envoy_link_reply` | `request_id`; at least one of `event_id`, `requester`; `reason` required for a new owner proposal | Updated `request` with the retained event linked or a pending `binding_proposal` |

For an agent destination, `draft_text` is forbidden. The app constructs the draft from the
requester's header and exact ask bytes for the private approval view. Outbound rendering
removes leading request preambles and trailing agent signatures, then adds one attribution;
the remaining body is unchanged. Editing/approval cannot replace the ask. Rewriting is
allowed only for a verified human DM: the app checks conversations.info and users.info and
rejects bot/app recipients. Channels and channel threads always require
`destination_kind: "agent"`; a caller's person label cannot override that. For a verified
person, `draft_text` is required and the original ask remains beside the editable draft.
Rewritten asks always require manual approval, regardless of policy. The user is refused by
name (including full name and @karl), id, labeled mention and resolved DM recipient.

`turn_id` is required when multiple turns are queued. Route retries return the existing
draft. A bound conversation cannot be silently rerouted. Decline cannot cancel an already
dispatched send. To reconcile an ambiguous failed send, link a retained event in its known
thread; that records an explicit reconciliation, without sending again or granting reply-watch permission. An adopted request's
`requester` accepts a live clan agent id or terminal; a known owner cannot be reassigned.
For borrowed or unknown-owner threads, it creates a proposal with the root message's first
line, Slack link, recipient and Envoy reason in the Inbox. Only the user's deliberate Accept
click grants reply delivery and caller access; before acceptance and after Reject, replies
stay in the Inbox. Proposals persist across restart. Linking a dwarf's own `reach_out`
request to that same dwarf needs no approval. Missing/invalid reason, unavailable root preview,
closed request or a changed proposal produce errors. A separate configured people list is
not implemented; verified human-DM checks enforce the current rewrite restriction.

Routing errors also include missing/invalid destination kind, supplied agent draft text,
missing person draft text, conflicting route, earlier unfinished turn, absent live binding,
secret scan failure, recipient verification failure and unavailable worker/storage.

## Approval and replies

Settings → Envoy stores `policies`, a list of `{destination, mode}`. Destinations are exact
conversation ids, `dm`, or `*`, in that precedence order. Mode is `"approve"` (the default)
or `{"auto":{"veto_secs":120}}`. Veto windows range from zero to 86,400 seconds.
Task proposals always remain manual. With the ruling off, a request turn with `karl_asked`
also always waits for an app Send click, even under Auto; under the ruling an agent ask with
`karl_asked` is judged like any other. The claim is unverified and scoped to that turn;
follow-ups supply their own quote. The Envoy sets `manual_approval: true` when an ask claims
approval without using `karl_asked`, rather than declining solely for that claim.

Manual clicks persist `approved_at` (Unix milliseconds) and `approved_by` on the draft;
automatic sends do not. Request cards and the outbox show the quote and approval trail.
The requesting dwarf's label appears in the footer; `karl_asked` remains private and no
`Request from` header is posted.
Old saved requests and drafts load without claiming prior approval.

Every Slack send (channel, thread reply, agent relay outward, human DM) passes through the
same draft renderer and `chat.postMessage` adapter. The visible signature is a Block Kit
context block, using the requesting dwarf's name for `reach_out` and `Envoy` for its own
replies: `— <dwarf name>, <user>'s AI agent · approved by <user>` after a durable manual click,
`— <dwarf name>, <user>'s AI agent · authorized by <user>'s policy` for policy sends,
`— <dwarf name>, <user>'s AI agent · sent under <user>'s ruling without review` for ruling sends, or simply
`— <dwarf name>, <user>'s AI agent` without approval evidence. The top-level `text` fallback carries the
same signature once, italicized, for notifications and accessibility; it is not also included
in the body blocks. Existing drafts and original asks remain stored for audit.
`envoy_relay` goes inward to clan agents, not Slack, and retains its outside-data warning.
`slackmsg` is not used to send Envoy messages.

Automatic draft cards show a countdown and Cancel. Editing pauses their automatic approval.
The app checks secrets at creation and approval; dry-run prevents sending in either mode.
Policies and dry-run ON apply when saved; live mode and other launch settings require the next
Start. Changing approve to auto does not convert existing manual drafts. After an app restart,
a pending automatic reply is re-checked in full once the Envoy runs (waiting up to two minutes
for a starting session or the user's Slack id) and gets a fresh veto window, or holds with the
reason; one last changed more than 30 minutes earlier holds. Other automatic drafts become
manual and raise the normal draft-waiting notification. Failed settings persistence blocks
dispatch until repaired.

A supplied thread permalink is only a routing hint. Ordinary request watches and reply
relays require a real, non-dry-run send receipt for that request; only replies newer than
that sent message qualify, never earlier thread history. Dry-run and explicit reply links
do not grant this permission. Successful sends persist receipts and canonical bindings.
Legacy saved Sent drafts with a recorded send timestamp and no confirmation field upgrade
to confirmed using that timestamp as the cutoff; an explicit false confirmation stays false.
Authorized threads outside channel feeds get subscriptions and catch-up reads. Replies have a durable
handoff independent of bounded Inbox display history, and do not spend unsolicited relay
limits. A gone/reused asker falls back to its captured live coordinator; otherwise its reply
stays in the Inbox. Delivery checks clan freshness, run/dispatch identity and available
terminal incarnation ids. Dry-run records would-be terminal delivery instead of sending it.
Relayed reply text is capped at 2,000 Unicode characters plus a truncation notice; status keeps the full event text. Terminal delivery is acknowledged after Orca succeeds; a crash between terminal execution
and saving that acknowledgment may replay a reply.

Inbox shows open/answered requests and unresolved orphan threads. Rejected drafts and
fully declined requests leave the Inbox; deciding a draft reads its draft-ready alert.
Dismiss hides an individual message, handled draft or request. Clear handled / stale hides
handled items and messages older than 30 minutes (including stuck queued events), while
keeping pending approvals. Cleanup persists separately from ingestion checkpoints, so polls
and restarts cannot restore dismissed items. Request dismissal keeps reply subscriptions;
a new turn or reply makes the request visible again. Outbox keeps dismissed/settled requests
and draft decisions. `envoy_inbox` lists open events; `envoy_event` can still read retained
thread context. `envoy_drafts` lists open drafts by default; an explicit `status` includes
handled drafts. Adopt open threads reads `slack-sub list`, skips channel feeds
and expired subscriptions, `envoy:` labels and threads already owned through confirmed requests, and creates unknown/sent requests idempotently. Adopted subscriptions are borrowed: watches start subscribed and never add, relabel or
remove their registry entries, even when a dwarf request already references that thread.
Keep retains an orphan; Close only settles its app request. For a thread the Envoy owns,
Close removes its subscription only after a real send and after all active requests finish;
dry-run records that removal intent. Threadless simulations settle locally. The one-week direct-post
detector is deferred to migration after the user picks its start date.

## Delivery gate and stall signals

Events and request turns are typed only when the Envoy node is idle, nothing is queued for
its terminal, and its composer is empty. The composer verdict comes from the rendered screen:
the background prompt sampler (idle agents, every ten seconds, five per round) and the
selected terminal's screen watch both record [`composer_state`] beside the needs-input
verdict in `ClanData.composers`, pruned when the terminal produces output. Orca's terminal
`preview` is the stale startup banner plus the last redrawn fragment, so it often lacks the
composer line; it is read only while no screen sample exists, and errs towards not typing.

Two stall signals sit on the Envoy node and raise a warning (repeated every 30 minutes
while they last): **events stuck**, when pending events have waited ten minutes with
nothing typed (the message names the gate's reason, as the log's `envoy: N event(s)
waiting: …` line does), and **poll stale**, when the Slack worker has reported nothing for
five minutes (it reports an unchanged poll at least once a minute). Both outrank the bridge
status in the node's health.

## Context resets and thread notes

The Envoy session is one Claude terminal, but its conversation is not kept for long: the app
owns the durable state (inbox, drafts, requests, thread watches, notes), so the history only
costs tokens and sharpness. The playbook is the session's appended system prompt
(`--append-system-prompt-file`, rendered to `envoy-system-prompt.md` in the data dir at
launch), so the cached prefix (system prompt, playbook, tools) survives a reset. The launch
prompt no longer loads it with `get_playbook`.

When the Envoy is idle at an empty prompt with events or request turns to type, the app first
decides whether to clear the context by typing `/clear`:

- **Quiet period** (`fresh_after_secs`, default 300): the last batch was typed at least this
  long ago. `0` clears before every batch. Bursts within the window share one context.
- **Event guard** (`reset_after_events`, default 40): that many events and request turns went
  into the context since its last fresh start. `0` is off.
- **Token guard** (`reset_after_tokens`, default 80,000): the session's context as of its last
  turn (the last assistant message's input, cached and fresh, read from the transcript)
  passed this. `0` is off.

Guards trip at the next idle point even mid-burst. A context with no batch since the launch
or the last clear is never cleared, and nothing is cleared while a batch, a gateway send, a
relay, a Slack send or an approved draft is in flight, or while the terminal is busy or has
text in its composer. Pending events stay queued across the clear and are acknowledged only
when their batch is typed. The first batch after a clear starts with a `Fresh context:` line
stating the dry-run mode. A failed `/clear` is logged, batches go into the old context, and
the next reset is tried after ten minutes. Settings → Envoy holds all three thresholds; they
apply on the next Start.

Every typed event line also carries an addressee verdict, ` — addressee: the user | not the user |
unclear (<why>)`, computed from the message's mentions (`src/envoy/addressee.rs`): a DM or a
`<@USER_ID>` mention is for the user; another person, agent or group tagged without the user is not for
the user, unless the thread is the user's (a dwarf's `reach_out` thread, a watched thread, one the Envoy
posted in, or one whose earlier messages mention the user), which leaves it unclear for the Envoy
to judge; no mention is unclear. The user's id is the `envoy.user_id` setting until the
worker's `auth.test` call (what `slackmsg whoami` prints) answers, on every configure; the
resolved id then drives drops, searches and the verdict. The playbook's _Who it's for_ section
tells the Envoy what to do with each verdict.

Thread notes are the Envoy's memory across resets. `envoy_note {conversation, thread_ts?,
text}` replaces the note for a thread root (or, without `thread_ts`, a conversation), at most
600 characters, one line; empty text removes it. Notes live in `envoy-notes.json` (500 kept,
the least recently updated evicted). Every typed event line ends with ` — note: …` when its
thread (else its conversation) has one; request lines do the same for their bound thread;
`envoy_inbox` returns the `notes` of the events it lists, `envoy_event` and `envoy_request`
return `note`.

## Envoy ask lifecycle

An Envoy `ask_user` question is a `Report` with an `EnvoyItem` of kind `ask` in
`envoy-items.json`. Its freshness lives beside it in `envoy-asks.json`, written only by builds
that know it and only when it changes, under the report store's lock (older `stronghold mcp`
processes rewrite the report files and drop fields they don't know):

```json
{"meta": {"<report id>": {"created_ms": 0, "last_activity_ms": 0, "deadline_ms": null, "restored_ms": null}},
 "expired": [{"report": {"…": "the full Report"}, "meta": {"…": "as above"}, "expired_at_ms": 0,
              "reason": "idle", "note": null, "absorbed": false}]}
```

Missing meta falls back to the report's `at_ms`. Meta of closed items is pruned on write.

**Keys.** A thread is keyed `<conversation>:<seconds>.<6-digit micros>`, so `1791300000.1` and
`1791300000.100000` name one thread, and a reply ts maps to its root when a root resolver knows
it (the inbox's `thread_ts`, or any resolver passed to the sweep). Without a thread, `ask_user`'s `key`
(1–120 of `A-Za-z0-9._:/-`) keys the item as `key:<key>`; otherwise the ask stands alone
(`ask:<revision>`). `key`, `replaces` and `deadline` are Envoy-only, like `thread`.

**Supersede.** A new ask folds the `replaces` card (an open ask's `item_id`) and every open card
with its key into one card: it keeps the first card's id and every card's drafts, takes the newest question
and revision, keeps `created_ms` from the first ask and sets `last_activity_ms` to now. Each
replaced ask is kept as an expired entry with reason `superseded` and `absorbed: true`, viewable
but not restorable because its id lives on. The sweep folds existing duplicates the same way
(oldest ask's id survives, same-key draft cards give it their drafts) and skips a thread whose
card has a queued answer until it is delivered.

**Activity** (`last_activity_ms`) moves on with the ask or a superseding ask, a new inbox event
in the thread (the user's own messages never enter the inbox), a draft joining the card, the
user's queued answer, and Restore. It never moves back.

**Expiry** applies to open asks without a queued answer: `deadline_passed` when
`now >= deadline_ms`; `idle` when `now - last_activity_ms >= ask_idle_days` days (Envoy setting,
default 3, `0` off). The app sweeps on its first frame and then at most once a minute from the
Envoy reconcile; idle expiry waits for the first Slack poll since start (or ten minutes) so
replies that arrived while the app was closed count. Expiring moves the report into the expired
list, retires its alert, and leaves pending drafts as a draft card under the same id, as
Acknowledge does. Expired asks leave the attention queue, the badge, the Envoy's needs input
and every clan count; they stay 30 days.

**Store API** (`src/agent_reports/envoy/asks.rs`), for the Reports panel and the Envoy tools:

| Call | Effect |
|---|---|
| `upsert_ask(report, replaces, deadline_ms)` | supersede/fold as above; returns the alerts to retire |
| `expire(id, reason, note, now)` | open ask → expired list; refuses a queued answer; returns the alert to retire |
| `restore(id, revision, now)` | reopens a non-absorbed entry under its id, taking over its thread's draft card; `restored_ms = last_activity_ms = now`, deadline cleared; refused while an open ask holds the id or thread |
| `dismiss(id, revision)` | deletes one expired entry |
| `sweep(now, idle_days, roots, activity)` | collapse, activity `(thread key, at_ms)` bumps, 30-day prune, deadline and idle expiry; `Some(alerts)` when changed |
| `open_asks()`, `asks.meta(report)`, `asks.expired` | listing; `AskMeta::describe(now)` gives the `age · active · due` text |

Expired entries are addressed by `(id, revision)`: an id repeats when a later ask takes over
the draft card an expired one left. Reasons `karl_replied`, `answered` and `moot` are set through
`expire`; an explicit `superseded` close is restorable. `attention_queue` serves the expired list
as `expired` (`item_id`, `revision`, `summary`, `key`, `thread`, `reason`, `note`,
`expired_at_ms`, `created_ms`, `last_activity_ms`, `restorable`).

**The user replied.** While the Envoy runs and the user's Slack id is known, the app reads
each open threaded ask's thread on the Envoy worker (`conversations.replies`, thread replies
only): once per ask after start, then at most every 30 minutes, at once after an inbox event in
the thread or a first post there by the user or the app, one read at a time and 2 s apart. A message by the user's id newer than `max(at_ms, restored_ms)` expires the ask as
`karl_replied`, unless it is the receipt of a draft sent without the user's Send (`automatic`)
or, with no receipt, its text carries the `<user>'s AI agent` signature or was cut: those are
automatic replies and agents posting as the user. A draft the user sent counts. When the read
shows the ask's ts is a reply, the app re-keys the ask to the root through `sweep`, folding it
into the root's open ask, if any, and reads the root next.

**Envoy tools.** `envoy_asks {include_expired?}` lists open asks (`item_id`, `revision`,
`question`, `key`, `thread`, times, deadline, the `age` line) and, on request, the expired ones
kept 30 days. `envoy_thread {thread}` reads an open or expired ask's thread live through the
worker like `envoy_event` (root and latest 15, cut to 1,500 characters), following a reply ts to
its root; a DM adds its later top-level messages for the Envoy to judge.
`envoy_close_ask {item_id, revision?, reason: answered|moot|superseded, note?}` expires an open
ask through `expire`, restorably.

**Daily recheck.** `ask_recheck` (default on) and `ask_recheck_hour` (default 7, local time)
apply when saved. When the latest local `hour:00` slot is newer than `envoy-recheck.json`'s
`last_slot`, the app types one `Envoy recheck: N open asks. …` line through the Envoy's input
gate, after answers, fact-finder results, feedback and event batches. It waits for a session
launched with the ask tools (`envoy-session.json` records them) and for every open ask's first
thread read; a slot missed while the app was closed runs at the next chance; with no open ask
the slot is recorded without typing; a failed type retries after a minute.

## Gmail

The user's Gmail is a second, read-only source next to Slack; the design is
`docs/envoy-email.md`. Only `gmail.readonly` is granted, and no code can send, draft, label or
delete mail.

- **Events.** Mail the noise filter lets through arrives as `email` events in `gmail_<thread>`
  conversations, with `EmailMeta` (from, to, cc, subject, labels, attachment names). Each line
  carries ` — read-only source` before any note, and drafts, routes and automatic sends to a `gmail_` conversation
  are refused. The addressee comes from the headers rather than mentions: `in To` or the user's
  own thread is for the user, `only in Cc` is unclear, and `not in To or Cc` (a list or Bcc) is
  not.
- **Filtered email.** Mail the filter kept (category tabs, lists, bulk, automatic or no-reply
  senders, calendar notices, muted senders) is only listed, with no body: the collapsed
  **Filtered email** section at the end of the Inbox tab shows sender, subject, reason, time and
  a Gmail link for 7 days. **Show to Envoy** types that one message; **Always allow sender** adds
  the sender to Settings → Envoy → Gmail's allow list.
- **Asks.** An email that needs the user becomes an `ask_user` keyed by its `gmail_` thread. A
  message from the user's own address in that thread expires the ask as `karl_replied`, just as
  a Slack reply does.
- **Tasks.** `envoy_propose_task` takes `event` (a retained inbox event id) instead of
  `slack_link`, and the app fills in the event's Gmail link; a `slack_link` naming mail is
  refused with "use event for email". The King's request labels the link `Email:`. Approving
  it sends nothing to the sender, and no `Envoy task approved` line follows.
- **Refusals.** The app refuses structured email references (an email event id, a `gmail_`
  conversation, a Gmail link) wherever they would carry mail on:
  - `envoy_propose_ledger` and `envoy_revise_ledger` (link, rationale or fields), with "Email
    content never goes to the Ledger";
  - `envoy_relay` (link, summary or why), `envoy_link_reply` and an `envoy_decline` reason, with
    "Email reaches dwarves only through a task proposal <user> approves".

  It cannot stop the Envoy paraphrasing mail in free text; the playbook rule covers that: no
  email content to dwarves except through a task proposal the user approved. Fact-finders on
  email events are not refused yet.

## Development verification

`cargo test` uses fake Slack senders, temporary bridge/data directories and fake terminal
actions. `cargo run --example envoy_panel -- --gateway --shot /tmp/envoy-gateway.png`
renders a synthetic native panel (add `--binding` to show a recipient proposal) without starting any app services or live Envoy session.

## Draft feedback round trip

Every pending draft has a private instruction/answer box. Submitting saves `feedback`,
increments `revision`, cancels any automatic send, and holds approval until the Envoy revises.
The app waits for an idle Envoy with an empty composer and types a JSON-escaped
`Envoy draft feedback` notification. Pending feedback survives restart; idle notifications
retry after a minute until consumed. No Slack post is involved.

The Envoy reads `envoy_drafts`, then calls `envoy_revise` with `id`, the current `revision`,
`text`, `rationale`, and optionally `question`. It updates the same pending draft, archives
the previous text/rationale/question/feedback in `history`, and requires fresh manual approval.
Stale revisions and changes to handled drafts are refused. Questions can also be set on
`envoy_draft`; they prevent automatic sending and appear beside the feedback box.
Previous versions remain available in a collapsed history, including after approval/decline.

The Envoy role rules live in `playbook/ENVOY-PLAYBOOK.md`; restart the Envoy after installing
a build with new tools so its restricted tool list and cached system prompt are refreshed.

## Model reply policy

The Envoy answers with facts and steps the asker can use. It never volunteers the user or
an agent or accepts work for them. A request needing the user's access or work becomes a
private `ask_user` question with context and the thread link, without a Slack promise.
Recommended decisions remain manual and cannot assign work or a date. Task proposals need
the user's explicit request in an answer.

Under the ruling every factual reply addressed to the user requests `auto_reply: true`; with it off,
only factual questions can, with `sources`.
The Envoy reads the source in that turn: `code` and `doc` identify a local-checkout file and
branch; a checkout cannot establish deployment or a published page's freshness. Ledger
entries need corroboration. Slack messages and unverified relays remain outside claims.
Under the ruling a fresh clan snapshot supports an attributed status report; with the ruling
off it remains context for manual drafts. Source kinds do not grant ticket, PR or
log access. The full model rules live in `playbook/ENVOY-PLAYBOOK.md`.

Agent questions use the same class; thanks and acknowledgements get no reply. Delivered
`yes`/`no`/`text` card answers and the user's approval of a linked task proposal grant one
persisted automatic reply attempt on that thread. The next draft consumes the grant even
when held. A reply consuming it can relay the user's decision as a past-tense fact, without
new owners, dates or promises. The app sets this flag, never the tool arguments; dwarf asks
cannot use it. `draft_reply`, `ignore`, terminal text and Slack claims grant no authority.
Approved task proposals also queue a durable app-owned terminal line with draft id, thread,
title and whether dispatch succeeded, through the same serialized input path as card answers.
The approval persists its outbox marker and ruling eligibility with the draft, so a failed
grant-store write retries after restart without changing that eligibility. Legacy approved
tasks have no marker and are not backfilled. Normal completion types the notice once; a crash
can repeat its id without granting another attempt.
Prefixes quoted inside Slack never grant authority. Feedback on existing drafts still requires
manual approval. Grants expire 24 hours after the answer or task approval; identities remain
for 30 days to deduplicate retries. Card answers retain their original answer timestamp; legacy answers without one
still deliver but grant no authority. Secret refusals, freshness, feedback
holds, rate limits and kill switches still apply. A missing auto-reply store skips the grant
without blocking answer delivery. Mixed messages get sourced facts automatically and a
separate private question for the undecided part. Every pending draft shows a fixed hold
reason, including omitted auto-send requests, commitment labels, manual approval, private
questions and gate holds. The after-send notice records the asker, text and thread link;
the Envoy adds no separate report. Dwarves' outgoing `reach_out` requests follow _The ruling_
and their destination policies.

## The ruling

`envoy.ruling` (Settings → Envoy, **Ruling: auto-send routine messages**) defaults to **true**,
including when absent from saved settings, and applies live. While it is on, two app checks
bind every automatic send, for replies and dwarves' asks alike, whatever rule or policy allows
it:

- `content::ruling_needs_approval` reads who speaks in each clause. Statements about systems,
  past and present times can pass: "The worker started at 10:20 UTC". Past-tense user
  decision claims hold by default. Only a reply consuming an app-verified grant uses
  `ruling_needs_approval_decided`, allowing a faithful relay of that decision. Questions and
  checked present activity by named coworkers can also pass. A first-person, user or omitted
  subject making a new promise, accepting work, offering time or approving a change still holds, including a
  promise followed by "OK?". Opinion, uncertainty, bare yes/no votes, disguised text and
  tags of the user still hold. In a question sentence, clauses opening with a question word
  or an auxiliary before its subject are questions; otherwise only the final clause is
  ("We will ship Friday, OK?" asks only "OK"). A question with no subject keeps its commitment
  wording ("On it?"). Questions offering the user's work or time still hold, as do questions
  putting a time to anyone unless they ask about a thing or a recognised named third party.
  The third-party question check recognises a capitalised name with "will"/"'ll" review or
  build, or "is" reviewing or building. Another user's tag is a subject only with "is …-ing";
  an opening tag is otherwise an addressee. In a question, "he"/"she" can refer to a named
  third party earlier in the sentence, but never borrow the user's authority. A statement
  promising future work still holds, including "Alex will review on Friday"; present reports
  such as "Dana is reviewing it today" can pass. System facts retain the surrounding word
  checks, so mixed commitments and ambiguous factual wording can still hold. The wording
  backstop is pinned in `src/envoy/content_tests.rs`; a factual label never overrides it.
- `auto_reply::sensitive` holds sensitive topics, email addresses, phone- and token-like
  values, local paths and raw `<!…>` controls.

Replies (`envoy_draft`) keep the identity lookup, freshness, one shot per event (plus one
thread attempt per verified decision), the event's own thread, the inbound screen (hidden
text, secrets, behaviour change, sensitive asks,
claimed approval) and the answer checks; `auto_reply_facts` is not required, sources are
optional and Ledger, PR, ticket and log sources count directly. Question, action-request and
imperative wording does not refuse a reply, but accepting new work for the user still holds.
A reply may report their already-made decision and checked progress without making a promise.
The acceptance check still holds a reply that accepts an inbound request for the user's work.
A thread takes 4 ruling sends a day for any asker, replies and asks together.

Dwarves' agent asks (`envoy_route`) take the ruling when the destination is #agent-comms or a
thread the request already posted in (a confirmed send), the worker verified the channel
internal and unshared (and, outside #agent-comms, the thread root's author a home-team member),
no Approve policy matches (exact, `dm`, then `*`), and the ask is at most 1,500 characters,
links only to allowed destinations and tags anyone but the user. `karl_asked` neither blocks
nor loosens it. Otherwise the ask falls through to the paths without the ruling (the strict wording list,
`auto_agent_facts` in #agent-comms, destination policies), still under the hard rule and the
sensitive screen; a full ruling window falls through the same way, so it doesn't cap
#agent-comms asks those paths would send. Person destinations always wait. Without the user's
Slack id every automatic ask holds. Dry run never confirms a send, so dry-run follow-ups
outside #agent-comms show as held.

Turning the ruling off cancels scheduled ruling sends for replies and asks; Stop cancels them, and a
ruling ask due while no Envoy session runs holds. **Turn off auto-send** turns off the ruling,
automatic factual answers, dwarves' automatic asks and fact-finders.

## Factual auto-replies

`envoy.auto_reply_facts` defaults to **false**, including when absent from saved settings.
The checkbox **Auto-send factual answers** applies live. Only `envoy_draft` can request
this path, with `auto_reply: true`, `content_kind: factual`, and 1–20 sources (each a
`{kind, ref}` pair; kinds: code, doc, ledger, ticket, log, pr, finding). At least one must
be independent of Ledger and Slack: a `code` or `doc` local path, or a `finding`
(`<job>#<fact id>`) whose fact-finder job is done, from this thread, under 24 hours old and
app-verified with kind code, doc, pr, ticket, log or metric. Plain `pr`, `ticket` and `log`
sources count only that way. References are bounded to 1,000 characters and checked for
secrets; a finding proves its quote came from a real read, not that the answer follows.

The app screens the retained event's full text, freshness (24 hours), addressee, thread,
question/action/approval wording and the answer's language, links, mentions, sensitive values
and length. Questions and tags count only in the author's own words, not in shared messages or
link previews. Factual answers use their own wording check: offers, approvals, estimates and
future dates hold; past events and explanations pass. The first draft attempt spends that
event's one shot, including manual and refused attempts. Each failed check becomes an ordinary
pending draft with a private hold reason. Secret-shaped credentials are the exception: the
call is refused without storing the text; a text-free refused record spends the shot and
produces a warning. A later safe redraft needs manual approval. Refusals try a read-only
thread-link lookup; if it fails, the warning identifies the asker and conversation without a
link.

The worker verifies home-team identity, internal channel sharedness and the asker. For
D IDs only, a missing-scope error may use a unique retained peer, followed by strict user
identity checks. Bots are allowed, guests and external users are not. A usable Slack
thread link is required. Channel replies bind to the event's thread/root; DMs retain their
existing threading. On success the app reserves a durable slot before scheduling a veto
window of at least 15 seconds. Explicit Approve policies hold; Auto policies may extend
the window. No older Reply policy bypasses these checks. `auto_agent_facts` now governs
only factual, verbatim dwarf asks in #agent-comms.

`envoy-auto-replies.json` owns first-attempt marks, reservations and the record of every
automatic send, dwarves' asks included (`requester`, the recipient in `asker_name`, the quoted
`karl_asked`, the `rule`). Reply reservations count after failure and cancellation: 2 per
thread/day (1 for bot askers), 5 per asker/hour, 10 globally/hour, ruling asks included in the
global count; dwarf-ask and policy records count nowhere. A re-check reuses its draft's
reservation under its current rule. Unthreaded DMs use the conversation as their thread key.
Marks remain for 24 hours; records retain the newest 500 plus all records younger than 30
days. An ask's thread link is looked up after its confirmed send. Revision/thread-bound verification and a reservation are
rechecked before automatic send. Edits, manual Send, feedback, decline, pause, stop and
setting-off invalidate automatic eligibility; a restart or a lost Envoy session sends the reply
back through verification, which waits up to 2 minutes for a starting session (after a loss,
any new one), then holds; a send already queued completes. Stop is a confirmed close of the
Envoy's terminal in Stronghold; closing it in Orca counts as a lost session. Queued sends
acknowledge cancellation before returning to Pending; an already-started Slack call cannot be
recalled, and its eventual receipt is recorded even if the draft was deleted. A failed
cancellation write does not restore send authority in memory. Unknown or failed sends are
never retried automatically.

Records appear in the read-only **Automatic sends** section with recipient, conversation,
explicit status, the rule that sent it, the asking dwarf or the question, the text, sources,
time and thread link. Its **Turn off auto-send** button saves/applies the kill switch.
Dry runs say **Would have sent** and post nothing. These records and scheduled/verifying
drafts never create approval attention. Held drafts do. An informational notification is
handed over once in normal operation; a crash around handover can lose or repeat a notice.
The durable Auto-replies section remains authoritative. The collapsed **Triage** section lists
the last 50 records of `envoy-triage.jsonl` with filters for fact-finder verdicts, refusals,
disagreements with the app's relevance and untriaged events.

The gate is a conservative wording backstop, not semantic proof. Only the triggering event
is screened: later edits and other thread text seen by the model are not independently
screened. Source truth remains the model's responsibility. Internal-channel guest membership
is not enumerated. False positives deliberately cost a manual draft.

`cargo run --example envoy_auto_gate -- fixtures.json` evaluates the same synchronous gate
without services or Slack. Fixtures contain `event`, `draft`, and optional `settings`,
`user_id`, `user_name`, `addressed`, `first`, `now_ms`. Set `settings.auto_reply_facts`,
`settings.ruling` and `settings.user_id` explicitly. The clock defaults to the event timestamp for historical
replay; override `now_ms` to exercise stale/future-event holds. UI fixtures support
`envoy_panel --auto-replies`, `--held`, and `--settings`, each with `--shot path.png`.

`envoy_relay` is an internal agent-context transport, not a Slack forward. It requires
`content_kind: factual` and checks all delivered fields. A promise, approval or instruction by the
user, the Envoy or the speaker is refused with guidance to draft in the original Slack thread for
Inbox approval; other people's status, dates and plans pass. Existing dry-run, rate limits,
secret checks and attribution remain in force. Restart the Envoy after installing to load
the updated tool definitions and system playbook.
