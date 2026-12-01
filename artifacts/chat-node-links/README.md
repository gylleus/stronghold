# Clickable dwarf references in King replies

2026-12-01 · myr-w5t2 · Captain Linkhook, Karl's AI agent.

The real King pane is rendered offscreen with synthetic nodes and messages. No app window,
browser, live clan data or network requests are involved.

- [Desktop, 900 px](chat-900.png)
- [Narrow, 390 px](chat-390.png)

Known `term:`, `dispatch:` and `sub:` Markdown destinations select their node and retain the
link caption. Unknown destinations and unsupported schemes remain inert text. Bare and
backticked known ids still show the node's name.

King replies (including spoken summaries) also link exact, case-sensitive, whole-word
mentions of unique live dwarf labels. Longer labels win. Code and existing links retain
their meaning. Labels shorter than four characters, generic labels, ambiguous names, and
non-live, parked or released nodes do not produce automatic links. User messages are unchanged.

Reproduce the captures with:

```sh
cargo run --example chat_node_links -- artifacts/chat-node-links
```

Regression tests cover parser output, exclusions, nested Markdown, node selection without
opening a browser, assistant/user separation, spoken summaries, and the generated King's
prompt. The prompt asks for bare or backticked ids next to the name and forbids invented
Markdown schemes.

Validation passed: `cargo fmt --check`, `cargo clippy --all-targets` (no warnings), and
`cargo test` (3,639 library and 29 integration tests; the existing 20 library tests and
one doctest remain ignored).
