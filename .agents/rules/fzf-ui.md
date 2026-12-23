---
paths:
  - "src/ui.rs"
  - "src/preview.rs"
  - "src/search/**"
  - "shell/**"
---

# fzf interface

The binding and version tables in [the usage guide](../../docs/usage.md) describe the public controls.
Always run `make visual` after a UI or search change.

- Each tab-separated row contains the relative Markdown path, visible text and session ID.
  Prompt rows append the sequence number. Copy and export look up the original text by session and sequence.
- Only the second field is visible. Keep short badges for Claude Code (cc), Codex (cx) and Antigravity (ag).
  Use the Catppuccin Mocha palette and keep each footer line under 66 columns.
- Reloads read mode and filters from FZF_PROMPT. Keep the prompt markers stable across keystrokes and bookmark toggles.
  Pass executable and vault paths through environment variables. Leave placeholder quoting to fzf.
- The preview pins three header lines and hides YAML. It scores distinct query terms per prompt and per line.
  A selected sequence takes precedence. The editor uses the raw Markdown line number.
- On older versions use inline scrolling. Native scrolling uses the focus and result events.
  The disabled matcher makes fzf raw mode ineffective for live search.
- The shell widget inserts a selected prompt with Alt-P. PROMPTVAULT_WIDGET_KEY overrides the shortcut.
