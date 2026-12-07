# Envoy Waiting and message History

Bead: myr-3ieh. Eivor Tallybrook, 2026-12-02.

Waiting counts unresolved messages only until they are passed to the Envoy. Open drafts,
requests and automatic-send records retain their existing classification. Forwarded open
messages appear in History for 30 days from the message timestamp, matching the existing
30-day window in `src/envoy/auto_reply.rs`. Unforwarded messages have no display age limit.

This is a display filter. It does not prune stored events, change the existing 2,000-event
storage cap, alter acknowledgements or thread matching, or change `envoy_inbox` and
`envoy_thread`. Deduplication, deletion tombstones and the no-reingest floor stay unchanged.
Previously the panel counted every unresolved stored event, even after forwarding; only
reply completion or explicit cleanup removed it from Waiting.

Counts, cards and clear-tab selections use the same classification. Clear confirmation
keeps its original selection but removes items that leave the tab before confirmation.
Requests with linked drafts outside that selection are protected from cascading deletion;
Ledger writes in progress and automatic-send records retain their existing protection.

## Headless captures

```sh
cargo run --example envoy_panel -- --headless artifacts/envoy-waiting --message-history
```

The fixture starts no window, app services, Envoy session or network requests and reads no
live state. It contains four synthetic messages:

- A new unforwarded message and a 31-day-old unforwarded message: both in Waiting.
- A recently forwarded message: in History, labelled “Passed to the Envoy”.
- A 32-day-old forwarded message: retained in the fixture, absent from both tabs.

Captures at 1200×900 and 390×844 show Waiting (2), History (1), and the corresponding clear
confirmations. These are native egui GPU snapshots, so browser console/network checks do
not apply.

| Capture | Desktop | Narrow |
| --- | --- | --- |
| Waiting | [1200×900](waiting-1200x900.png) | [390×844](waiting-390x844.png) |
| Waiting clear confirmation | [1200×900](waiting-clear-1200x900.png) | [390×844](waiting-clear-390x844.png) |
| History | [1200×900](history-1200x900.png) | [390×844](history-390x844.png) |
| History clear confirmation | [1200×900](history-clear-1200x900.png) | [390×844](history-clear-390x844.png) |

## Verification

`cargo fmt --check`, `cargo clippy --all-targets` (no warnings), and `cargo test` passed
against local main fbe42f87 plus this change. The full suite passed 3,692 unit tests and
29 doctests; 21 unit tests and one doctest remain ignored by the repository. All eight
headless captures were checked at desktop and narrow widths.

Regression coverage exercises the original forwarding/count bug, 2,000 acknowledged
messages plus two open requests, mixed drafts/requests/sends, the exact 30-day boundary,
future timestamps, resolution, save/load, unchanged inbox/thread reads, deduplication,
rendered message membership and clear-tab scope (including changes during confirmation).
The existing inbox eviction/restart test covers the no-reingest floor.

A read-only calculation from Karl's saved Envoy files during this work found 2,000 retained
messages, all forwarded, and **2 Waiting**, both open requests, under the new rule. Saved
state can change while the app runs; this is a point-in-time count. No live state files were
edited or cleared.

Install from the main checkout with `just install`, then quit and reopen Stronghold.
