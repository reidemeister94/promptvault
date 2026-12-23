---
type: guide
description: Run PromptVault, filter agent history, export prompts and diagnose missing results.
---

# Using PromptVault

## Installation

Choose one method. Each installs `promptvault`, `pv`, `promptvault-sync` and `pv-sync` together.

| Source | Install | Update |
| --- | --- | --- |
| PyPI with uv | `uv tool install promptvault-py` | `uv tool upgrade promptvault-py` |
| PyPI with pipx | `pipx install promptvault-py` | `pipx upgrade promptvault-py` |
| Local checkout with Cargo | `cargo install --locked --path .` | Repeat after pulling changes |
| Local checkout with uv | `uv tool install .` | `uv tool install --reinstall .` |

Wheels are prebuilt packages for specific platforms. If no compatible wheel exists, a source build needs Rust and a C compiler.
The Python package requires Python 3.10 or later for installation. The installed binaries run independently.

For an editable checkout, run `uv tool install --reinstall --editable .` from the repository after Rust changes.
This also replaces old launchers that import `promptvault.search`.
Check `pv --version` and `promptvault --version`. If they differ, check which installer owns each command on `PATH`.

Install [fzf](https://github.com/junegunn/fzf) for interactive browsing and [bat](https://github.com/sharkdp/bat) for styled previews.
On macOS, run `brew install fzf bat`. On Debian or Ubuntu, run `apt install fzf`.
Use fzf 0.63 or newer for the full set of controls.

## Commands

```sh
pv-sync
pv
pv search "database migration" --no-fzf -n 10
pv recent 5
pv list --date 2026-03-25 --project myapp
pv list --source codex --date-range week --tag bookmarked -n 10 --no-fzf
pv --no-fzf stats
```

| Command | With fzf in a terminal | Plain output |
| --- | --- | --- |
| `pv` | Browse conversations, newest first | Last 15 prompts |
| `pv search [QUERY]` | Start a live search | Matching prompts ranked by relevance. Supply a query. |
| `pv recent [N]` | Latest N conversations | Latest N prompts. N defaults to 10. |
| `pv list` | Browse filtered conversations | Print titles, times, counts and project names |
| `pv stats` | Choose a project to browse its conversations | Counts, dates and top projects |

Use `--no-fzf` for plain output. Redirecting stdout or running without fzf also selects plain output.
`pv sync`, `pv-sync` and `promptvault-sync` perform the same rebuild.

### Search and filters

The SQLite full-text index searches prompt text. A final prefix such as `pytes` matches `pytest`.
A hyphen separates words. `/best-pr` and `best-pr` produce the same search.
PromptVault treats query punctuation as input text or separators and removes FTS operators.
It expands `test`, `fix`, `add`, `refactor` and `deploy` with synonyms.
For example, `fix` can also find `debug`.

Search first requires all term groups in one prompt. If no results survive the filters, it retries with any word as a prefix.
Both views rank results in this order for a query such as `ma quindi sia`.

1. Consecutive whole words in order, as in `Ma, quindi sia chiaro`.
2. The same sequence with a longer final word, as in `ma quindi siamo`.
3. Nearby terms in any order, with up to six words between the outer terms.
4. Other matches, including scattered terms and matches that need synonyms.

Within each group, newer results come first. Conversations use their start time and prompts use their own timestamp.
SQLite's BM25 score breaks ties when timestamps match.
Each conversation uses its best prompt for ranking, preview and opening in an editor.
Copy and export still include the whole conversation. Clear the query to return to chronological order.

Plain search returns 20 results by default. Change this with `-n` or `--limit`.
Interactive search limits matching conversations and individual prompt results to 500.

Use these options with `pv list`. You can combine them.

| Option | Selection |
| --- | --- |
| `--date YYYY-MM-DD` | Conversation start date in UTC. Takes precedence over `--date-range`. |
| `--date-range today` | Since midnight UTC |
| `--date-range week` or `month` | Since midnight UTC 7 or 30 days ago |
| `--project NAME` | Partial match on the project path |
| `--source SOURCE` | `claude-code`, `codex` or `antigravity` |
| `--tag bookmarked` | Conversations you marked with a star |
| `-n N` or `--limit N` | At most N conversations. The default has no limit. |

### Export

```sh
pv export --query docker
pv export --query migration --format json --output migrations.json
pv export --query pytest --format csv --output tests.csv
```

Export writes up to 1,000 prompts to stdout or replaces the file given by `--output`.
Markdown (`md`) is the default. JSON and CSV include `prompt`, `timestamp`, `project`, `conversation` and `md_path`.
If there are no matches, JSON returns `[]`. Markdown and CSV print a message.

## Interactive controls

Start with `pv` or `pv search "docker"`. Filters stay active as you type or switch views.
The recent and list browsers use fzf to narrow the rows already selected.

| Key | Action |
| --- | --- |
| `Up`, `Down` | Move between results |
| `Ctrl-T` | Toggle conversations and individual prompts in live search |
| `Ctrl-P` | Cycle through projects |
| `Ctrl-D` | Cycle through all dates, today, week and month |
| `Ctrl-S` | Cycle through all sources, Claude Code, Codex and Antigravity |
| `Ctrl-B`, `Ctrl-G` | Toggle the current bookmark or show only bookmarks |
| `Ctrl-/` | Show or hide the preview |
| `Shift-Up`, `Shift-Down` | Scroll the preview |
| `Enter` | Open the file in `EDITOR`, then return to fzf |
| `Ctrl-O` | Open the file and exit fzf on Unix |
| `Tab`, `Shift-Tab` | Toggle selection without moving the cursor |
| `Ctrl-Y`, `Ctrl-E` | Copy or export the selection |
| `Ctrl-X` | Exclude a row from the current results |
| `Esc` | Quit |

### Preview and editor

The preview hides YAML metadata and shows the title, project, duration and prompt count.
For example, `2 matches (#1, #3)` identifies two matching prompts.
The preview scrolls to the strongest match. In prompt mode it stays on the selected prompt.
You can select text with the mouse. Without bat, the preview still highlights matches.

| Editor | Open behavior |
| --- | --- |
| `less` (default), `vi`, `vim`, `nvim` | Jump to the matching line and highlight search terms |
| `nano`, `emacs`, `micro` | Jump to the line |
| `code`, `cursor`, `subl` | Open the file with a line number using `-g` |
| Other editors | Open the file |

### Copy and save

Conversation mode copies or saves complete Markdown files. Prompt mode uses full text, including line breaks.
`Ctrl-Y` requires `pbcopy` on macOS, `wl-copy` on Wayland, `xclip` or `xsel` on X11, or `clip` on Windows.
Without a supported tool, the copy shortcut is unavailable.

`Ctrl-E` opens a save dialog with `osascript` on macOS or `zenity` when available.
On macOS the saved file appears in Finder. Canceling the dialog leaves files unchanged.
Without a dialog, export writes `~/Desktop/promptvault-export.md` and can replace a previous export.

### fzf versions

| Minimum version | Feature |
| --- | --- |
| 0.33 | History scoring |
| 0.38 | `Ctrl-O` on Unix |
| 0.46 | View and filter controls, bookmarks and native preview scrolling on Unix |
| 0.53 | tmux popup and line highlight |
| 0.54 | Placeholder text |
| 0.58 | Separate input and preview borders |
| 0.60 | `Ctrl-X` |
| 0.62 | Catppuccin Mocha colors |
| 0.63 | Footer shortcuts |

Windows and older versions use inline scrolling. Run `fzf --version` to check your installation.

## Shell history widget

Add the line for your shell to its startup file.

```sh
eval "$(pv shell-init zsh)"   # ~/.zshrc
eval "$(pv shell-init bash)"  # ~/.bashrc
```

Press `Alt-P` to search up to 200 recent prompts and insert one into the command line.
Review it before pressing Enter. Set `PROMPTVAULT_WIDGET_KEY` before loading the widget to change the shortcut.

## Optional Claude Code capture

Merge this entry into `~/.claude/settings.json`. Keep your existing hooks.
Claude Code documents other scopes in its [hooks reference](https://code.claude.com/docs/en/hooks).

```json
{
  "hooks": {
    "UserPromptSubmit": [
      {
        "hooks": [
          { "type": "command", "command": "pv hook" }
        ]
      }
    ]
  }
}
```

The hook reads one JSON event from stdin. It appends the prompt, session ID, working directory and timestamp to `capture.jsonl`.
It exits silently even if the write fails. Check the file after submitting a prompt.
Existing configurations using `promptvault/hook.py` forward to the installed native command.
Capture is a separate log. Sync reads the agent histories and does not import this log.

## Storage and recovery

The output directory defaults to `~/.claude/prompt-library`. Open its `vault/` folder in Obsidian.
Start with `vault/_index.md`. Each `vault/YYYY/MM/` file contains YAML metadata and numbered prompt sections.
The metadata includes `session_id`, `project`, `started`, `ended`, `prompt_count`, `source` and `tags`.

| Source | What sync reads |
| --- | --- |
| Claude Code (`cc`) | `history.jsonl`, project session summaries, inline pastes and referenced paste files |
| Codex (`cx`) | Session rollouts, then SQLite threads, then history entries for sessions still missing |
| Antigravity (`ag`) | Desktop and CLI conversation databases, workspace paths and available titles |

Sync removes consecutive duplicate prompts after sorting by time.
It filters built-in commands and bare custom commands. It keeps `/skill explain this change`.
Sessions containing only commands stay in the vault but disappear from the normal conversation list.

Sync rebuilds `prompts.db` from available sources. Back up important exports, `tags.db` and `pastes/`.
A paste survives cache cleanup only if a previous sync archived it.
Edits inside generated files can disappear. Keep personal notes in separate files.
Unrelated notes and Obsidian settings stay in place.

If multiple sessions share an old filename, sync checks the session ID in the file header.
It keeps that file with its original session and gives the others unique paths.

One sync writes at a time. Existing SQLite readers can finish their queries.
Sync stages changed Markdown files and restores earlier versions if a rename or database commit fails.
After an abrupt shutdown, run `pv-sync` again to reconcile the files and index.

### Missing results

- Run `pv-sync` to see input errors and warnings. An unreadable Antigravity database can leave a conversation out.
- Check `pv list --source codex --no-fzf`. Codex skips subagent rollouts and uses surviving SQLite history for pruned sessions.
- Check `PROMPTVAULT_OUTPUT` and `PROMPTVAULT_DB`. Search refreshes the default index when source files change.
- Force a sync after changing a source path, restoring a paste or editing a Claude session title.
- If the command reports a conflicting file, preserve that file elsewhere before retrying.

## Configuration

Set these variables in the shell that runs PromptVault. The capture log has its own path.
`--db PATH` takes precedence over `PROMPTVAULT_DB`. An alternate index opens without an automatic rebuild.
When browsing a separate database, set `PROMPTVAULT_VAULT` to its matching Markdown folder.
Explicit sync always writes `prompts.db` and `vault/` under `PROMPTVAULT_OUTPUT`.

| Variable | Default | Purpose |
| --- | --- | --- |
| `PROMPTVAULT_HISTORY` | `~/.claude/history.jsonl` | Claude Code history |
| `PROMPTVAULT_PROJECTS` | `~/.claude/projects` | Claude session titles |
| `PROMPTVAULT_PASTE_CACHE` | `~/.claude/paste-cache` | Original Claude paste files |
| `PROMPTVAULT_OUTPUT` | `~/.claude/prompt-library` | Generated index, Markdown, retained pastes and search history |
| `PROMPTVAULT_DB` | `prompts.db` under the output directory | Search index |
| `PROMPTVAULT_VAULT` | `vault/` under the output directory | Preview and editor files |
| `PROMPTVAULT_CAPTURE_LOG` | `~/.claude/prompt-library/capture.jsonl` | Independent capture log |
| `PROMPTVAULT_CODEX_SESSIONS` | `~/.codex/sessions` | Codex rollout directory |
| `PROMPTVAULT_CODEX_HOME` | `~/.codex` by default | Codex SQLite, titles and fallback history |
| `PROMPTVAULT_ANTIGRAVITY` | `~/.gemini/antigravity` and `~/.gemini/antigravity-cli` | Roots separated by `:` on Unix or `;` on Windows |
| `PROMPTVAULT_WIDGET_KEY` | `\ep` | Shell shortcut for Alt-P |
| `EDITOR` | `less` | Editor or pager |

If the rollout directory ends in `sessions`, its parent supplies the default Codex home.
For other directory names, set `PROMPTVAULT_CODEX_HOME` explicitly to enable the additional sources.
See the [local index reference](data-model.md) for table relationships and time units.
