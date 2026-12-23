## [Unreleased]

## [0.1.1] - 2026-12-23

### Fixed

- Rank complete phrases before prefixes, nearby terms and scattered matches
- Show the newest conversations and prompts first within each match group
- Open the best matching prompt in the preview and editor while preserving whole-conversation copy and export

## [0.1.0] - 2026-12-23

### Added

- Search Antigravity desktop and CLI prompts alongside Claude Code and Codex
- Jump to matching lines in the preview and supported editors
- Capture Claude Code events with `pv hook` and rebuild with `pv sync`

### Changed

- Ship native Rust executables with bundled SQLite FTS5 under the existing package and command names
- **BREAKING** Replace Python module entry points with native commands. Reinstall editable checkouts after upgrading.
- Rebuild the index in a transaction and stage only changed vault files
- Preserve unrelated notes and restore earlier files if publication fails

### Fixed

- Separate sessions sharing an old Markdown path while preserving the original file owner
- Read current Codex messages and recover pruned sessions from available SQLite or JSONL history
- Retain referenced Claude Code pastes across cache cleanup
- Keep custom skill prompts with arguments and skip subagent rollouts
- Preserve active filters while typing and copy selected prompts without truncation
- Honor custom Bash widget shortcuts and preserve backslashes in recalled prompts

## 0.0.11 (2026-07-10)

### Feat

- support Codex CLI conversations alongside Claude Code

### Fix

- align docs

## 0.0.10 (2026-03-30)

## 0.0.9 (2026-03-30)

## 0.0.8 (2026-03-30)

### Feat

- improvements

### Fix

- improvements to ui

## 0.0.7 (2026-03-26)

### Feat

- add bookmarks and other improvements

### Fix

- adjust graphics
- improve readme

## 0.0.6 (2026-03-26)

### Fix

- improve UI and enable text selection

## 0.0.5 (2026-03-26)

### Feat

- add multi conv export and copy

### Fix

- improvements

## 0.0.4 (2026-03-26)

### Fix

- add tests

## 0.0.3 (2026-03-26)

### Fix

- search also in pasted long snippets of text
- improve instructions

## 0.0.2 (2026-03-26)

### Fix

- minor fixes to readme

## 0.0.1 (2026-03-26)

### Feat

- add tests
- codebase

### Fix

- minor adjustments
- adjust readme
- minor fixes
- add alias
- improve docs
- minor improvements
- minor fixes
- improvements and tests
- add chronicle
- minor fixes
- minor fixes
- adjustments
- improvements
- fix readme
