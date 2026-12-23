mod antigravity;
mod codex;
mod vault;
use crate::{home, setting};
use anyhow::{Context, Result, ensure};
use serde_json::Value;
use std::{
    collections::BTreeMap,
    fs::{self, File},
    io::{BufRead, BufReader, Write},
    path::Path,
    time::SystemTime,
};

struct Prompt {
    text: String,
    ts: i64,
    project: String,
}
struct Session {
    source: &'static str,
    prompts: Vec<Prompt>,
    title: String,
}
type Sessions = BTreeMap<String, Session>;
impl Session {
    fn new(source: &'static str) -> Self {
        Self { source, prompts: Vec::new(), title: String::new() }
    }
}

#[derive(PartialEq)]
enum Log {
    Claude,
    Codex,
    Rollout,
}

fn json_lines(path: &Path, kind: Log, mut visit: impl FnMut(Value) -> Result<()>) -> Result<()> {
    let mut input = BufReader::new(File::open(path)?);
    let mut buf = Vec::new();
    let mut line = 0;
    loop {
        buf.clear();
        if input.read_until(b'\n', &mut buf)? == 0 {
            break;
        }
        line += 1;
        // Skip tool output before allocating a JSON tree. Escaped keys still need decoding.
        if kind == Log::Rollout
            && let Ok(s) = std::str::from_utf8(&buf)
            && !pattern!(r"session_meta|user_message|UserMessage|\\u").is_match(s)
        {
            continue;
        }
        if buf.iter().all(u8::is_ascii_whitespace) {
            continue;
        }
        match serde_json::from_slice(&buf) {
            Ok(value) => visit(value).with_context(|| format!("{}:{line}", path.display()))?,
            Err(err) if kind == Log::Claude => {
                return Err(err).with_context(|| format!("{}:{line}", path.display()));
            }
            Err(_) => continue,
        }
    }
    Ok(())
}

pub fn paste_marker() -> &'static regex::Regex {
    pattern!(r"\[Pasted text #(\d+)[^\]]*\]")
}
pub fn image_marker() -> &'static regex::Regex {
    pattern!(r"\[Image #\d+[^\]]*\]")
}

fn claude(history: &Path, out: &Path, sessions: &mut Sessions) -> Result<()> {
    let root = home()?.join(".claude");
    let cache = setting("PASTE_CACHE", root.join("paste-cache"));
    let archive = out.join("pastes");
    json_lines(history, Log::Claude, |entry| {
        let id = entry["sessionId"].as_str().context("Missing sessionId")?;
        let display = entry["display"].as_str().context("Missing display")?;
        let mut text = String::new();
        let mut last = 0;
        for m in paste_marker().captures_iter(display) {
            let marker = m.get(0).context("Missing marker")?;
            text.push_str(&display[last..marker.start()]);
            let resolved = paste(&entry["pastedContents"][&m[1]], &cache, &archive)?;
            text.push_str(if resolved.trim().is_empty() {
                marker.as_str()
            } else {
                resolved.trim()
            });
            last = marker.end();
        }
        text.push_str(&display[last..]);
        let ts = entry["timestamp"].as_i64().context("Missing timestamp")?;
        let project = entry["project"].as_str().unwrap_or_default().into();
        sessions
            .entry(id.into())
            .or_insert_with(|| Session::new("claude-code"))
            .prompts
            .push(Prompt { text, ts, project });
        Ok(())
    })?;
    let projects = setting("PROJECTS", root.join("projects"));
    if projects.is_dir() {
        for dir in fs::read_dir(projects)? {
            let path = dir?.path().join("sessions-index.json");
            if !path.is_file() {
                continue;
            }
            let result = fs::read(&path)
                .map_err(anyhow::Error::from)
                .and_then(|r| Ok(serde_json::from_slice::<Value>(&r)?));
            match result {
                Ok(data) => {
                    for row in data["entries"].as_array().into_iter().flatten() {
                        if let (Some(id), Some(title)) =
                            (row["sessionId"].as_str(), row["summary"].as_str())
                            && !title.is_empty()
                            && let Some(s) = sessions.get_mut(id)
                        {
                            s.title = title.into();
                        }
                    }
                }
                Err(e) => eprintln!("Warning: {}: {e}", path.display()),
            }
        }
    }
    Ok(())
}

fn paste(info: &Value, cache: &Path, archive: &Path) -> Result<String> {
    if let Some(s) = info["content"].as_str().filter(|s| !s.is_empty()) {
        return Ok(s.into());
    }
    let Some(hash) = info["contentHash"]
        .as_str()
        .filter(|h| !h.is_empty() && h.bytes().all(|b| b.is_ascii_hexdigit()))
    else {
        return Ok(String::new());
    };
    let name = format!("{hash}.txt");
    let saved = archive.join(&name);
    let archived = || match fs::read_to_string(&saved) {
        Ok(text) => Ok(text),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(String::new()),
        Err(e) => Err(anyhow::Error::from(e)),
    };
    let previous = archived()?;
    if !previous.trim().is_empty() {
        return Ok(previous);
    }
    let raw = match fs::read_to_string(cache.join(name)) {
        Ok(s) => s,
        Err(e) => {
            if e.kind() != std::io::ErrorKind::NotFound {
                eprintln!("Warning: paste {hash} unavailable: {e}");
            }
            return archived();
        }
    };
    if !raw.trim().is_empty() {
        private_dir(archive)?;
        let mut file = tempfile::NamedTempFile::new_in(archive)?;
        file.write_all(raw.as_bytes())?;
        file.persist(saved)?;
    }
    Ok(raw)
}

pub fn private_dir(path: &Path) -> Result<()> {
    let mut builder = fs::DirBuilder::new();
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        builder.mode(0o700);
    }
    builder.recursive(true).create(path)?;
    Ok(())
}

pub fn run(out: &Path, quiet: bool) -> Result<()> {
    private_dir(out)?;
    let guard =
        File::options().create(true).truncate(false).write(true).open(out.join(".sync.lock"))?;
    guard.lock()?;
    if quiet {
        if !stale(out)? {
            return Ok(());
        }
        eprint!("\x1b[2mSyncing...\x1b[0m ");
    }
    let started = SystemTime::now();
    let history = setting("HISTORY", home()?.join(".claude/history.jsonl"));
    let mut sessions = Sessions::new();
    let found = history.is_file();
    if found {
        claude(&history, out, &mut sessions)?;
    }
    let found = codex::Codex::new()?.load(&mut sessions)? | found;
    let found = antigravity::load(&mut sessions)? | found;
    ensure!(found, "no history found (Claude: {}, Codex, Antigravity)", history.display());
    for session in sessions.values_mut() {
        session.prompts.sort_by_key(|p| p.ts);
        session.prompts.dedup_by(|a, b| a.text.trim() == b.text.trim());
    }
    if !quiet {
        println!(
            "Found {} conversations, {} prompts",
            sessions.len(),
            sessions.values().map(|s| s.prompts.len()).sum::<usize>()
        );
    }
    vault::build(out, sessions, started.try_into()?)?;
    // A write during the scan must trigger another sync, even if SQLite has not checkpointed.
    guard.set_len(1)?;
    guard.set_modified(started)?;
    if quiet {
        eprintln!("\x1b[2mdone.\x1b[0m");
    }
    if !quiet {
        println!(
            "Done! Vault: {}\nDatabase: {}\nIndex: {}",
            out.join("vault").display(),
            out.join("prompts.db").display(),
            out.join("vault/_index.md").display()
        );
    }
    Ok(())
}

fn stale(out: &Path) -> Result<bool> {
    let db = out.join("prompts.db");
    let last = if !db.is_file() {
        SystemTime::UNIX_EPOCH
    } else {
        match fs::metadata(out.join(".sync.lock")) {
            Ok(m) if m.len() == 1 => m.modified()?,
            _ => db.metadata()?.modified()?,
        }
    };
    let newer = |p: &Path| -> Result<bool> {
        match p.metadata() {
            Ok(meta) => Ok(meta.is_file() && meta.modified()? > last),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(false),
            Err(e) => Err(e.into()),
        }
    };
    if newer(&setting("HISTORY", home()?.join(".claude/history.jsonl")))? {
        return Ok(true);
    }
    let codex = codex::Codex::new()?;
    if let Some(dir) = &codex.root
        && dir.is_dir()
    {
        for entry in fs::read_dir(dir)? {
            let path = entry?.path();
            let name = crate::basename(&path.to_string_lossy()).to_owned();
            if (matches!(name.as_str(), "history.jsonl" | "session_index.jsonl")
                || ((name.starts_with("thread_history_") || name.starts_with("state_"))
                    && (name.ends_with(".sqlite") || name.ends_with(".sqlite-wal"))))
                && newer(&path)?
            {
                return Ok(true);
            }
        }
    }
    if codex.dir.is_dir() {
        for file in codex::rollouts(&codex.dir) {
            if newer(file?.path())? {
                return Ok(true);
            }
        }
    }
    for root in antigravity::roots()? {
        let dir = root.join("conversations");
        if !dir.is_dir() {
            continue;
        }
        if newer(&root.join("conversation_summaries.db"))?
            || newer(&root.join("conversation_summaries.db-wal"))?
        {
            return Ok(true);
        }
        for file in fs::read_dir(dir)? {
            let path = file?.path();
            if path.extension().is_some_and(|s| s == "db" || s == "db-wal") && newer(&path)? {
                return Ok(true);
            }
        }
    }
    Ok(false)
}
pub fn refresh(out: &Path) -> Result<()> {
    if stale(out)? {
        run(out, true)?;
    }
    Ok(())
}
