---
paths:
  - "tests/**"
  - "src/**"
---

# Testing

Run `make check` for formatting, lint, dependency policy and the Rust tests.
Use synthetic fixtures only. Set HOME, USERPROFILE and the PROMPTVAULT input paths before launching an executable.
Never read real Claude Code, Codex or Antigravity histories in tests.

The Rust contract tests compare Markdown, SQLite rows and CLI output with captures from the Python implementation.
Keep UTC timestamps and field order stable. Exercise uncheckpointed WAL data with an open SQLite writer.

## Mandatory visual checks

Run `make visual` after any change to fzf, result formatting, preview or search behavior.
The script builds the debug binary and drives fzf in a real PTY with pexpect and pyte.
The harness replies to the cursor position request ESC[6n. Without this reply fzf can hang.
Use fzf 0.63 or newer for all checks.

The suite covers initial results, both `best-pr` queries, prompt mode, the footer at 80 columns,
filter persistence while typing, favorites, date and project cycling.
All assertions must pass. Run individual cases with the same uv command as `tests/visual.sh`.
