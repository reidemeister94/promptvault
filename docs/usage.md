# Usage Guide

## Installation

```bash
cargo install --locked --path .   # from this checkout
# Or build and install a native wheel
uv tool install .
```

The Rust executable includes SQLite and FTS5. A source build needs Rust and a C compiler.
Released wheels use the existing `promptvault-py` distribution name. Keep the four executables in the same directory.
When switching installers, check `pv --version` and `promptvault --version` to detect older commands on your PATH.

Optional tools:
- [fzf](https://github.com/junegunn/fzf) (0.63+ recommended for the full interface) for interactive search:
  ```bash
  brew install fzf    # macOS
  apt install fzf     # Debian/Ubuntu
  ```
- [bat](https://github.com/sharkdp/bat) for syntax-highlighted Markdown inside the preview pane.

Without `fzf`, every command falls back cleanly to plain text output.

---

## Commands

### `pv` / `pv search [QUERY]`

Browse all conversations or run an FTS5 full-text search.

```bash
pv                             # interactive browse (or 15 recent in plain mode)
pv --no-fzf                    # plain text output (15 recent conversations)
pv search "database migration" # interactive search pre-filled with a query
pv search "pytest" -n 50 --no-fzf
```

### `pv recent [N]`

Browse the last `N` conversations in fzf. Plain output lists the last `N` prompts. The default is `10`.

```bash
pv recent        # last 10
pv recent 50     # last 50
pv recent --no-fzf
```

### `pv list`

List conversations with optional filters.

```bash
pv list
pv list --date 2026-03-25
pv list --project myapp
pv list --date 2026-03-25 --project myapp -n 10 --no-fzf
```

### `pv stats`

Show vault statistics (conversations, prompts, projects, date range, and top projects). In interactive mode with `fzf`, launches a project drill-down view. Run `pv --no-fzf stats` for a static summary.

### `pv export`

Batch export prompts matching an FTS5 query (up to 1,000 results) in Markdown, JSON, or CSV format.

```bash
pv export --query "docker" --format md
pv export --query "migration" --format json --output migrations.json
pv export --query "pytest" --format csv --output tests.csv
```

### `pv shell-init`

Print an eval-able shell widget snippet for `zsh` or `bash`.

```bash
eval "$(pv shell-init zsh)"
eval "$(pv shell-init bash)"
```

Press `Alt-P` (override with `PROMPTVAULT_WIDGET_KEY`) to fuzzy-find a previous prompt and insert it directly into your command line.

### `pv-sync` or `pv sync`

Rebuild the Markdown vault and SQLite index from all detected histories. The search commands check freshness before opening the default index.
An explicit `--db` or `PROMPTVAULT_DB` pointing elsewhere opens that database without rebuilding it.
`PROMPTVAULT_OUTPUT` sets the default directory for both the index and the vault.

The sync lock serializes writers. Readers can finish an existing SQLite snapshot during a rebuild.
PromptVault stages modified Markdown files and restores earlier versions if a rename or database commit fails.
An abrupt process or machine shutdown can interrupt these file operations. Run `pv-sync` again to reconcile the vault.
Keep personal notes separate from generated files. Sync can replace generated documents and remove obsolete indexed Markdown files.
Unrelated notes and Obsidian configuration stay in place.

---

## Supported Agent Sources

`pv-sync` merges all detected tools into one vault and tags every conversation with its `source`:

| Source | Badge | Default location | Notes |
|--------|-------|------------------|-------|
| Claude Code | `cc` | `~/.claude/history.jsonl` | Also reads `~/.claude/projects/*/sessions-index.json` for titles and retains referenced paste-cache files under `PROMPTVAULT_OUTPUT/pastes/`. |
| Codex | `cx` | `~/.codex/` | Auto-detected. Reads `sessions/**/rollout-*.jsonl` plus `thread_history_*.sqlite`, `state_*.sqlite`, `session_index.jsonl`, and `history.jsonl` fallback so pruned rollouts stay indexed. Subagent rollouts are skipped. |
| Antigravity | `ag` | `~/.gemini/antigravity` and `~/.gemini/antigravity-cli` | Auto-detected. Reads user prompts from `conversations/*.db` with titles and workspaces from `conversation_summaries.db`. |

Built-in CLI slash commands (such as `/clear`, `/compact`, `/help`) and bare custom commands are filtered out during sync, while `/skill <args>` prompts with arguments are kept.

---

## Interactive Controls (fzf)

### Navigation & Actions

| Key | Action |
|-----|--------|
| `Up` / `Down` | Navigate results |
| `Shift-Up` / `Shift-Down` | Scroll preview pane |
| `Enter` | Open in `$EDITOR` at the matched line (returns to fzf) |
| `Ctrl-O` | Open in `$EDITOR` at the matched line (exits fzf) |
| `Ctrl-Y` | Copy conversations or selected prompts |
| `Ctrl-E` | Export conversations or selected prompts |
| `Ctrl-X` | Exclude item from current results (`fzf >= 0.60`) |
| `Ctrl-/` | Toggle preview pane |
| `Tab` / `Shift-Tab` | Multi-select |
| `Esc` | Quit |

### Views & Filters

| Key | Action |
|-----|--------|
| `Ctrl-T` | Toggle between conversation view (`conv> `) and prompt view (`prompt> `) |
| `Ctrl-P` | Cycle project filter |
| `Ctrl-D` | Cycle date range (`all` / `today` / `week` / `month`) |
| `Ctrl-S` | Cycle source filter (`all` / `cc` / `cx` / `ag`) |
| `Ctrl-B` | Toggle bookmark (`★`) on the selected conversation |
| `Ctrl-G` | Show only bookmarked conversations |

### Search

Type to search in real time. Queries run against SQLite FTS5 with BM25 relevance ranking and prefix matching (`pytes` matches `pytest`). Hyphens and FTS5 operators (`-`, `/`, `"`, `+`, `*`, `(`, `)`, `^`, `~`, `:`) are sanitized automatically so queries like `best-pr` or `/review` work without syntax errors.

### Preview & Open-at-Match

The bottom pane shows a live preview of the selected conversation:
- Strips YAML frontmatter and renders Markdown with `bat` when installed (plain ANSI fallback otherwise).
- Highlights query matches and shows a match summary on the header line (for example, `2 matches (#1, #3)`).
- Auto-scrolls directly to the best matching line (`fzf >= 0.46`, inline scroll fallback on older versions). In prompt view (`Ctrl-T`), locks to the exact selected prompt.
- Pressing `Enter` or `Ctrl-O` opens the Markdown file directly at the matched line in:
  - `less` (jumps to line and highlights the match pattern)
  - `vim` / `nvim` (jumps to line with `hlsearch`)
  - `nano`, `emacs`, `micro` (jumps to line)
  - `code`, `cursor`, `subl` (`-g file:line`)
- Mouse text selection works directly in the preview pane.

### Bookmarks

Filters stay active when you type, switch views or toggle bookmarks. Press `Ctrl-B` to bookmark (`★`) any conversation and `Ctrl-G` to filter to bookmarked conversations only. Bookmarks are stored in `tags.db` alongside `prompts.db` and survive every `pv-sync` rebuild.

### Copy & Export

Use `Tab` to select multiple results. Prompt mode uses the complete prompt text, including line breaks.
- `Ctrl-Y` copies the selected conversation Markdown files to the clipboard.
- `Ctrl-E` exports the selected conversation Markdown files. On macOS, it opens a native "Save As" dialog and reveals the file in Finder. On Linux, it uses `zenity` when available or falls back to `~/Desktop/promptvault-export.md`.

---

## fzf Version Compatibility

`promptvault` enables features based on the installed `fzf` version:

| Feature | Min fzf version |
|---------|----------------|
| Basic interactive browse & preview | any |
| `Ctrl-O` open and exit on Unix | 0.38+ |
| Mode toggle, project/date/source/bookmark filters, preview match scroll | 0.46+ |
| tmux popup and line highlight | 0.53+ |
| Ghost placeholder text | 0.54+ |
| Rounded input and preview section borders | 0.58+ |
| `Ctrl-X` exclude item | 0.60+ |
| 24-bit Catppuccin Mocha palette | 0.62+ |
| Footer keybinding hints | 0.63+ |

---

## Clipboard Support

`Ctrl-Y` auto-detects the platform clipboard tool:

| Platform | Tool |
|----------|------|
| macOS | `pbcopy` |
| Linux (Wayland) | `wl-copy` |
| Linux (X11) | `xclip` or `xsel` |

If no clipboard tool is found, the `Ctrl-Y` binding is omitted.

---

## Markdown Vault

`pv-sync` writes an Obsidian-compatible vault:

```text
~/.claude/prompt-library/vault/
├── _index.md
└── 2026/
    └── 03/
        ├── 2026-03-25__c792e74f__refactor-user-auth.md
        └── ...
```

Each file includes YAML frontmatter (`session_id`, `project`, `started`, `ended`, `prompt_count`, `source`, `tags`) followed by timestamped prompt sections. Open the `vault/` directory directly in Obsidian.

---

## Real-Time Capture (Claude Code)

Capture Claude Code prompts the moment you submit them by adding a `UserPromptSubmit` hook to `~/.claude/hooks.json`:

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

The hook always exits successfully without output. It appends events to `~/.claude/prompt-library/capture.jsonl`.

---

## Environment Variables

| Variable | Default | Purpose |
|----------|---------|---------|
| `PROMPTVAULT_HISTORY` | `~/.claude/history.jsonl` | Claude Code input history |
| `PROMPTVAULT_OUTPUT` | `~/.claude/prompt-library` | Output root (`prompts.db`, `tags.db`, `vault/`, `pastes/`) |
| `PROMPTVAULT_DB` | `~/.claude/prompt-library/prompts.db` | SQLite database path |
| `PROMPTVAULT_VAULT` | `~/.claude/prompt-library/vault` | Markdown vault directory |
| `PROMPTVAULT_PROJECTS` | `~/.claude/projects` | Claude Code session summaries |
| `PROMPTVAULT_PASTE_CACHE` | `~/.claude/paste-cache` | Claude Code paste cache directory |
| `PROMPTVAULT_CAPTURE_LOG` | `~/.claude/prompt-library/capture.jsonl` | Hook capture log |
| `PROMPTVAULT_CODEX_HOME` | `~/.codex` | Codex home (`state_*.sqlite`, `thread_history_*.sqlite`, `history.jsonl`) |
| `PROMPTVAULT_CODEX_SESSIONS` | `~/.codex/sessions` | Codex rollout sessions directory |
| `PROMPTVAULT_ANTIGRAVITY` | `~/.gemini/antigravity` + `~/.gemini/antigravity-cli` | Antigravity roots (`os.pathsep`-separated) |
| `PROMPTVAULT_WIDGET_KEY` | `\ep` | Shell widget keybinding (`Alt-P`) |
| `EDITOR` | `less` | Editor or pager used by `Enter` / `Ctrl-O` |
