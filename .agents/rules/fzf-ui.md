---
paths:
  - "promptvault/search.py"
---

# fzf TUI (search.py)

After ANY change to keybindings, footer, FTS queries, palette, or display format → run the visual E2E assertions in `.agents/rules/testing.md`. All must exit 0.

## Keybindings

| Key | Action | fzf min |
|-----|--------|---------|
| enter | Open in editor at matched line (returns to fzf) | any |
| ctrl-o | Open in editor at matched line (exits fzf) | 0.38 |
| ctrl-y | Copy to clipboard | any |
| ctrl-e | Export to file | any |
| ctrl-x | Exclude from results | 0.60 |
| ctrl-/ | Toggle preview | any |
| ctrl-t | Toggle conv/prompt mode | 0.45 |
| ctrl-p | Cycle project filter | 0.45 |
| ctrl-d | Cycle date filter | 0.45 |
| ctrl-b | Toggle bookmark | 0.45 |
| ctrl-g | Toggle bookmark filter | 0.45 |
| ctrl-s | Cycle source filter (all → Claude Code → Codex → Antigravity) | 0.45 |
| alt-r | Toggle raw mode | 0.66 |
| tab | Multi-select | any |

ctrl-s state lives in the prompt marker (`[cc]`/`[cx]`/`[ag]`), detected via `grep -q "cc]"`/`"cx]"`/`"ag]"` — same prompt-state pattern as ctrl-d/ctrl-g. fzf's raw mode disables XOFF flow control, so ctrl-s reaches fzf (add `"ctrl-s": "\x13"` to visual_test.py KEY_MAP to drive it).

## UI design (Catppuccin Mocha)

| Layer | fzf min | What |
|-------|---------|------|
| 24-bit color palette | 0.62 | `bg:-1`, `hl:#cba6f7`, `hl+:#fab387:bold`, `prompt:#b4befe`, `marker:#a6e3a1`, `alt-bg:#313244` |
| Section borders | 0.58 | `--input-border=rounded` + `--input-label= N conversations ` + `--preview-border=line` + `--preview-label= Preview ` |
| ANSI result lines | any | Star=green(`GREEN_24`), date+count=`DIM`, source badge=`cc`/`cx`/`ag`, project=`LAVENDER`(24-bit), title=unstyled |
| Source badge | any | `_source_badge()`: `cc`=Claude Code (`MAUVE`), `cx`=Codex (`PEACH`), `ag`=Antigravity (`BLUE`). 2 chars to stay within 80-col |
| Footer `·` groups | 0.53 | `^t mode · ^p proj · ^d date · ^s src · ^b ★fav · ^g show★` (57 chars; max 66 for 80-col) |
| Fallback (<0.58) | — | Single `--border=rounded`, 256-color, plain footer |

**ANSI constants** (search.py): `BOLD`, `DIM`, `CYAN`, `GREEN`, `YELLOW`, `RESET`, `LAVENDER`(24-bit), `GREEN_24`(24-bit), `MAUVE`(24-bit), `PEACH`(24-bit), `BLUE`(24-bit), `HIGHLIGHT_START`(bold dark on Peach `#fab387`), `HIGHLIGHT_END`

## Preview match jump & open-at-match

- Preview runs `_fzf-preview` (strips YAML frontmatter, pipes body through `bat --paging=never --wrap=never` when installed, applies ANSI-aware keyword highlighting, prepends match summary `N matches (#...)` to header line 2).
- On fzf >= 0.45, `focus,result:transform` calls `_fzf-preview-offset` (only when `FZF_PREVIEW_LINES > 0` and `{q}` or `{4}` is non-empty) to emit `change-preview-window(down:40%:wrap:~3:+<line>)`; older fzf falls back to `--inline-scroll`.
- Prompt mode (`ctrl-t`) emits 4 tab fields (`md_path\tvisible\tsession_id\tseq`) so `{4}` locks preview and open to that exact prompt.
- `enter` / `ctrl-o` invoke `_fzf-open` (`os.execvp`) to jump and highlight in `less` (`-I -j 4 +/(pat)\n<line>g`), `vim`/`nvim` (`+<line>` + `hlsearch`), `nano`/`emacs`/`micro` (`+<line>`), and `code`/`cursor`/`subl` (`-g file:line`).

## Shell widget

`eval "$(pv shell-init zsh)"` (bash: `bash`). Keybinding Alt-P, configurable via `PROMPTVAULT_WIDGET_KEY`.
