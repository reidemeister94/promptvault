<p align="center">
  <img src="docs/images/social-preview.svg" alt="promptvault — Your Claude Code, Codex, and Antigravity conversations, searchable forever." width="100%"/>
</p>

<p align="center">
  <a href="https://pypi.org/project/promptvault-py/"><img src="https://img.shields.io/pypi/v/promptvault-py?style=flat-square&amp;color=b4befe&amp;labelColor=313244" alt="PyPI"/></a>
  <a href="https://github.com/reidemeister94/promptvault/actions/workflows/ci.yml"><img src="https://img.shields.io/github/actions/workflow/status/reidemeister94/promptvault/ci.yml?style=flat-square&amp;label=CI&amp;labelColor=313244" alt="CI"/></a>
  <a href="LICENSE"><img src="https://img.shields.io/github/license/reidemeister94/promptvault?style=flat-square&amp;color=a6adc8&amp;labelColor=313244" alt="License"/></a>
  <img src="https://img.shields.io/badge/Rust-2024-89b4fa?style=flat-square&amp;labelColor=313244" alt="Rust 2024"/>
  <img src="https://img.shields.io/badge/SQLite-bundled-a6e3a1?style=flat-square&amp;labelColor=313244" alt="SQLite bundled"/>
</p>

---

You solved a tricky migration or wrote the exact debugging prompt two weeks ago — was it in Claude Code, Codex, or Antigravity? Coding agents scatter history across JSONL logs, pruned rollout files, and opaque SQLite databases, compacting and deleting old sessions without warning.

**promptvault** (`pv`) pulls all three into **one local Markdown vault + SQLite FTS5 index**. Search every prompt across every agent in milliseconds with `fzf`, jump straight to the matching line in your preview or `$EDITOR`, or browse the vault in Obsidian. Completely offline, zero runtime dependencies, plain files you own forever.

<p align="center">
  <img src="docs/images/terminal-demo.svg" alt="pv interactive terminal search with source badges, live preview, and highlighted matches" width="100%"/>
</p>

---

## Quick Start

```bash
# Build and install this checkout with Cargo
cargo install --locked --path .

pv-sync                        # index all detected agent histories
pv                             # browse interactively with fzf
pv search "database migration" # full-text search ranked by relevance
```

The release binaries run without Python or a separate SQLite installation.
PyPI keeps the package name `promptvault-py` for `uv tool install` and `pipx install`.
Use `uv tool install .` to install this checkout through the existing packaging workflow.

Existing vaults, bookmarks and paste archives work in place. Use `pv hook` for new capture configurations.
Choose one installer so your shell finds the same version of all four commands.

> Both `pv` / `pv-sync` and the full names `promptvault` / `promptvault-sync` are installed on `PATH`.
>
> Optional tools: [fzf](https://github.com/junegunn/fzf) (`brew install fzf` / `apt install fzf`) for the interactive TUI, and [bat](https://github.com/sharkdp/bat) for syntax-highlighted previews. Without `fzf`, every command falls back to plain text.

---

## Why promptvault

- **One search across every coding agent** — Auto-detects Claude Code (`cc`), Codex (`cx`), and Antigravity (`ag`, desktop and `agy` CLI). Every conversation is tagged by source and filterable with `Ctrl-S`.
- **Your history stops disappearing** — Writes plain `YYYY/MM/` Markdown files with YAML frontmatter (ready for Obsidian), reads Codex SQLite history after rollout files are pruned, and archives Claude Code paste-cache files so full pasted text survives cache cleanup.
- **Jump to the exact line, not just the file** — SQLite FTS5 with BM25 ranking, match summary (`2 matches (#1, #3)`), live preview auto-scrolled to the best match, and `Enter` / `Ctrl-O` opening `$EDITOR` directly on that line (`less`, `vim`/`nvim`, `nano`, `emacs`, `micro`, `code`, `cursor`, `subl`).
- **Built for terminal workflows** — Filter by project (`Ctrl-P`), date (`Ctrl-D`), source (`Ctrl-S`), or persistent bookmarks (`Ctrl-B` / `Ctrl-G`); multi-select copy (`Ctrl-Y`) or export (`Ctrl-E`, `pv export`); recall past prompts directly on your shell command line with `Alt-P`.
- **Native Rust CLI** uses bundled SQLite with FTS5. Only interactive browsing requires `fzf`.

---

## How It Works

<p align="center">
  <img src="docs/images/how-it-works.svg" alt="How promptvault merges Claude Code, Codex, and Antigravity into a Markdown vault and SQLite FTS5 database" width="100%"/>
</p>

`pv-sync` auto-detects and merges every available history source:

- **Claude Code** (`cc`) — `~/.claude/history.jsonl` plus session summaries and paste cache. Referenced paste files are archived under `PROMPTVAULT_OUTPUT/pastes/` so future rebuilds keep the full text after Claude Code clears its cache.
- **Codex** (`cx`) — `~/.codex/sessions/**/rollout-*.jsonl` merged with `thread_history_*.sqlite`, `state_*.sqlite`, `session_index.jsonl`, and `history.jsonl` fallback so older pruned rollouts stay searchable.
- **Antigravity** (`ag`) — `~/.gemini/antigravity/` (desktop) and `~/.gemini/antigravity-cli/` (`agy`), decoding user prompts from `conversations/*.db` with workspace and title metadata from `conversation_summaries.db`.

Each sync removes consecutive duplicates and filters CLI commands while keeping `/skill <args>` prompts. It rebuilds `prompts.db` in a transaction and rewrites only changed Markdown files. Bookmarks live in a separate `tags.db` and survive every rebuild. `pv` also auto-syncs whenever the database is stale.

---

## Commands

All browse and search commands launch **fzf** by default. Pass `--no-fzf` for plain text output (`pv search "query" --no-fzf`, `pv --no-fzf stats`).

| Command | Description |
|---------|-------------|
| `pv` | Browse all conversations interactively |
| `pv search [QUERY]` | Full-text search ranked by BM25 relevance |
| `pv recent [N]` | Show the last `N` conversations (default: `10`) |
| `pv list [--date DATE] [--project NAME]` | Filter conversations by date or project |
| `pv stats` | Vault overview and interactive project drill-down |
| `pv export --query QUERY [--format md\|json\|csv]` | Batch export matching prompts to stdout or `--output FILE` |
| `pv shell-init zsh\|bash` | Print the `Alt-P` shell widget snippet |
| `pv hook` | Read a Claude Code event from stdin and append it to the capture log |
| `pv-sync` or `pv sync` | Rebuild the Markdown vault and SQLite index |

### Keybindings

| Key | Action |
|-----|--------|
| `Enter` | Open in `$EDITOR` at the matched line (returns to fzf) |
| `Ctrl-O` | Open in `$EDITOR` at the matched line (exits fzf) |
| `Ctrl-T` | Toggle conversation / prompt view |
| `Ctrl-P` | Cycle project filter |
| `Ctrl-D` | Cycle date range (`all` / `today` / `week` / `month`) |
| `Ctrl-S` | Cycle source filter (`all` / `cc` / `cx` / `ag`) |
| `Ctrl-B` | Toggle bookmark (`★`) |
| `Ctrl-G` | Toggle bookmarked-only filter |
| `Ctrl-Y` | Copy full conversations or selected prompt text |
| `Ctrl-E` | Export conversations or selected prompts to Markdown |
| `Ctrl-X` | Exclude item from current results |
| `Ctrl-/` | Toggle preview pane |
| `Shift-Up` / `Shift-Down` | Scroll preview |
| `Tab` | Multi-select |
| `Esc` | Quit |

See [docs/usage.md](docs/usage.md) for the full command reference, fzf version matrix, clipboard support, and vault layout.

---

## Shell Widget & Real-Time Capture

**Shell widget** — Insert a previous prompt directly into your command line with `Alt-P` (override via `PROMPTVAULT_WIDGET_KEY`):

```bash
eval "$(pv shell-init zsh)"    # or bash
```

**Claude Code hook** — Capture prompts as soon as you submit them (silent, best effort) by adding to `~/.claude/hooks.json`:

```json
{
  "hooks": {
    "UserPromptSubmit": [{
      "hooks": [{
        "type": "command",
        "command": "pv hook",
        "timeout": 5000
      }]
    }]
  }
}
```

> The original `promptvault/hook.py` path forwards to the installed native command for older configurations.

---

## Configuration

Every path has a sensible default and can be overridden via environment variables:

| Variable | Default |
|----------|---------|
| `PROMPTVAULT_HISTORY` | `~/.claude/history.jsonl` |
| `PROMPTVAULT_OUTPUT` | `~/.claude/prompt-library` |
| `PROMPTVAULT_DB` | `~/.claude/prompt-library/prompts.db` |
| `PROMPTVAULT_VAULT` | `~/.claude/prompt-library/vault` |
| `PROMPTVAULT_PROJECTS` | `~/.claude/projects` |
| `PROMPTVAULT_PASTE_CACHE` | `~/.claude/paste-cache` |
| `PROMPTVAULT_CAPTURE_LOG` | `~/.claude/prompt-library/capture.jsonl` |
| `PROMPTVAULT_CODEX_HOME` | `~/.codex` |
| `PROMPTVAULT_CODEX_SESSIONS` | `~/.codex/sessions` |
| `PROMPTVAULT_ANTIGRAVITY` | `~/.gemini/antigravity` + `~/.gemini/antigravity-cli` (`os.pathsep`-separated) |
| `PROMPTVAULT_WIDGET_KEY` | `\ep` (`Alt-P`) |
| `EDITOR` | `less` |

---

## Contributing

Contributions are welcome. See [CONTRIBUTING.md](CONTRIBUTING.md) for guidelines. All tests use synthetic histories in temporary directories.

```bash
git clone https://github.com/reidemeister94/promptvault.git
cd promptvault
make setup-dev-env
make check
make visual
```

## License

[MIT](LICENSE)
