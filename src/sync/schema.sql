CREATE TABLE conversations (
    session_id TEXT PRIMARY KEY,
    name TEXT NOT NULL,
    display_name TEXT NOT NULL,
    project TEXT,
    start_ts INTEGER NOT NULL,
    end_ts INTEGER NOT NULL,
    prompt_count INTEGER NOT NULL,
    md_path TEXT,
    source TEXT NOT NULL DEFAULT 'claude-code'
);
CREATE TABLE prompts (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    session_id TEXT NOT NULL REFERENCES conversations(session_id),
    prompt_text TEXT NOT NULL,
    timestamp INTEGER NOT NULL,
    project TEXT,
    seq INTEGER NOT NULL
);
CREATE VIRTUAL TABLE prompts_fts USING fts5(
    prompt_text,
    content=prompts,
    content_rowid=id
);
