---
type: reference
description: Interpret the two SQLite databases and map search results to Markdown prompts.
---

# Local index

```mermaid
erDiagram
    conversations ||--|{ prompts : contains
    prompts ||--|| prompts_fts : indexes
    conversations ||..o{ tags : identifies
```

## Search database

`pv-sync` rebuilds `prompts.db` in a transaction. The CLI opens this database for reading.

| Table | What a row represents | How to use it |
| --- | --- | --- |
| `conversations` | One session identified by `session_id` | Read `display_name` for the title and `md_path` for the file relative to the vault. |
| `prompts` | One stored prompt in that session | Use `seq` to find the corresponding numbered Markdown heading. |
| `prompts_fts` | A full-text index entry for a prompt | Join `rowid` to `prompts.id`. The original text stays in `prompts.prompt_text`. |

The `source` values are `claude-code`, `codex` and `antigravity`.
`start_ts`, `end_ts` and `timestamp` use milliseconds since the Unix epoch. The CLI displays UTC.
Markdown filenames normally use the first eight characters of the session ID.
Older indexes can assign one filename to several sessions with the same date and title.
Sync keeps the short filename for the session identified in its Markdown header.
Other sessions receive filenames with their full IDs. Use `md_path` to find the correct file.

The first and last inputs define the session dates, even if a command gets filtered out.

For a session containing only commands, `conversations.prompt_count` is zero.
The stored rows and Markdown still contain the commands. The normal conversation list hides these sessions.
For example, the first indexed prompt has `seq = 1` and the heading `## Prompt 1`.

## Bookmarks

`tags.db` lives beside the selected search database. Each row in `tags` holds a unique `(session_id, tag)` pair.
`Ctrl-B` toggles the `bookmarked` tag. `created_ts` uses Unix seconds.
The link to a conversation is logical because the tables live in separate databases.
A bookmark can survive a rebuild even if its conversation disappears.

See the [usage guide](usage.md) for backup considerations and [storage rules](../.agents/rules/database.md) for importer details.
