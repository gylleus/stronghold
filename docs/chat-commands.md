# Commands in dwarf chat

Select a live Claude Code or Codex dwarf, wait for its prompt, and send `! pwd`
or `!pwd`. Stronghold runs it in that CLI's session, with the CLI's working
directory and environment. The command and completed output appear in Chat;
Screen remains available for live progress and interactive terminal prompts.
Stronghold never starts a shell in its own working directory.

An agent's bang command in inline code, a standalone line, or a code block gets
a highlighted card. **Review command…** opens a dialog naming the target dwarf
and showing the exact command. **Run command** sends it; Cancel/Esc sends nothing.
The suggestion is copied when clicked, so later agent text cannot change what
is being confirmed. Switching to another dwarf dismisses that review. An existing
reply draft is preserved. Ambiguous prose, links, and mixed shell scripts do not
get run buttons; copy and review those manually.

## Native CLI behavior

Verified on 2026-10-22 with Claude Code 2.1.308 and Codex CLI 0.162.1, including
isolated Orca terminals running `printf` smoke commands. Both support shell mode:

- Claude: send raw `!` without Enter, then paste the command without the bang and
  submit Enter. The mode key and command are one queued Stronghold action; a
  refused first write stops the second. Claude records `<bash-input>` followed by
  `<bash-stdout>`/`<bash-stderr>`. Chat retains both streams as literal output.
- Codex: paste the entire `! command` line and submit Enter. Codex strips the bang
  at submission and invokes its native user-shell operation. Its rollout stores
  a `<user_shell_command>` message with `<command>` and `<result>` (including exit
  code). Chat renders this once, ignoring duplicate event records.

Sources: [Claude interactive mode](https://code.claude.com/docs/en/interactive-mode#shell-mode-with-prefix),
[Codex 0.162.1 input submission](https://github.com/openai/codex/blob/rust-v0.162.1/codex-rs/tui/src/chatwidget/input_submission.rs),
[Codex shell record tests](https://github.com/openai/codex/blob/rust-v0.162.1/codex-rs/core/src/user_shell_command_tests.rs).

For unidentified or unsupported agents, the draft stays intact with an Open in
Orca explanation. There is no guessed host-shell or model-prompt fallback. Busy
agents and detected choice/permission menus reject shell submissions until the
normal prompt returns. Empty bangs and terminal control characters are rejected.
On a transport failure, inspect Screen before retrying: the CLI may already have
accepted part or all of the submission. There is no automatic retry.

## Other terminal affordances

Slash commands already pass through unchanged. Claude's local slash-command
output now appears in Chat as well. Esc, guarded Ctrl-C (Interrupt), Enter and
prompt navigation buttons use the same Orca terminal input paths. **Shift-Tab**
sends the CLI's mode-toggle key without Enter. **Keys…** offers bare lowercase
and uppercase letters and Ctrl-A through Ctrl-Z; Ctrl-C stays on the guarded
Interrupt button. Confirmation prompts show y/n directly under the live prompt.

**Scrollback** reads retained terminal output on a background thread. Refresh
output takes a new snapshot; Load more history raises the request from 1,000 to
at most 10,000 rows. Orca may already have discarded older output, and TUI redraws
can appear as repeated fragments. **Chat** remains the clean Claude/Codex session
transcript; **Screen** remains the current rendered terminal. Scrollback never
feeds prompt detection or terminal input.

Report and alert web links open in the dwarf's Orca worktree when it can be
resolved, with the default browser as fallback. Absolute report file paths keep
opening locally.

Follow-ups requiring more than a small change: slash/skill autocomplete and
argument discovery; command history; interactive shell stdin and live streaming
output in Chat; robust detection of existing terminal drafts/modes. Until then,
Screen/Open in Orca handles these cases. Shell output uses the existing transcript size cap (8,000 characters).

The King's SDK-backed chat has no interactive TUI; its suggestion action stages
text in the composer for review, rather than executing a native shell command.

## Validation

`cargo test` covers bang parsing, native input ordering and refused writes,
suggestion detection and highlighted rendering, explicit confirmation/cancel,
target binding, disabled terminals, draft preservation, and both transcript
formats. `examples/chat_history` can preview `tests/fixtures/chat/shell-commands.jsonl`.
