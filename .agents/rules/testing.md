---
paths:
  - "tests/**"
  - "src/**"
---

# Tests

Use synthetic fixtures only. Set `HOME`, `USERPROFILE` and all source paths before launching an executable.
Clear inherited `PROMPTVAULT_*` overrides. Never read or change real agent histories.

Run `make check` for formatting, lint, dependency policy and Rust tests.
Compare SQLite rows, Markdown and CLI output with the captures from the Python implementation.
Preserve UTC timestamps and field order. Keep a SQLite writer open to test data that still resides in the WAL.

## Required terminal checks

Run `make visual` after changes to fzf, result formatting, preview or search behavior.
Use fzf 0.63 or newer. The harness drives the debug binary in a pseudo-terminal using pexpect and pyte.
Keep the reply to the `ESC[6n` cursor position request. Without it, fzf can hang.

All assertions must pass. They cover initial results, both `best-pr` queries, the 80-column footer and prompt mode.
They also cover filters while typing, bookmarks, date ranges and project cycling.
Use the uv command in [the visual suite](../../tests/visual.sh) to repeat individual cases.
