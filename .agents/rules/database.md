---
paths:
  - "promptvault/**"
---

# Data model & storage

## Sources (all merged into one vault + DB)

- **Claude Code** — `~/.claude/history.jsonl` (flat prompt log, ms timestamps). `source='claude-code'`. Sync retains referenced paste-cache text under `PROMPTVAULT_OUTPUT/pastes/` for future rebuilds.
- **Codex** — `~/.codex` (auto-detected if present). Rollouts (`sessions/**/rollout-*.jsonl`) accept both legacy `event_msg`/`user_message` and current `event_msg`/`item_completed` (`item.type == 'UserMessage'`); subagent rollouts (`parent_thread_id` or dict `source`) are skipped. Because Codex prunes old rollouts, sync merges `thread_history_*.sqlite` (`thread_items WHERE item_type = 'userMessage'`, opened `mode=ro`) joined with `state_*.sqlite` (`threads` for `cwd`, `name` title, and subagent filter `source LIKE '{%'`), plus `session_index.jsonl` titles and `history.jsonl` fallback for older sessions absent from SQLite. `source='codex'`.
- **Antigravity** — roots `~/.gemini/antigravity` (desktop app) and `~/.gemini/antigravity-cli` (`agy`), same layout. One SQLite per conversation, `conversations/<uuid>.db`; table `steps`, user prompt = `step_type=14`, `step_payload` = undocumented protobuf (decoded by a stdlib walker). Text = field 19.2; older steps lack it, so join the 19.3 parts (1 = text, 2.27.1.1 = skill name → `/name`). Timestamp = 5.1 (seconds + nanos). Project = first `workspace_uris` entry and display name = `title` (desktop only; CLI leaves it empty) in `conversation_summaries.db`. Opened `mode=ro` (not `immutable`): recent steps live in the WAL. Fallback source if the protobuf breaks: `brain/<id>/.system_generated/logs/transcript_full.jsonl` `USER_INPUT` records. Subagent conversations have no type-14 steps, so they drop out. An unreadable DB is skipped with a stderr warning. `source='antigravity'`.

Session IDs are disjoint UUIDs across tools → `main()` merges the session maps by `session_id`; `source` is the discriminator (a column + a markdown tag + an fzf badge/filter), never a namespace prefix.

## prompts.db (rebuilt on every sync)

```
conversations(session_id PK, name, display_name, project, start_ts, end_ts, prompt_count, md_path, source)
prompts(id PK, session_id FK, prompt_text, timestamp, project, seq)
prompts_fts USING fts5(prompt_text, content=prompts)  -- BM25 ranking
```

`source` defaults to `'claude-code'`; `_fts_search` and `_build_prompt_lines` SELECT `c.source` (7-tuple: prompt_text, ts, project, conv_name, md_path, source, rank) — keep all unpackers in lockstep.

## tags.db (separate DB — survives sync rebuilds)

```
tags(session_id TEXT, tag TEXT, created_ts INTEGER, PRIMARY KEY(session_id, tag))
```

## FTS5 gotcha

Queries are sanitized via `_fts_tokenize()` before MATCH: hyphens → spaces (`best-pr` → `best pr*`); FTS5 operators `/ " + * ( ) ^ ~ :` stripped. Without this, FTS5 throws syntax errors or silently returns wrong results.

## Env vars

| Variable | Default |
|----------|---------|
| `PROMPTVAULT_HISTORY` | `~/.claude/history.jsonl` |
| `PROMPTVAULT_OUTPUT` | `~/.claude/prompt-library` |
| `PROMPTVAULT_DB` | `~/.claude/prompt-library/prompts.db` |
| `PROMPTVAULT_VAULT` | `~/.claude/prompt-library/vault` |
| `PROMPTVAULT_PROJECTS` | `~/.claude/projects` |
| `PROMPTVAULT_PASTE_CACHE` | `~/.claude/paste-cache` |
| `PROMPTVAULT_CODEX_HOME` | `~/.codex` (defaults to `PROMPTVAULT_CODEX_SESSIONS`'s parent only when named `sessions`) |
| `PROMPTVAULT_CODEX_SESSIONS` | `~/.codex/sessions` |
| `PROMPTVAULT_ANTIGRAVITY` | `~/.gemini/antigravity` + `~/.gemini/antigravity-cli` (`os.pathsep`-separated) |

Tests: an autouse `_isolate_agent_sources` fixture pins `PROMPTVAULT_CODEX_SESSIONS`, `PROMPTVAULT_CODEX_HOME`, and `PROMPTVAULT_ANTIGRAVITY` to nonexistent paths so no test reads the real `~/.codex` or `~/.gemini`.
