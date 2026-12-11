<p align="center">
  <img src="docs/images/social-preview.svg" alt="promptvault" width="100%"/>
</p>

<p align="center">
  <a href="https://pypi.org/project/promptvault-py/"><img src="https://img.shields.io/pypi/v/promptvault-py?style=flat-square&amp;color=blue&amp;v=2" alt="PyPI"/></a>
  <a href="https://github.com/reidemeister94/promptvault/actions/workflows/ci.yml"><img src="https://img.shields.io/github/actions/workflow/status/reidemeister94/promptvault/ci.yml?style=flat-square&amp;label=CI" alt="CI"/></a>
  <a href="LICENSE"><img src="https://img.shields.io/github/license/reidemeister94/promptvault?style=flat-square" alt="License"/></a>
  <a href="https://github.com/reidemeister94/promptvault/stargazers"><img src="https://img.shields.io/github/stars/reidemeister94/promptvault?style=flat-square&amp;color=yellow" alt="Stars"/></a>
  <img src="https://img.shields.io/badge/python-3.10+-3776ab?style=flat-square&amp;logo=python&amp;logoColor=white" alt="Python 3.10+"/>
  <img src="https://img.shields.io/badge/dependencies-zero-22c55e?style=flat-square" alt="Zero Dependencies"/>
</p>

<p align="center">
  <b>Your Claude Code, Codex & Antigravity conversations, searchable forever.</b>
</p>

---

## The Problem

Claude Code (`~/.claude/history.jsonl`), Codex (`~/.codex/sessions/`) and Antigravity (`~/.gemini/antigravity*/`) store conversations — not searchable, not browsable, not persistent. The agents compact and delete old sessions without warning.

**pv** turns that history into a **searchable markdown library + SQLite database**. It auto-detects Codex and Antigravity and merges every agent into one vault, tagging each conversation by source (`cc` = Claude Code, `cx` = Codex, `ag` = Antigravity) with a `ctrl-s` filter to narrow by agent. Browse in Obsidian, search from the terminal with fzf. Zero dependencies. Pure stdlib.

<p align="center">
  <img src="docs/images/terminal-demo.svg" alt="pv in action" width="100%"/>
</p>

---

## Quick Start

```bash
# recommended — fast, isolated, always on PATH
uv tool install promptvault-py

# alternative — same idea, traditional tool
pipx install promptvault-py

pv-sync                        # sync your Claude Code history
pv                             # browse conversations
pv search "database migration" # full-text search

# upgrade to latest version
uv tool upgrade promptvault-py   # or: pipx upgrade promptvault-py
```

> Don't have uv? `curl -LsSf https://astral.sh/uv/install.sh | sh` ([docs](https://docs.astral.sh/uv/getting-started/installation/))
>
> Don't have pipx? `brew install pipx` or `pip install --user pipx` ([docs](https://pipx.pypa.io/stable/installation/))

Both tools install `pv` into an **isolated virtualenv** and symlink the executable to `~/.local/bin/`, so it's available globally — no environment activation needed.

> `pv` is the short alias. `promptvault` / `promptvault-sync` also work.

Optional: install [fzf](https://github.com/junegunn/fzf) for the interactive UI (`brew install fzf` / `apt install fzf`). Without it, pv falls back to plain text.

---

## How It Works

<p align="center">
  <img src="docs/images/how-it-works.svg" alt="How pv works" width="100%"/>
</p>

`pv-sync` reads Claude Code's `history.jsonl`, Codex's rollout sessions (if `~/.codex/` exists) and the prompts you send to Gemini in Antigravity, both the desktop app and the `agy` CLI (if `~/.gemini/antigravity/` or `~/.gemini/antigravity-cli/` exists). It groups prompts by conversation and generates:

1. **Markdown vault** — One `.md` per conversation, `YYYY/MM/` structure, YAML frontmatter (incl. `source`). Drop into Obsidian.
2. **SQLite database** — FTS5 full-text search with BM25 ranking. Millisecond queries. Each conversation keeps its `source`.

Each sync rebuilds the vault and index, resolves pasted-text placeholders, deduplicates prompts, filters slash commands, and cleans whitespace.

Promptvault keeps referenced Claude Code paste files under `PROMPTVAULT_OUTPUT/pastes/` so later syncs can restore the full text after Claude Code removes its cache. If a paste is already missing on the first sync, restore a copy of its cache file to recover it.

---

## Commands

All commands launch **fzf** by default (split pane: conversation list + live preview). Add `--no-fzf` for plain text.

| Command | Description |
|---------|-------------|
| `pv` | Browse all conversations interactively |
| `pv search "query"` | Full-text search ranked by relevance |
| `pv recent [N]` | Last N conversations (default 20) |
| `pv list [--date DATE] [--project NAME]` | Filter by date or project |
| `pv stats` | Vault overview |
| `pv-sync` | Rebuild vault + database |

**Controls:**

| Key | Action |
|-----|--------|
| `Enter` | Open in `$EDITOR` (returns to fzf) |
| `Ctrl-O` | Open in `$EDITOR` (exits fzf) |
| `Ctrl-T` | Toggle conversation / prompt view |
| `Ctrl-P` | Cycle project filter |
| `Ctrl-D` | Cycle date range (all/today/week/month) |
| `Ctrl-B` | Toggle bookmark on selected conversation |
| `Ctrl-G` | Show only bookmarked conversations |
| `Ctrl-Y` | Copy to clipboard |
| `Ctrl-E` | Export to file (save dialog) |
| `Ctrl-X` | Exclude from results |
| `Ctrl-/` | Toggle preview |
| `Tab` | Multi-select |
| `Esc` | Quit |

> Full documentation: [docs/usage.md](docs/usage.md)

---

## Shell Widget

Insert a previous prompt directly into your command line with `Alt-P`:

```bash
# Add to your shell config:
eval "$(pv shell-init zsh)"    # or bash
```

Customise the key with `PROMPTVAULT_WIDGET_KEY` (default: `\ep` = Alt-P).

---

## Real-Time Capture

A Claude Code hook captures prompts the moment you send them — no sync needed.

Add to `~/.claude/hooks.json`:

```json
{
  "hooks": {
    "UserPromptSubmit": [{
      "hooks": [{
        "type": "command",
        "command": "python3 /path/to/promptvault/promptvault/hook.py",
        "timeout": 5000
      }]
    }]
  }
}
```

Fast (<50ms), silent (no stdout), safe (errors swallowed). Captures to `~/.claude/prompt-library/capture.jsonl`.

> **Windows:** use `python` instead of `python3` and backslash paths.

---

## Markdown Vault

Each conversation becomes an Obsidian-compatible `.md` with YAML frontmatter:

```
~/.claude/prompt-library/vault/
├── _index.md
├── 2026/
│   └── 03/
│       ├── 2026-03-25__c792e74f__refactor-user-auth.md
│       └── ...
```

Open as an Obsidian vault. The Calendar plugin works well for browsing.

---

## Environment Variables

| Variable | Default |
|----------|---------|
| `PROMPTVAULT_HISTORY` | `~/.claude/history.jsonl` |
| `PROMPTVAULT_OUTPUT` | `~/.claude/prompt-library` |
| `PROMPTVAULT_DB` | `~/.claude/prompt-library/prompts.db` |
| `PROMPTVAULT_VAULT` | `~/.claude/prompt-library/vault` |
| `PROMPTVAULT_PROJECTS` | `~/.claude/projects` |
| `PROMPTVAULT_PASTE_CACHE` | `~/.claude/paste-cache` |
| `PROMPTVAULT_CAPTURE_LOG` | `~/.claude/prompt-library/capture.jsonl` |
| `PROMPTVAULT_CODEX_SESSIONS` | `~/.codex/sessions` |
| `PROMPTVAULT_ANTIGRAVITY` | `~/.gemini/antigravity:~/.gemini/antigravity-cli` (`:`-separated roots) |

---

## Contributing

Contributions welcome! See [CONTRIBUTING.md](CONTRIBUTING.md). 340 tests, all synthetic data.

```bash
git clone https://github.com/reidemeister94/promptvault.git
cd promptvault
uv tool install --editable .   # global "pv" that tracks your local source
make setup-dev-env
make test && make lint
```

---

## License

MIT

---

<p align="center">
  <b>If pv saves your prompts, save us a </b><a href="https://github.com/reidemeister94/promptvault/stargazers"><img src="https://img.shields.io/github/stars/reidemeister94/promptvault?style=social" alt="Star on GitHub"/></a>
</p>

<p align="center">
  <a href="https://github.com/reidemeister94/promptvault/issues">Report an issue</a> &middot; <a href="CONTRIBUTING.md">Contribute</a>
</p>
