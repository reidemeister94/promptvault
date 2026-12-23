pub mod query;
pub mod tags;
use crate::{basename, date, home, sync, truncate};
use anyhow::Result;
use query::{Conversation, Hit};
use rusqlite::Connection;
use std::{fmt::Write, fs, path::Path};

pub const B: &str = "\x1b[1m";
pub const DIM: &str = "\x1b[2m";
pub const R: &str = "\x1b[0m";

const CYAN: &str = "\x1b[36m";
const LAV: &str = "\x1b[38;2;180;190;254m";

fn badge(source: &str) -> &'static str {
    match source {
        "codex" => "\x1b[38;2;250;179;135mcx\x1b[0m",
        "antigravity" => "\x1b[38;2;137;180;250mag\x1b[0m",
        _ => "\x1b[38;2;203;166;247mcc\x1b[0m",
    }
}
pub fn project(path: &str) -> String {
    let name = basename(path);
    if home().is_ok_and(|h| h.file_name().is_some_and(|s| s == name)) {
        return "~".into();
    }
    if name.chars().nth(20).is_some() {
        format!("{}…", name.chars().take(19).collect::<String>())
    } else {
        name.replace(['\t', '\n', '\r'], " ")
    }
}
fn clean(text: &str) -> String {
    let text = sync::paste_marker().replace_all(text, "");
    let images = sync::image_marker().find_iter(&text).count();
    let s = sync::image_marker()
        .replace_all(&text, "")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    if !s.is_empty() {
        s
    } else {
        match images {
            0 => s,
            1 => "(image)".into(),
            _ => "(images)".into(),
        }
    }
}
fn preview(s: &str, n: usize) -> String {
    let s = clean(s);
    if s.is_empty() { "(empty)".into() } else { truncate(&s, n) }
}

pub fn conversation_lines(rows: &[Conversation]) -> Result<String> {
    let mut out = String::new();
    for c in rows {
        let mut title = clean(&c.name).split_whitespace().take(4).collect::<Vec<_>>().join(" ");
        if title.chars().nth(35).is_some() {
            title = title.chars().take(33).collect::<String>() + "..";
        }
        let star = if c.favorite { "\x1b[38;2;166;227;161m★\x1b[0m " } else { "  " };
        write!(
            out,
            "{}\t{star}{DIM}{}  {:2}p{R}  {}  {LAV}{:16}{R}  {title}\t{}",
            c.file,
            date(c.start)?.strftime("%m-%d %R"),
            c.count,
            badge(&c.source),
            project(&c.project),
            c.id
        )?;
        if let Some(seq) = c.best_seq {
            // Field four drives preview and open. Copy and export still need the whole session.
            write!(out, "\t{seq}\tconv")?;
        }
        out.push('\n');
    }
    Ok(out)
}
pub fn prompt_lines(rows: &[Hit], widget: bool) -> Result<String> {
    let mut out = String::new();
    for h in rows {
        let ts = date(h.timestamp)?.strftime("%m-%d %R").to_string();
        if widget {
            let s = clean(&h.prompt);
            if !s.is_empty() {
                writeln!(out, "{ts}\t{s}")?;
            }
        } else {
            writeln!(
                out,
                "{}\t{DIM}{ts}{R}  {}  {LAV}{:16}{R}  {}\t{}\t{}",
                h.md_path,
                badge(&h.source),
                project(&h.project),
                preview(&h.prompt, 80),
                h.id,
                h.seq
            )?;
        }
    }
    Ok(out)
}
pub fn plain(rows: &[Hit], q: &str) -> Result<()> {
    let n = rows.len();
    if q.is_empty() {
        println!("\n{B}Last {n} prompts:{R}\n");
    } else if n == 0 {
        println!("No results for '{q}'");
    } else {
        println!("\n{B}Found {n} result(s) for '{q}':{R}\n");
    }
    for h in rows {
        let source = if q.is_empty() { String::new() } else { format!("{}  ", badge(&h.source)) };
        println!(
            "  {CYAN}{}{R}  {source}{B}{}{R}\n  {DIM}{} · {}{R}\n",
            date(h.timestamp)?.strftime("%F %R"),
            preview(&h.prompt, 120),
            truncate(&h.conversation, 50),
            project(&h.project)
        );
    }
    Ok(())
}
pub fn list(rows: &[Conversation]) -> Result<()> {
    if rows.is_empty() {
        println!("No conversations found.");
        return Ok(());
    }
    println!("\n{B}{} conversation(s):{R}\n", rows.len());
    for c in rows {
        println!(
            "  {CYAN}{}–{}{R}  {B}{}{R}  \x1b[32m{}p{R}  {DIM}{}{R}\n",
            date(c.start)?.strftime("%F %R"),
            date(c.end)?.strftime("%R"),
            c.name,
            c.count,
            project(&c.project)
        );
    }
    Ok(())
}
pub fn stats(db: &Connection) -> Result<()> {
    let (count,prompts,projects,first,last):(i64,i64,i64,Option<i64>,Option<i64>)=db.query_row("SELECT count(*) FILTER(WHERE prompt_count>0),coalesce(sum(prompt_count),0),count(DISTINCT project) FILTER(WHERE prompt_count>0),min(start_ts),max(end_ts) FROM conversations",[],|r|Ok((r.get(0)?,r.get(1)?,r.get(2)?,r.get(3)?,r.get(4)?)))?;
    println!(
        "\n{B}Prompt Vault{R} {DIM}v{}{R}\n\n  Conversations:  {CYAN}{count}{R}\n  Prompts:        {CYAN}{prompts}{R}\n  Projects:       {CYAN}{projects}{R}",
        env!("CARGO_PKG_VERSION")
    );
    if let (Some(a), Some(b)) = (first, last) {
        println!(
            "  Date range:     {CYAN}{} — {}{R}\n\n  {B}Top projects:{R}",
            date(a)?.strftime("%F %R"),
            date(b)?.strftime("%F %R")
        );
        let mut stmt=db.prepare("SELECT coalesce(project,''),count(*) AS n FROM conversations GROUP BY project ORDER BY n DESC,project DESC LIMIT 5")?;
        let mut rows = stmt.query([])?;
        let mut max = 0;
        while let Some(row) = rows.next()? {
            let n: i64 = row.get(1)?;
            max = max.max(n);
            println!(
                "    {:22} \x1b[33m{}{R} {n}",
                project(&row.get::<_, String>(0)?),
                "█".repeat((n * 30 / max).max(1) as usize)
            );
        }
    }
    println!();
    Ok(())
}
pub fn export(rows: &[Hit], q: &str, format: &str, path: Option<&Path>) -> Result<()> {
    let text = if format == "json" {
        serde_json::to_string_pretty(rows)?
    } else if rows.is_empty() {
        format!("No results for '{q}'")
    } else if format == "csv" {
        let mut writer =
            csv::WriterBuilder::new().terminator(csv::Terminator::CRLF).from_writer(Vec::new());
        for h in rows {
            writer.serialize(h)?;
        }
        String::from_utf8(writer.into_inner()?)?
    } else {
        let mut out = String::new();
        for (i, h) in rows.iter().enumerate() {
            if i > 0 {
                out.push_str("\n---\n\n");
            }
            writeln!(
                out,
                "## {} — {}\n\n**Project:** {}\n\n{}",
                date(h.timestamp)?.strftime("%F %R"),
                h.conversation,
                h.project,
                h.prompt
            )?;
        }
        out
    };
    if let Some(p) = path {
        fs::write(p, text)?;
    } else {
        println!("{text}");
    }
    Ok(())
}
