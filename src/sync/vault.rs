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
    conversation: &mut rusqlite::Statement,
    insert: &mut rusqlite::Statement,
    id: &str,
    mut s: Session,
    files: &mut Publication,
) -> Result<Document> {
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
    let body = markdown(id, s.source, &project, start, end, &s.prompts)?;
    let path = files.session_path(&prefix.to_string(), &short, id, &name, &body)?;
    conversation.execute(params![
        id,
        name,
        s.title,
        project,
        start.as_millisecond(),
        end.as_millisecond(),
        count as i64,
        path,
        s.source
    ])?;
    for (i, p) in s.prompts.iter().enumerate() {
        insert.execute(params![id, p.text.trim(), p.ts, p.project, i as i64 + 1])?;
    }
    let link = format!(
        "- [{} {name}]({path}) — {count} prompts | `{}`",
        start.strftime("%m-%d"),
        basename(&project)
    );
    Ok(Document { start, link })
}

fn owner(text: &[u8]) -> Option<&str> {
    let mut lines = text.split(|&byte| byte == b'\n');
    let first = lines.next()?;
    if first != b"---" && first != b"---\r" {
        return None;
    }
    let header = lines.next()?;
    // Require a complete session_id line before allowing a replacement or a prune.
    lines.next()?;
    let header = header.strip_suffix(b"\r").unwrap_or(header);
    let id = std::str::from_utf8(header.strip_prefix(b"session_id: ")?).ok()?;
    (!id.is_empty()).then_some(id)
}

struct Publication {
    root: std::path::PathBuf,
    stage: tempfile::TempDir,
    fresh: bool,
    used: HashSet<String>,
    dirs: HashSet<std::path::PathBuf>,
    changes: Vec<(std::path::PathBuf, bool)>,
}
impl Publication {
    fn new(out: &Path) -> Result<Self> {
        let root = out.join("vault");
        let fresh = !root.try_exists()?;
        ensure!(!root.is_symlink() && (fresh || root.is_dir()), "Expected a local vault directory");
        let stage = tempfile::tempdir_in(out)?;
        private_dir(&stage.path().join("new"))?;
        Ok(Self {
            root,
            stage,
            fresh,
            used: HashSet::new(),
            dirs: HashSet::new(),
            changes: Vec::new(),
        })
    }
    fn session_path(
        &mut self,
        prefix: &str,
        short: &str,
        id: &str,
        name: &str,
        body: &str,
    ) -> Result<String> {
        let mut path = format!("{prefix}__{short}__{name}.md");
        // Older indexes can map several IDs to one filename. Preserve its on-disk owner
        // even when a different session sorts first during the rebuild.
        let allocated = self.used.contains(&path);
        let mut old = if allocated { None } else { self.existing(&path)? };
        if allocated
            || old
                .as_deref()
                .and_then(owner)
                .is_some_and(|other| other != id && other.starts_with(short))
        {
            path = format!("{prefix}__{id}__{name}.md");
            ensure!(!self.used.contains(&path), "Duplicate vault path {path}");
            old = self.existing(&path)?;
        }
        ensure!(
            old.as_deref().is_none_or(|bytes| owner(bytes) == Some(id)),
            "Refusing to overwrite an unrelated file at {}",
            self.root.join(&path).display()
        );
        self.stage(&path, old, body)?;
        self.used.insert(path.clone());
        Ok(path)
    }

    fn existing(&mut self, relative: &str) -> Result<Option<Vec<u8>>> {
        let file = Path::new(relative);
        let path = self.root.join(file);
        let dir = file.parent().context("Missing vault directory")?;
        if self.dirs.insert(dir.into()) && !self.fresh {
            ensure!(
                dir.ancestors().all(|d| !self.root.join(d).is_symlink()),
                "Unexpected symlink in vault"
            );
            private_dir(&self.root.join(dir))?;
        }
        if self.fresh || !path.try_exists()? {
            return Ok(None);
        }
        ensure!(!path.is_symlink() && path.is_file(), "Invalid destination {}", path.display());
        Ok(Some(fs::read(path)?))
    }

    fn stage(&mut self, relative: &str, old: Option<Vec<u8>>, body: &str) -> Result<()> {
        let file = Path::new(relative);
        let backup = if let Some(old) = old {
            if old == body.as_bytes() {
                return Ok(());
            }
            fs::write(self.stage.path().join(self.changes.len().to_string()), old)?;
            true
        } else {
            false
        };
        let staged = self.stage.path().join("new").join(file);
        private_dir(staged.parent().context("Invalid staging path")?)?;
        fs::write(staged, body)?;
        if !self.fresh {
            self.changes.push((file.into(), backup));
        }
        Ok(())
    }
    fn publish(self, tx: rusqlite::Transaction) -> Result<HashSet<String>> {
        let new = self.stage.path().join("new");
        if self.fresh {
            fs::rename(&new, &self.root)?;
            if let Err(e) = tx.commit() {
                fs::rename(&self.root, new)?;
                return Err(e.into());
            }
            return Ok(self.used);
        }
        // Keep old bytes until both the last rename and the SQLite commit have succeeded.
        let mut applied = 0;
        let result = (|| -> Result<()> {
            for (file, _) in &self.changes {
                fs::rename(new.join(file), self.root.join(file))?;
                applied += 1;
            }
            tx.commit()?;
            Ok(())
        })();
        if let Err(cause) = result {
            for (i, (file, backup)) in self.changes[..applied].iter().enumerate().rev() {
                let path = self.root.join(file);
                let undo = if *backup {
                    fs::rename(self.stage.path().join(i.to_string()), path)
                } else {
                    fs::remove_file(path)
                };
                if let Err(e) = undo {
                    let saved = self.stage.keep();
                    anyhow::bail!("{cause}. Rollback failed: {e}. Backups: {}", saved.display());
                }
            }
            return Err(cause);
        }
        Ok(self.used)
    }
}

pub(super) fn build(out: &Path, sessions: Sessions, started: Timestamp) -> Result<()> {
    let mut files = Publication::new(out)?;
    let mut db = Connection::open(out.join("prompts.db"))?;
    db.pragma_update(None, "journal_mode", "WAL")?;
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let old = if tx.table_exists(None, "conversations")? {
        tx.prepare("SELECT md_path,session_id FROM conversations WHERE md_path IS NOT NULL")?
            .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?
            .collect::<Result<Vec<_>, _>>()?
    } else {
        Vec::new()
    };
    tx.execute_batch("DROP TABLE IF EXISTS prompts_fts; DROP TABLE IF EXISTS prompts; DROP TABLE IF EXISTS conversations;")?;
    tx.execute_batch(include_str!("schema.sql"))?;
    let mut docs = Vec::with_capacity(sessions.len());
    let mut total = 0;
    {
        let mut conversation =
            tx.prepare("INSERT INTO conversations VALUES (?,?,?,?,?,?,?,?,?)")?;
        let mut insert = tx.prepare(
            "INSERT INTO prompts(session_id,prompt_text,timestamp,project,seq) VALUES (?,?,?,?,?)",
        )?;
        for (id, s) in sessions {
            total += s.prompts.len();
            let doc = store(&mut conversation, &mut insert, &id, s, &mut files)?;
            docs.push(doc);
        }
    }
    let previous = files.existing("_index.md")?;
    ensure!(
        previous.as_deref().is_none_or(|v| v.starts_with(b"# Prompt Vault Index")),
        "Refusing to overwrite an unrelated _index.md"
    );
    files.stage("_index.md", previous, &index(&mut docs, total, started)?)?;
    tx.execute("INSERT INTO prompts_fts(prompts_fts) VALUES('rebuild')", [])?;
    let used = files.publish(tx)?;
    let root = out.join("vault");
    for (file, id) in old {
        if !used.contains(&file)
            && file.ends_with(".md")
            && Path::new(&file).components().all(|c| matches!(c, std::path::Component::Normal(_)))
        {
            let path = root.join(file);
            if path.is_file()
                && !path.ancestors().take_while(|p| *p != root).any(Path::is_symlink)
                && owner(&fs::read(&path)?) == Some(id.as_str())
            {
                fs::remove_file(path)?;
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn failed_rename_restores_already_published_files() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("vault");
        fs::create_dir(&root).unwrap();
        let original = "---\nsession_id: a\nold";
        fs::write(root.join("a.md"), original).unwrap();
        let mut files = Publication::new(dir.path()).unwrap();
        files.stage("a.md", Some(original.as_bytes().to_vec()), "new").unwrap();
        files.stage("b.md", None, "new").unwrap();
        fs::create_dir(root.join("b.md")).unwrap();
        let mut db = Connection::open_in_memory().unwrap();
        assert!(files.publish(db.transaction().unwrap()).is_err());
        assert_eq!(fs::read_to_string(root.join("a.md")).unwrap(), original);
    }
}
