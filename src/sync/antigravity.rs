use super::{Prompt, Session, Sessions};
use crate::{home, reader};
use anyhow::{Context, Result};
use prost::Message;
use std::{
    collections::HashMap,
    env, fs,
    path::{Path, PathBuf},
};

// Only these fields carry user input. Prost skips unknown fields in newer clients.
#[derive(Message)]
struct Step {
    #[prost(message, optional, tag = "5")]
    meta: Option<Meta>,
    #[prost(message, optional, tag = "19")]
    user: Option<User>,
}
#[derive(Message)]
struct Meta {
    #[prost(message, optional, tag = "1")]
    time: Option<Time>,
}
#[derive(Message)]
struct Time {
    #[prost(int64, tag = "1")]
    seconds: i64,
    #[prost(int32, tag = "2")]
    nanos: i32,
}
#[derive(Message)]
struct User {
    #[prost(string, optional, tag = "2")]
    text: Option<String>,
    #[prost(message, repeated, tag = "3")]
    parts: Vec<Part>,
}
#[derive(Message)]
struct Part {
    #[prost(string, optional, tag = "1")]
    text: Option<String>,
    #[prost(message, optional, tag = "2")]
    mention: Option<Mention>,
}
#[derive(Message)]
struct Mention {
    #[prost(message, optional, tag = "27")]
    skill: Option<Skill>,
}
#[derive(Message)]
struct Skill {
    #[prost(message, optional, tag = "1")]
    info: Option<Info>,
}
#[derive(Message)]
struct Info {
    #[prost(string, tag = "1")]
    name: String,
}

pub fn roots() -> Result<Vec<PathBuf>> {
    if let Some(paths) = env::var_os("PROMPTVAULT_ANTIGRAVITY") {
        return Ok(env::split_paths(&paths).filter(|p| !p.as_os_str().is_empty()).collect());
    }
    let base = home()?.join(".gemini");
    Ok(vec![base.join("antigravity"), base.join("antigravity-cli")])
}
fn summaries(path: &Path) -> Result<HashMap<String, (String, String)>> {
    let mut result = HashMap::new();
    if path.is_file() {
        let db = reader(path)?;
        let mut stmt=db.prepare("SELECT conversation_id,coalesce(workspace_uris,'[]'),coalesce(title,'') FROM conversation_summaries")?;
        let mut rows = stmt.query([])?;
        while let Some(row) = rows.next()? {
            let uris: String = row.get(1)?;
            let list: Vec<String> =
                serde_json::from_str(if uris.is_empty() { "[]" } else { &uris })?;
            let uri = list.first().map(String::as_str).unwrap_or_default();
            let raw = uri
                .split_once("://")
                .map_or(uri, |(_, rest)| rest.find('/').map_or("", |i| &rest[i..]));
            let project =
                percent_encoding::percent_decode_str(raw).decode_utf8_lossy().into_owned();
            result.insert(row.get(0)?, (project, row.get(2)?));
        }
    }
    Ok(result)
}
fn conversation(path: &Path, project: String, title: String) -> Result<Session> {
    let db = reader(path)?;
    let mut stmt = db.prepare("SELECT step_payload FROM steps WHERE step_type=14 ORDER BY idx")?;
    let mut rows = stmt.query([])?;
    let mut session = Session::new("antigravity");
    session.title = title;
    while let Some(row) = rows.next()? {
        let step = Step::decode(row.get_ref(0)?.as_blob()?)?;
        let time = step.meta.and_then(|m| m.time).unwrap_or_default();
        let ts = time
            .seconds
            .checked_mul(1000)
            .and_then(|s| s.checked_add(i64::from(time.nanos / 1_000_000)))
            .context("Invalid timestamp")?;
        let Some(user) = step.user else { continue };
        let text = user.text.unwrap_or_else(|| {
            user.parts
                .into_iter()
                .filter_map(|p| {
                    p.text.or_else(|| {
                        let name = p.mention?.skill?.info?.name;
                        (!name.is_empty()).then(|| format!("/{name}"))
                    })
                })
                .collect()
        });
        if !text.trim().is_empty() {
            session.prompts.push(Prompt { text, ts, project: project.clone() });
        }
    }
    Ok(session)
}
pub(super) fn load(sessions: &mut Sessions) -> Result<bool> {
    let mut found = false;
    for root in roots()? {
        let dir = root.join("conversations");
        if !dir.is_dir() {
            continue;
        }
        found = true;
        let info = root.join("conversation_summaries.db");
        let mut meta = summaries(&info).unwrap_or_else(|e| {
            eprintln!("Warning: Antigravity summaries unavailable ({}): {e}", info.display());
            HashMap::new()
        });
        for f in fs::read_dir(dir)? {
            let path = f?.path();
            if !path.extension().is_some_and(|s| s == "db") {
                continue;
            }
            let id = path
                .file_stem()
                .and_then(|s| s.to_str())
                .context("Invalid conversation filename")?;
            let (project, title) = meta.remove(id).unwrap_or_default();
            match conversation(&path, project, title) {
                Ok(s) if !s.prompts.is_empty() => {
                    sessions.insert(id.into(), s);
                }
                Ok(_) => {}
                Err(e) => {
                    eprintln!("Warning: skipped Antigravity conversation {}: {e}", path.display())
                }
            }
        }
    }
    Ok(found)
}
