use super::{Prompt, Session, Sessions, image_marker, paste_marker, private_dir};
use crate::{basename, date, truncate};
use anyhow::{Context, Result, ensure};
use jiff::Timestamp;
use rusqlite::{Connection, TransactionBehavior, params};
use std::{collections::HashSet, fmt::Write, fs, path::Path};

fn command(text: &str) -> bool {
    let mut words = text.split_whitespace();
    let Some(cmd) = words.next().and_then(|s| s.strip_prefix('/')) else { return false };
    matches!(
        cmd,
        "help"
            | "compact"
            | "clear"
            | "config"
            | "cost"
            | "doctor"
            | "init"
            | "login"
            | "logout"
            | "mcp"
            | "memory"
            | "model"
            | "permissions"
            | "review"
            | "status"
            | "terminal-setup"
            | "vim"
            | "hooks"
            | "listen"
            | "resume"
            | "fast"
    ) || (words.next().is_none()
        && cmd.starts_with(|c: char| c.is_ascii_lowercase())
        && cmd.chars().all(|c| c.is_alphanumeric() || matches!(c, '_' | '-')))
}

fn slug(s: &str) -> String {
    let mut result = String::new();
    let mut dash = false;
    for c in s.chars().take(60).flat_map(char::to_lowercase) {
        if c == '-' || c.is_whitespace() {
            dash = true;
        } else if c.is_ascii_alphanumeric() {
            if dash && !result.is_empty() {
                result.push('-')
            }
            dash = false;
            result.push(c);
        }
    }
    result
}
fn capitalize(s: &str) -> String {
    let mut chars = s.chars();
    chars.next().map(|c| format!("{}{}", c.to_uppercase(), chars.as_str())).unwrap_or_default()
}
fn title(s: &str) -> Option<String> {
    let text = image_marker().replace_all(s, "");
    let text = paste_marker().replace_all(&text, "");
    let clean = pattern!(r"^cd\s+\S+\s*;\s*/usr/bin/env\s+\S+\s*")
        .replace(&text, "")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    (clean.chars().nth(2).is_some()).then(|| truncate(&capitalize(&clean), 80))
}
fn duration(minutes: i64) -> String {
    match minutes {
        0 => "<1 min".into(),
        1..60 => format!("{minutes} min"),
        _ => format!("{}h {}m", minutes / 60, minutes % 60),
    }
}
fn markdown(
    id: &str,
    source: &str,
    project: &str,
    start: Timestamp,
    end: Timestamp,
    items: &[Prompt],
) -> Result<String> {
    let count = items.len();
    let heading = items[0].text.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut body = format!(
        "---\nsession_id: {id}\nproject: {project}\nstarted: {}\nended: {}\nprompt_count: {count}\nsource: {source}\ntags:\n  - {source}\n  - promptvault\n---\n\n# {}\n\n**Project:** `{project}`\n**Duration:** {} - {} ({})\n**Prompts:** {count}\n\n---\n",
        start.strftime("%FT%T"),
        end.strftime("%FT%T"),
        capitalize(&heading.chars().take(80).collect::<String>()),
        start.strftime("%F %R"),
        end.strftime("%R"),
        duration((end.as_millisecond() - start.as_millisecond()) / 60_000)
    );
    for (i, p) in items.iter().enumerate() {
        writeln!(body, "\n## Prompt {} — {}\n", i + 1, date(p.ts)?.strftime("%T"))?;
        let mut blank = false;
        for line in p.text.trim().split('\n') {
            let line = line.trim_end();
            if !blank || !line.is_empty() {
                writeln!(body, "{line}")?;
            }
            blank = line.is_empty();
        }
    }
    Ok(body)
}

struct Document {
    start: Timestamp,
    path: String,
    link: String,
}
fn index(docs: &mut [Document], total: usize, now: Timestamp) -> Result<String> {
    docs.sort_by_key(|d| std::cmp::Reverse(d.start));
    let mut body = format!(
        "# Prompt Vault Index\n\n**Total conversations:** {}\n**Total prompts:** {total}\n**Generated:** {}\n\n---\n",
        docs.len(),
        now.strftime("%F %R UTC")
    );
    let mut month = String::new();
    for doc in docs {
        let key = doc.start.strftime("%B %Y").to_string();
        if key != month {
            writeln!(body, "\n## {key}\n")?;
            month = key;
        }
        writeln!(body, "{}", doc.link)?;
    }
    Ok(body)
}

fn store(
    tx: &Connection,
    id: &str,
    mut s: Session,
    used: &mut HashSet<String>,
) -> Result<(Document, String)> {
    ensure!(
        !id.is_empty() && !id.contains(['/', '\\', ':']) && !id.chars().any(char::is_control),
        "Invalid session ID"
    );
    let first = s.prompts.first().context("Empty session")?;
    let project = first.project.clone();
    let start = date(first.ts)?;
    let end = date(s.prompts.last().context("Empty session")?.ts)?;
    let short: String = id.chars().take(8).collect();
    let count = s.prompts.iter().filter(|p| !command(&p.text)).count();
    if count > 0 {
        s.prompts.retain(|p| !command(&p.text));
    }
    let candidates =
        s.prompts.iter().map(|p| p.text.trim()).filter(|t| count > 0 && t.chars().nth(2).is_some());
    let name = candidates
        .clone()
        .map(slug)
        .find(|s| !s.is_empty())
        .unwrap_or_else(|| format!("session-{short}"));
    if s.title.is_empty() {
        s.title = candidates.filter_map(title).next().unwrap_or_else(|| "(no text prompts)".into());
    }
    let prefix = start.strftime("%Y/%m/%F");
    let mut path = format!("{prefix}__{short}__{name}.md");
    if !used.insert(path.clone()) {
        path = format!("{prefix}__{id}__{name}.md");
        ensure!(used.insert(path.clone()), "Duplicate vault path {path}");
    }
    tx.execute(
        "INSERT INTO conversations VALUES (?,?,?,?,?,?,?,?,?)",
        params![
            id,
            name,
            s.title,
            project,
            start.as_millisecond(),
            end.as_millisecond(),
            count as i64,
            path,
            s.source
        ],
    )?;
    let mut insert = tx.prepare(
        "INSERT INTO prompts(session_id,prompt_text,timestamp,project,seq) VALUES (?,?,?,?,?)",
    )?;
    for (i, p) in s.prompts.iter().enumerate() {
        insert.execute(params![id, p.text.trim(), p.ts, p.project, i as i64 + 1])?;
    }
    let link = format!(
        "- [{} {name}]({path}) — {count} prompts | `{}`",
        start.strftime("%m-%d"),
        basename(&project)
    );
    let body = markdown(id, s.source, &project, start, end, &s.prompts)?;
    Ok((Document { start, path, link }, body))
}

pub(super) fn build(out: &Path, sessions: Sessions, started: Timestamp) -> Result<()> {
    let root = out.join("vault");
    private_dir(&root)?;
    let stage = tempfile::tempdir_in(&root)?;
    let mut db = Connection::open(out.join("prompts.db"))?;
    db.pragma_update(None, "journal_mode", "WAL")?;
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let old = if tx.table_exists(None, "conversations")? {
        tx.prepare("SELECT md_path FROM conversations WHERE md_path IS NOT NULL")?
            .query_map([], |r| r.get::<_, String>(0))?
            .collect::<Result<Vec<_>, _>>()?
    } else {
        Vec::new()
    };
    tx.execute_batch("DROP TABLE IF EXISTS prompts_fts; DROP TABLE IF EXISTS prompts; DROP TABLE IF EXISTS conversations;")?;
    tx.execute_batch(include_str!("schema.sql"))?;
    let mut docs = Vec::new();
    let mut used = HashSet::new();
    let mut changed = Vec::new();
    let mut total = 0;
    for (id, s) in sessions {
        total += s.prompts.len();
        let (doc, body) = store(&tx, &id, s, &mut used)?;
        let path = root.join(&doc.path);
        if fs::read(&path).as_deref().ok() != Some(body.as_bytes()) {
            private_dir(path.parent().context("Invalid vault path")?)?;
            let tmp = stage.path().join(changed.len().to_string());
            fs::write(&tmp, body)?;
            changed.push((tmp, path));
        }
        docs.push(doc);
    }
    let staged_index = stage.path().join("_index.md");
    fs::write(&staged_index, index(&mut docs, total, started)?)?;
    changed.push((staged_index, root.join("_index.md")));
    tx.execute("INSERT INTO prompts_fts(prompts_fts) VALUES('rebuild')", [])?;
    for (tmp, dest) in changed {
        fs::rename(tmp, dest)?;
    }
    tx.commit()?;
    for file in old {
        if !used.contains(&file)
            && file.ends_with(".md")
            && Path::new(&file).components().all(|c| matches!(c, std::path::Component::Normal(_)))
        {
            let path = root.join(file);
            if path.is_file() {
                fs::remove_file(path)?;
            }
        }
    }
    Ok(())
}
