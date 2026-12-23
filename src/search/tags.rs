use anyhow::Result;
use rusqlite::{Connection, TransactionBehavior, params};
use std::path::Path;

#[derive(clap::Args)]
pub struct Tag {
    #[arg(long)]
    session_id: String,
    #[arg(long)]
    tag: String,
    #[arg(long)]
    remove: bool,
    #[arg(long)]
    toggle: bool,
}
pub fn run(path: &Path, change: Option<Tag>) -> Result<()> {
    let mut db = Connection::open(path.with_file_name("tags.db"))?;
    db.execute_batch(
        "CREATE TABLE IF NOT EXISTS tags (
        session_id TEXT NOT NULL,tag TEXT NOT NULL,created_ts INTEGER NOT NULL,
        PRIMARY KEY(session_id,tag));
        CREATE INDEX IF NOT EXISTS idx_tags_tag ON tags(tag);",
    )?;
    if let Some(t) = change {
        let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let deleted = if t.toggle || t.remove {
            tx.execute(
                "DELETE FROM tags WHERE session_id=? AND tag=?",
                params![t.session_id, t.tag],
            )?
        } else {
            0
        };
        if !t.remove && deleted == 0 {
            tx.execute(
                "INSERT OR IGNORE INTO tags VALUES(?,?,unixepoch())",
                params![t.session_id, t.tag],
            )?;
        }
        tx.commit()?;
    } else {
        let mut stmt = db.prepare("SELECT DISTINCT tag FROM tags ORDER BY tag")?;
        for tag in stmt.query_map([], |r| r.get::<_, String>(0))? {
            println!("{}", tag?);
        }
    }
    Ok(())
}
