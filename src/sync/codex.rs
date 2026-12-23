use super::{Log, Prompt, Session, Sessions, json_lines};
use crate::{home, reader, setting};
use anyhow::Result;
use jiff::Timestamp;
use serde_json::Value;
use std::{
    collections::HashMap,
    env, fs,
    path::{Path, PathBuf},
};

pub(super) struct Codex {
    pub dir: PathBuf,
    pub root: Option<PathBuf>,
    files: Vec<PathBuf>,
}
impl Codex {
    pub fn new() -> Result<Self> {
        let dir = setting("CODEX_SESSIONS", home()?.join(".codex/sessions"));
        let root = env::var_os("PROMPTVAULT_CODEX_HOME").map(PathBuf::from).or_else(|| {
            if dir.ends_with("sessions") { dir.parent().map(Path::to_owned) } else { None }
        });
        let mut files = Vec::new();
        if let Some(p) = &root
            && p.is_dir()
        {
            for f in fs::read_dir(p)? {
                files.push(f?.path());
            }
        }
        Ok(Self { dir, root, files })
    }
    fn latest(&self, prefix: &str) -> Option<&Path> {
        self.files
            .iter()
            .filter_map(|path| {
                let version = path
                    .file_name()?
                    .to_str()?
                    .strip_prefix(prefix)?
                    .strip_suffix(".sqlite")?
                    .parse::<u64>()
                    .ok()?;
                path.is_file().then_some((version, path.as_path()))
            })
            .max()
            .map(|(_, p)| p)
    }
    pub fn load(&self, all: &mut Sessions) -> Result<bool> {
        let mut sessions = Sessions::new();
        if self.dir.is_dir() {
            for file in rollouts(&self.dir) {
                let file = file?;
                rollout(file.path(), &mut sessions)?;
            }
        }
        let history = self.latest("thread_history_");
        let mut found = self.dir.is_dir();
        if let Some(root) = &self.root {
            let fallback = root.join("history.jsonl");
            found |= history.is_some() || fallback.is_file();
            let mut meta = HashMap::new();
            if let Some(state) = self.latest("state_")
                && let Err(e) = metadata(state, &mut meta)
            {
                eprintln!("Warning: Codex state unavailable ({}): {e}", state.display());
            }
            let index = root.join("session_index.jsonl");
            if index.is_file() {
                json_lines(&index, Log::Codex, |r| {
                    if let (Some(id), Some(name)) = (r["id"].as_str(), r["thread_name"].as_str()) {
                        let m = meta.entry(id.into()).or_default();
                        if m.name.is_empty() {
                            m.name = name.into();
                        }
                    }
                    Ok(())
                })?;
            }
            if let Some(db) = history {
                match threads(db, &sessions, &meta) {
                    Ok(items) => sessions.extend(items),
                    Err(e) => eprintln!(
                        "Warning: Codex thread history unavailable ({}): {e}",
                        db.display()
                    ),
                }
            }
            if fallback.is_file() {
                let mut older = Sessions::new();
                json_lines(&fallback, Log::Codex, |r| {
                    if let (Some(id), Some(text)) = (r["session_id"].as_str(), r["text"].as_str())
                        && !sessions.contains_key(id)
                    {
                        let ts = (r["ts"].as_f64().unwrap_or_default() * 1000.) as i64;
                        add(&mut older, &meta, id, text, ts);
                    }
                    Ok(())
                })?;
                sessions.extend(older);
            }
            for (id, m) in meta {
                if let Some(s) = sessions.get_mut(&id) {
                    s.title = m.name;
                }
            }
        }
        all.extend(sessions);
        Ok(found)
    }
}

pub(super) fn rollouts(dir: &Path) -> impl Iterator<Item = walkdir::Result<walkdir::DirEntry>> {
    walkdir::WalkDir::new(dir).sort_by_file_name().into_iter().filter(|r| match r {
        Err(_) => true,
        Ok(e) => {
            e.file_type().is_file()
                && e.file_name()
                    .to_str()
                    .is_some_and(|s| s.starts_with("rollout-") && s.ends_with(".jsonl"))
        }
    })
}

fn content(item: &Value) -> String {
    item["content"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|p| p["type"] == "text")
        .filter_map(|p| p["text"].as_str())
        .collect::<String>()
}
fn iso(record: &Value) -> Option<i64> {
    Some(record["timestamp"].as_str()?.trim().parse::<Timestamp>().ok()?.as_millisecond())
}

fn rollout(path: &Path, sessions: &mut Sessions) -> Result<()> {
    let mut id = String::new();
    let mut cwd = String::new();
    let mut start = 0;
    let mut prompts = Vec::new();
    let mut sub = false;
    json_lines(path, Log::Rollout, |r| {
        let p = &r["payload"];
        match r["type"].as_str() {
            Some("session_meta") => {
                sub |= p["source"].is_object()
                    || p["parent_thread_id"].as_str().is_some_and(|s| !s.is_empty());
                id = p["id"]
                    .as_str()
                    .filter(|s| !s.is_empty())
                    .or(p["session_id"].as_str())
                    .unwrap_or_default()
                    .into();
                cwd = p["cwd"].as_str().unwrap_or_default().into();
                start = iso(&r).unwrap_or_default();
            }
            Some("event_msg") if !sub => {
                let text = match p["type"].as_str() {
                    Some("user_message") => p["message"].as_str().unwrap_or_default().to_owned(),
                    Some("item_completed") if p["item"]["type"] == "UserMessage" => {
                        content(&p["item"])
                    }
                    _ => return Ok(()),
                };
                if !text.trim().is_empty() {
                    let ts = iso(&r)
                        .or_else(|| p["completed_at_ms"].as_i64())
                        .or_else(|| p["started_at_ms"].as_i64())
                        .unwrap_or(start);
                    prompts.push(Prompt { text, ts, project: String::new() });
                }
            }
            _ => {}
        }
        Ok(())
    })?;
    if !id.is_empty() && !prompts.is_empty() && !sub {
        for p in &mut prompts {
            p.project.clone_from(&cwd);
            if p.ts == 0 {
                p.ts = start;
            }
        }
        sessions.entry(id).or_insert_with(|| Session::new("codex")).prompts.extend(prompts);
    }
    Ok(())
}

#[derive(Default)]
struct Meta {
    cwd: String,
    name: String,
    sub: bool,
}
fn metadata(path: &Path, meta: &mut HashMap<String, Meta>) -> Result<()> {
    let db = reader(path)?;
    let named = db.prepare("SELECT * FROM threads")?.column_index("name").is_ok();
    let name = if named { "name" } else { "''" };
    let mut stmt = db.prepare(&format!(
        "SELECT id,coalesce(cwd,''),coalesce({name},''),coalesce(source,'') FROM threads"
    ))?;
    let mut rows = stmt.query([])?;
    while let Some(row) = rows.next()? {
        meta.insert(
            row.get(0)?,
            Meta {
                cwd: row.get(1)?,
                name: row.get(2)?,
                sub: row.get::<_, String>(3)?.starts_with('{'),
            },
        );
    }
    Ok(())
}
fn threads(path: &Path, existing: &Sessions, meta: &HashMap<String, Meta>) -> Result<Sessions> {
    let db = reader(path)?;
    let mut stmt=db.prepare("SELECT thread_id,coalesce(created_at_ms,0),item_json FROM thread_items WHERE item_type='userMessage' ORDER BY thread_id,rollout_ordinal")?;
    let mut rows = stmt.query([])?;
    let mut items = Sessions::new();
    while let Some(row) = rows.next()? {
        let id: String = row.get(0)?;
        if existing.contains_key(&id) {
            continue;
        }
        if let Ok(data) = row.get_ref(2)?.as_bytes()
            && let Ok(obj) = serde_json::from_slice(data)
        {
            add(&mut items, meta, &id, &content(&obj), row.get(1)?);
        }
    }
    Ok(items)
}
fn add(items: &mut Sessions, meta: &HashMap<String, Meta>, id: &str, text: &str, ts: i64) {
    if id.is_empty() || text.trim().is_empty() || meta.get(id).is_some_and(|m| m.sub) {
        return;
    }
    let project = meta.get(id).map(|m| m.cwd.clone()).unwrap_or_default();
    items.entry(id.into()).or_insert_with(|| Session::new("codex")).prompts.push(Prompt {
        text: text.trim().into(),
        ts,
        project,
    });
}
