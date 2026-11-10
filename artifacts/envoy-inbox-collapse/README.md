# Envoy inbox: retained requests and collapsible items

2026-11-10 · myr-4gmq · Codex /root

Sent requests stay in the inbox because the Envoy keeps watching the thread to route replies back to the requesting dwarf.

Requests now explain their state and any action needed. Drafts appear first; quiet requests appear below them and start collapsed. Drafts, request cards, and recent messages have individual collapse state that lasts while the panel lives. Expand all and Collapse all affect every inbox item. New attention opens a previously quiet request, and following a draft link expands the selected draft. Hide until update keeps routing replies; Stop watching settles the request; Delete removes the request, drafts, and reply watch.

No watch, routing, approval, or auto-send behavior changed. Requests that expect no reply already settle after successful sending. Settled requests are already excluded from the inbox. Quiet watches retain their existing lifetime so late replies can still reach their dwarf.

## Headless evidence

These are synthetic fixtures rendered through the repository's offscreen wgpu/egui renderer. No app window, browser, Slack connection, or live Envoy terminal was used. The fixture contains one pending draft and ten sent requests.

| View | Desktop | Narrow |
| --- | --- | --- |
| Before | [1200 × 1100](before/1200x1100.png) | [390 × 844](before/390x844.png) |
| After, defaults | [1200 × 1100](after/1200x1100.png) | [390 × 844](after/390x844.png) |
| After, Collapse all | [1200 × 1100](collapsed/1200x1100.png) | [390 × 844](collapsed/390x844.png) |

Long headers truncate on narrow panels; hovering reveals the full summary, and expanding shows the full state and details.

```sh
cargo run --example envoy_panel -- --headless artifacts/envoy-inbox-collapse/after
cargo run --example envoy_panel -- --headless artifacts/envoy-inbox-collapse/collapsed --collapse-all
```

The before images were captured on local main `dac0ec9` with the same synthetic fixture and headless renderer, before changing the inbox UI.

## Validation

The Envoy panel's 28 headless tests cover collapse defaults, remembered choices across tab changes and panel reopening, bulk controls for drafts/requests/events, edited-text preservation, selection expansion, new attention, state explanations, and existing approval safety.

`cargo fmt --check`, `cargo clippy --all-targets`, and `cargo test` passed. Clippy reports only the existing `src/ui/theme.rs` warning.

Install with `just install` from the main checkout, then reopen Stronghold.
