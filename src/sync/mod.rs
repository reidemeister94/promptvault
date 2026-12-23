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

fn json_lines(path: &Path, strict: bool, mut visit: impl FnMut(Value) -> Result<()>) -> Result<()> {
    let mut input = BufReader::new(File::open(path)?);
    let mut buf = Vec::new();
    let mut line = 0;
    loop {
        buf.clear();
        if input.read_until(b'\n', &mut buf)? == 0 {
            break;
        }
        line += 1;
        if buf.iter().all(u8::is_ascii_whitespace) {
            continue;
        }
        match serde_json::from_slice(&buf) {
            Ok(value) => visit(value).with_context(|| format!("{}:{line}", path.display()))?,
            Err(err) if strict => {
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
    json_lines(history, true, |entry| {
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
    match fs::read_to_string(&saved) {
        Ok(s) if !s.trim().is_empty() => return Ok(s),
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(e.into()),
        _ => {}
    }
    let raw = match fs::read_to_string(cache.join(name)) {
        Ok(s) => s,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(String::new()),
        Err(e) => return Err(e.into()),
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
    guard.set_modified(started)?;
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
