---
paths:
  - "src/ui.rs"
  - "src/preview.rs"
  - "src/search/**"
  - "shell/**"
---

# Terminal interface

The [usage guide](../../docs/usage.md#interactive-controls) owns shortcuts and fzf version requirements.
Run [visual checks](testing.md) whenever the interface or search behavior changes.

## Result rows

Separate fields with tabs. Keep the relative Markdown path, visible text and session ID in that order.
Append the prompt sequence in prompt mode. Ranked conversations append the winning sequence and a fifth field, `conv`.
Preview and open use field four. Only four-field rows represent individual prompts. Show only the second field.
Copy and export must retrieve full text by session and sequence because the visible text can be truncated.

Use compact source badges (`cc`, `cx`, `ag`) and the Catppuccin Mocha palette.
Keep each footer line under 66 columns so it fits an 80-column terminal.

## Reloads and preview

Read mode and filters from `FZF_PROMPT`. Keep them stable when typing or toggling bookmarks.
Pass executable and vault paths through environment variables. Leave placeholder quoting to fzf.
Live search disables fzf matching, which makes the raw mode toggle ineffective.

Pin three preview lines and hide YAML. Score distinct terms per prompt and line.
A selected prompt sequence takes precedence over a stronger match elsewhere.
Use raw Markdown line numbers in editors. Native scrolling uses focus and result events on Unix.
Use inline scrolling on Windows and older fzf versions.

The shell widget inserts a previous prompt with Alt-P. Honor `PROMPTVAULT_WIDGET_KEY` and preserve backslashes.
