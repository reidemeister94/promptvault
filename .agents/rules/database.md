---
paths:
  - "src/**"
---

# Storage and search

Keep the schema compatible with the [local index](../../docs/data-model.md).
The [usage guide](../../docs/usage.md#configuration) owns path defaults.
Use the session ID as the key across tools. Keep the source in SQLite, Markdown and the fzf badge.
The default source is `claude-code`.

## Import precedence

- Claude Code stores millisecond timestamps in `history.jsonl`. Read summaries from `projects/*/sessions-index.json`.
  Prefer inline paste text, then the retained copy, then the cache. Archive cache hits under `pastes/`.
  Preserve unresolved markers. An archive write failure must stop publication.
- Codex stores rollouts under `sessions/**/rollout-*.jsonl`. Read `event_msg` records with `user_message` or completed `UserMessage` items.
  Skip subagent rollouts identified by `parent_thread_id` or an object in `source`.
  Use the highest numeric `thread_history_*.sqlite` for missing sessions. Select `userMessage` rows from `thread_items`.
  Use `threads` in the newest `state_*.sqlite` for the working directory, title and subagent filter.
  A source starting with `{` identifies a subagent there. Use `session_index.jsonl` for missing titles and `history.jsonl` for remaining sessions.
- Antigravity desktop and CLI store one `conversations/<id>.db` per conversation.
  Read `steps` with `step_type = 14` in index order. Skip unreadable databases with a warning.
  Decode protobuf field `19.2` as full text. Otherwise concatenate parts in `19.3`.
  Part field `1` holds text and `2.27.1.1` holds the skill name. Field `5.1` holds seconds and nanoseconds.
  Use the first workspace URI and available title from `conversation_summaries.db`.
  For format diagnosis, compare `USER_INPUT` in `brain/<id>/.system_generated/logs/transcript_full.jsonl`.

## Rebuild and search

Open agent databases read-only with write-ahead log visibility. Recent committed prompts can still be in the WAL.
Keep the output database in place during the transaction because another process can hold it open.
The sync lock records the scan start after success. A later source write must trigger a new sync.

Reserve a short filename for the session in its Markdown header, regardless of iteration order.
Use the full ID for collisions. Keep SQLite, index links and files on the same path.
Stage Markdown before publication. Preserve unrelated notes and only prune previously indexed files with matching session metadata.
Keep `tags.db` and `pastes/` independent of rebuilds.

Separate hyphenated words, remove operator characters and quote literal tokens.
Use explicit AND between synonym groups. Apply the prefix wildcard to the last group.
Retry multiword searches with OR and prefixes only when the first query returns no rows.
