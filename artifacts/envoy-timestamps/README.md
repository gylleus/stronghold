# Envoy inbox timestamps

Bead: `myr-d60p`. Captured on 2026-11-12 with the repository's offscreen
egui/wgpu renderer. No native window, browser, Slack connection, or app service
was started for these captures; the data is synthetic.

| View | Before | After | All cards collapsed |
| --- | --- | --- | --- |
| Desktop, 1200 × 1100 | [Before](before/1200x1100.png) | [After](after/1200x1100.png) | [Collapsed](collapsed/1200x1100.png) |
| Narrow, 390 × 844 | [Before](before/390x844.png) | [After](after/390x844.png) | [Collapsed](collapsed/390x844.png) |

The baseline is local main `aae103b`, with the same updated screenshot fixture:
the draft was created two hours ago and updated five minutes ago; requests
alternate between two hours and two days old. Previously, timestamps at the
end of request summaries disappeared when the title was truncated. The new
muted timestamp has its own space beside the title, including collapsed cards.

Creation times come from the existing draft, request-turn, and Slack message
data. Adopted threads retain their original Slack creation time. Newer request
turns, replies, and linked draft updates contribute to last activity. Relative
labels refresh at least once a minute while shown. Items at least 24 hours old
use local date and time, with a year for older years. Hovering shows the full
local timestamp, including seconds and UTC offset. Missing times are labeled
`Time unknown`.

Reproduce after captures from the repository root:

```sh
cargo run --example envoy_panel -- --headless artifacts/envoy-timestamps/after
cargo run --example envoy_panel -- --headless artifacts/envoy-timestamps/collapsed --collapse-all
```

Seven added tests cover formatting boundaries, future/invalid timestamps,
Stockholm winter/summer offsets, timestamp tooltips, collapsed draft headers,
incoming message creation time, adopted-thread creation, follow-ups, and linked
draft activity. The 37 focused Envoy UI tests pass. This is a native Rust UI;
there is no separate JavaScript frontend, browser console, or network activity
to inspect in this fixture.

Final gates: `cargo fmt --check`, `cargo clippy --all-targets`, `cargo test`, and
`cargo build` pass. Clippy reports only the pre-existing `src/ui/theme.rs`
warning. Tests: 2,841 passed, 16 ignored (including one doctest), zero failures.

Install from `~/repo/saker/myrstack` with `just install`, then quit and reopen
Stronghold to use the change.
