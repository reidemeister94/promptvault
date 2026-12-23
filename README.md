---
type: entrypoint
description: Install PromptVault, search local agent prompts and upgrade an existing vault.
---

# PromptVault

<p align="center">
  <img src="docs/images/social-preview.svg" alt="PromptVault searches Claude Code, Codex and Antigravity prompts." width="100%"/>
</p>

[![PyPI](https://img.shields.io/pypi/v/promptvault-py)](https://pypi.org/project/promptvault-py/)
[![CI](https://github.com/reidemeister94/promptvault/actions/workflows/ci.yml/badge.svg)](https://github.com/reidemeister94/promptvault/actions/workflows/ci.yml)
[![License](https://img.shields.io/github/license/reidemeister94/promptvault)](LICENSE)

Find a prompt even when you forget which coding agent you used.
PromptVault reads local histories from Claude Code, Codex and Antigravity, including the `agy` CLI.
It saves your prompts as Markdown and builds a searchable SQLite index. The Rust executable bundles SQLite with full-text search.

## Install and search

Install the [PyPI package](https://pypi.org/project/promptvault-py/) with uv.
For an interactive browser on macOS, install [fzf](https://github.com/junegunn/fzf) with `brew install fzf`.

```sh
uv tool install promptvault-py
pv --version
pv-sync
pv search "database migration"
```

Run `pv` to browse everything. Use `pv search "database migration" --no-fzf` for terminal output or scripts.
Without fzf, `pv` prints the last 15 prompts.
`pv` and `pv-sync` are aliases for `promptvault` and `promptvault-sync`.

<p align="center">
  <img src="docs/images/terminal-demo.svg" alt="The conversation browser with a live search and matching Markdown preview." width="100%"/>
</p>

## Find and reuse a prompt

- Press `Ctrl-S` to cycle through Claude Code (`cc`), Codex (`cx`) and Antigravity (`ag`).
- Press `Ctrl-T` to switch from conversations to individual prompts. Use `Ctrl-Y` to copy the full selection.
- Press `Enter` to open the matching line in your editor. Press `Ctrl-B` to bookmark the conversation.
- Run `pv export --query docker --format json --output docker.json` to save matching prompts.

The [usage guide](docs/usage.md) covers filters, keybindings, exports, the shell widget and optional Claude Code capture.

## Understand what sync keeps

<p align="center">
  <img src="docs/images/how-it-works.svg" alt="The three sources feed a Markdown vault and SQLite search index." width="100%"/>
</p>

Open `~/.claude/prompt-library/vault/` in Obsidian or any Markdown editor.
Each file groups your prompts by session. The files omit assistant replies.
PromptVault keeps bookmarks in a separate database and archives Claude paste files it can still read.

Sync rebuilds the index from available histories. A deleted source can disappear from the next build.
Back up important prompts and keep personal notes separate from generated files.
Prompts, pastes and exports may contain private information.

## Upgrade or build from source

For an existing PyPI installation, run `uv tool upgrade promptvault-py` or `pipx upgrade promptvault-py`.
The native CLI reuses existing vaults, bookmarks and paste archives. The standalone executable needs no Python interpreter.

For a source checkout, install rustup and a C compiler, then run `cargo install --locked --path .`.
Alternatively, run `uv tool install .`. Use one installer to keep all four commands on the same version.
See the [installation guide](docs/usage.md#installation) for editable installs and troubleshooting.

## Project references

- [Local index](docs/data-model.md) explains how prompts, Markdown and bookmarks relate.
- [Contributing](CONTRIBUTING.md) covers development, tests and packaging.
- [Changelog](CHANGELOG.md) lists changes by release.
- [MIT license](LICENSE) covers use and distribution.
