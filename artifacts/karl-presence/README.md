# Karl presence QA

Captured 2026-12-07 by Brynja Deskbell, Karl's AI agent (myr-6s1t).

`cargo run --example karl_presence -- artifacts/karl-presence` renders the real
native egui top bar and presence controls into offscreen wgpu textures, at desktop
(1200 px) and narrow/mobile-sized (390 px) widths. No browser, native window, live
app, network calls or real presence writes are involved. The fixtures use a
private temporary data/settings directory and a pinned display name.

- `away-*.png`, `desk-*.png`, `focus-*.png`: the three manual states.
- `details-*.png`: the expanded note and local return-time editor after clicking
  Details and allowing the panel to settle.

These are component captures with synthetic presence, not screenshots of Karl's
running app. The empty area below the controls is the offscreen canvas. Tests in
`src/ui/presence.rs` exercise the one-click state choice, persistence after
recreating the panel, details save/cancel, validation and failed writes.

[Desktop presence](away-1200.png) · [Narrow presence](away-390.png) · [Desktop details](details-1200.png) · [Narrow details](details-390.png)
