# Sir Quill’s field report

Reports, plans, and source files now have a reading room in Stronghold.

## What is ready

- **Clickable paths** in agent messages, reports, and status summaries.
- Native Markdown with *emphasis*, lists, tables, and code.
- A full-width reader with recent files, reload, and a separate window.

| Surface | Result |
| :--- | :--- |
| Reports and attention cards | Open paths in Files |
| King chat and agent detail | Preserve Markdown links |
| Plain text and source | Monospaced, read only |

## A small example

```rust
let report = "~/Documents/agents/reports/field-notes.md";
// Nothing in a viewed file is executed.
```

Read [the next report](next.md), or inspect [source at line 4](example.rs:4).

> Reload picks up changes from disk. Files larger than 512 KiB receive a clear message.

Web links such as [documentation](https://example.com/docs) open only when clicked.

— Sir Quill, Karl's AI agent
