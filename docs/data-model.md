# Local index

```mermaid
erDiagram
    conversations ||--|{ prompts : contains
    prompts ||--|| prompts_fts : indexes
    conversations ||..o{ tags : identifies
```

Sync writes the first three tables in `prompts.db`. Search reads them. Each conversation stores one agent session.
Session IDs identify conversations across tools. Each row has a relative Markdown path and a source.
Each prompt belongs to one session. Its sequence starts at one and matches the Markdown heading.
Timestamps are UTC milliseconds since the Unix epoch.

A conversation containing only commands has a display count of zero. It still keeps the original commands.
The external-content FTS5 index maps each prompt ID to searchable text. Sync rebuilds it after inserting prompts.

Bookmarks live in `tags.db` beside the search database. Each row records a unique session and tag pair.
The creation time uses Unix seconds. Tag operations write this database independently of sync.
A bookmark can outlive an indexed conversation, so the session link crosses databases without a foreign key.
