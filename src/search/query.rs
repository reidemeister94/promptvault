use anyhow::{Context, Result};
use rusqlite::{Connection, params};
use serde::Serialize;

pub fn synonyms(key: &str) -> &'static [&'static str] {
    match key.to_ascii_lowercase().as_str() {
        "test" => &["test", "pytest", "unittest", "testing"],
        "fix" => &["fix", "bug", "patch", "repair", "debug"],
        "add" => &["add", "create", "implement", "new", "feature"],
        "refactor" => &["refactor", "restructure", "reorganize", "clean"],
        "deploy" => &["deploy", "release", "ship", "publish"],
        _ => &[],
    }
}
pub fn clean_query(s: &str) -> String {
    s.replace(['"', '+', '*', '(', ')', '^', '~', ':', '/'], "")
}
fn expressions(query: &str) -> Vec<String> {
    if query.trim().is_empty() {
        return vec![String::new()];
    }
    let clean = clean_query(query).replace('-', " ");
    let words: Vec<_> =
        clean.split_whitespace().filter(|w| w.chars().any(char::is_alphanumeric)).collect();
    if words.is_empty() {
        return Vec::new();
    }
    let mut groups = Vec::new();
    for (i, w) in words.iter().enumerate() {
        let suffix = if i + 1 == words.len() { "*" } else { "" };
        let syn = synonyms(w);
        // FTS operators and punctuation in user text must stay literal.
        groups.push(if syn.is_empty() {
            format!("\"{w}\"{suffix}")
        } else {
            format!(
                "({})",
                syn.iter().map(|s| format!("{s}{suffix}")).collect::<Vec<_>>().join(" OR ")
            )
        });
    }
    let mut terms = vec![groups.join(" AND ")];
    if words.len() > 1 {
        terms.push(words.iter().map(|w| format!("\"{w}\"*")).collect::<Vec<_>>().join(" OR "));
    }
    terms
}

#[derive(Default, clap::Args)]
pub struct Filters {
    #[arg(long)]
    pub project: Option<String>,
    #[arg(long,value_parser=["today","week","month"])]
    pub date_range: Option<String>,
    #[arg(long)]
    pub tag: Option<String>,
    #[arg(long,value_parser=["claude-code","codex","antigravity"])]
    pub source: Option<String>,
    #[arg(long)]
    pub date: Option<String>,
    #[arg(skip)]
    pub exact: bool,
}
impl Filters {
    fn dates(&self) -> Result<(Option<i64>, Option<i64>)> {
        const DAY: i64 = 86_400_000;
        if let Some(day) = &self.date {
            let start = format!("{day}T00:00:00Z")
                .parse::<jiff::Timestamp>()
                .with_context(|| format!("Invalid date format: {day}. Use YYYY-MM-DD."))?
                .as_millisecond();
            return Ok((Some(start), Some(start + DAY)));
        }
        let days = match self.date_range.as_deref() {
            Some("today") => 0,
            Some("week") => 7,
            Some("month") => 30,
            _ => return Ok((None, None)),
        };
        Ok((Some((jiff::Timestamp::now().as_millisecond() / DAY - days) * DAY), None))
    }
}
pub struct Conversation {
    pub id: String,
    pub name: String,
    pub project: String,
    pub start: i64,
    pub end: i64,
    pub count: i64,
    pub file: String,
    pub source: String,
    pub favorite: bool,
}
#[derive(Serialize)]
pub struct Hit {
    pub prompt: String,
    pub timestamp: i64,
    pub project: String,
    pub conversation: String,
    pub md_path: String,
    #[serde(skip)]
    pub source: String,
    #[serde(skip)]
    pub id: String,
    #[serde(skip)]
    pub seq: i64,
}

fn select<T>(
    db: &Connection,
    query: &str,
    filters: &Filters,
    limit: i64,
    sql: &str,
    read: impl Fn(&rusqlite::Row) -> rusqlite::Result<T>,
) -> Result<Vec<T>> {
    let (from, to) = filters.dates()?;
    let project =
        filters.project.as_ref().map(|p| if filters.exact { p.clone() } else { format!("%{p}%") });
    let op = if filters.exact { "=" } else { "LIKE" };
    let predicate = format!(
        "(?2 IS NULL OR c.project {op} ?2)
        AND (?3 IS NULL OR c.start_ts>=?3) AND (?4 IS NULL OR c.start_ts<?4)
        AND (?5 IS NULL OR c.source=?5)
        AND (?6 IS NULL OR c.session_id IN (SELECT session_id FROM tags WHERE tag=?6))"
    );
    let mut stmt = db.prepare(&sql.replace("FILTERS", &predicate))?;
    for expr in expressions(query) {
        let rows = stmt
            .query_map(params![expr, project, from, to, filters.source, filters.tag, limit], &read)?
            .collect::<Result<Vec<_>, _>>()?;
        if !rows.is_empty() {
            return Ok(rows);
        }
    }
    Ok(Vec::new())
}

pub fn conversations(
    db: &Connection,
    q: &str,
    f: &Filters,
    limit: i64,
) -> Result<Vec<Conversation>> {
    let predicate = if q.trim().is_empty() {
        "c.prompt_count>0"
    } else {
        "c.session_id IN (SELECT DISTINCT p.session_id FROM prompts_fts JOIN prompts p ON p.id=prompts_fts.rowid WHERE prompts_fts MATCH ?1)"
    };
    let sql=format!("SELECT c.session_id,coalesce(c.display_name,c.name),coalesce(c.project,''),c.start_ts,c.end_ts,c.prompt_count,c.md_path,c.source,
        c.session_id IN (SELECT session_id FROM tags WHERE tag='bookmarked')
        FROM conversations c WHERE {predicate} AND FILTERS ORDER BY c.start_ts DESC LIMIT ?7");
    select(db, q, f, limit, &sql, |r| {
        Ok(Conversation {
            id: r.get(0)?,
            name: r.get(1)?,
            project: r.get(2)?,
            start: r.get(3)?,
            end: r.get(4)?,
            count: r.get(5)?,
            file: r.get(6)?,
            source: r.get(7)?,
            favorite: r.get(8)?,
        })
    })
}

pub fn hits(db: &Connection, q: &str, f: &Filters, limit: i64) -> Result<Vec<Hit>> {
    let clause = if q.trim().is_empty() {
        "WHERE FILTERS AND NOT (trim(p.prompt_text) GLOB '/[a-z]*' AND trim(p.prompt_text) NOT LIKE '% %'
        AND instr(trim(p.prompt_text),char(10))=0)
        AND p.prompt_text NOT GLOB '[[]Image #[0-9]*[]]' AND length(trim(p.prompt_text))>0 ORDER BY p.timestamp DESC"
    } else {
        "JOIN prompts_fts ON prompts_fts.rowid=p.id WHERE prompts_fts MATCH ?1 AND FILTERS ORDER BY prompts_fts.rank"
    };
    let sql=format!("SELECT p.prompt_text,p.timestamp,coalesce(p.project,''),coalesce(c.display_name,c.name),c.md_path,c.source,p.session_id,p.seq
        FROM prompts p JOIN conversations c ON p.session_id=c.session_id {clause} LIMIT ?7");
    select(db, q, f, limit, &sql, |r| {
        Ok(Hit {
            prompt: r.get(0)?,
            timestamp: r.get(1)?,
            project: r.get(2)?,
            conversation: r.get(3)?,
            md_path: r.get(4)?,
            source: r.get(5)?,
            id: r.get(6)?,
            seq: r.get(7)?,
        })
    })
}
