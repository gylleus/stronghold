# Agent traffic transcript fixtures

Captured locally on 2026-11-10 for myr-cgfg. These are Claude transcripts and a
Codex rollout from Orca-managed Stronghold worktrees, excluding Envoy sessions.
IDs, timestamps, task names, bodies and paths are redacted. The record shape,
CLI provenance fields, and delivery notice grammar are retained.

- Claude mailbox notice and clan event: session `16a8f139-a837-4d74-906f-ad4a126ae672`.
- Claude King send: `inspector-dwarf`, session `44b5213f-5641-42e7-856d-296f1674ef58`.
- Claude whip: `lorekeeper`, session `74dd7af5-3229-4407-b21d-a9b5aae017ec`.
- Codex mailbox notice: rollout `2026-10-27T09-30-29-01a17c7b-797f-7ab3-adac-215bb4ab4f13`.

Claude recorded the terminal-injected traffic with `origin.kind: human`,
`promptSource: typed`, and `turnOrigin: human`. Those fields are not trustworthy
human authorship evidence. The classifier prefers Orca's structured `from`
envelope, then agent origin, then the legacy generated wire formats. The
`from.kind: human` case and direct Stronghold user input bypass the legacy
markers. On legacy transcripts a literal user-written `King: ` or `Stronghold:`
prefix is indistinguishable from terminal injection; the reserved prefix is
classified as traffic, and remains accessible through the toggle.

The structured `from.kind: agent` / `orchestration.message: mail-notice` and the
bus envelope unit samples follow the installed Orca runtime's `NWs`/`MUd` and
`mR` formatters in `Orca.app/Contents/Resources/orcad-template/orcad-server.js`.
The bus format has a sender header, Subject line, reply instruction and a
60-character separator. They are formatter-based samples, not captured records.

Run `cargo run --example chat_agent_traffic -- artifacts/chat-agent-traffic`
for desktop and narrow captures. This uses the real transcript conversation
renderer and the offscreen GPU helper, with no visible window or live terminal
access. Before captures restore the old `User` classification for these records;
after captures use their parsed classification. The UI regression test first
failed on the old path with a delivery notice rendered in a user bubble.
