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
struct Search {
    all: String,
    fallback: Option<String>,
    phrase: String,
    prefix: Option<String>,
    near: Option<String>,
}

fn expressions(query: &str) -> Option<Search> {
    let clean = clean_query(query).replace('-', " ");
    let words: Vec<_> =
        clean.split_whitespace().filter(|w| w.chars().any(char::is_alphanumeric)).collect();
    if words.is_empty() {
        return None;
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
    let multiple = words.len() > 1;
    let phrase = format!("\"{}\"", words.join(" "));
    Some(Search {
        all: groups.join(" AND "),
        fallback: multiple
            .then(|| words.iter().map(|w| format!("\"{w}\"*")).collect::<Vec<_>>().join(" OR ")),
        prefix: (multiple || !synonyms(words[0]).is_empty()).then(|| format!("{phrase}*")),
        near: multiple.then(|| format!("NEAR(\"{}\"*, 6)", words.join("\" \""))),
        phrase,
    })
}

// Score the same candidate query in every tier. BM25 scores from different MATCH queries
// depend on different term frequencies and cannot be compared directly.
const TIER: &str = "CASE
    WHEN ?8 IS NULL THEN 3
    WHEN p.id IN (SELECT rowid FROM prompts_fts WHERE prompts_fts MATCH ?8) THEN 0
    WHEN ?9 IS NULL THEN 3
    WHEN p.id IN (SELECT rowid FROM prompts_fts WHERE prompts_fts MATCH ?9) THEN 1
    WHEN ?10 IS NULL THEN 3
    WHEN p.id IN (SELECT rowid FROM prompts_fts WHERE prompts_fts MATCH ?10) THEN 2
    ELSE 3 END";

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
    pub best_seq: Option<i64>,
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
        "(?1 IS NULL OR c.project {op} ?1)
        AND (?2 IS NULL OR c.start_ts>=?2) AND (?3 IS NULL OR c.start_ts<?3)
        AND (?4 IS NULL OR c.source=?4)
        AND (?5 IS NULL OR c.session_id IN (SELECT session_id FROM tags WHERE tag=?5))"
    );
    let mut stmt = db.prepare(&sql.replace("FILTERS", &predicate))?;
    let base = params![project, from, to, filters.source, filters.tag, limit];
    if query.trim().is_empty() {
        return Ok(stmt.query_map(base, read)?.collect::<Result<_, _>>()?);
    }
    let Some(search) = expressions(query) else { return Ok(Vec::new()) };
    let mut run = |expr: &str, phrase: Option<&str>| -> Result<Vec<T>> {
        let terms = params![expr, phrase, search.prefix, search.near];
        let args = rusqlite::params_from_iter(base.iter().chain(terms));
        Ok(stmt.query_map(args, &read)?.collect::<Result<_, _>>()?)
    };
    let rows = run(&search.all, Some(&search.phrase))?;
    if rows.is_empty()
        && let Some(fallback) = search.fallback
    {
        return run(&fallback, None);
    }
    Ok(rows)
}

pub fn conversations(
    db: &Connection,
    q: &str,
    f: &Filters,
    limit: i64,
) -> Result<Vec<Conversation>> {
    let columns = "c.session_id,coalesce(c.display_name,c.name),coalesce(c.project,''),
        c.start_ts,c.end_ts,c.prompt_count,c.md_path,c.source,
        c.session_id IN (SELECT session_id FROM tags WHERE tag='bookmarked')";
    let sql = if q.trim().is_empty() {
        format!(
            "SELECT {columns}, NULL FROM conversations c WHERE c.prompt_count>0 AND FILTERS
            ORDER BY c.start_ts DESC LIMIT ?6"
        )
    } else {
        // Materialize the scores once. Otherwise SQLite repeats every positional search
        // for the window order and the final conversation order.
        format!("WITH scores AS MATERIALIZED (
            SELECT p.session_id, p.seq, p.timestamp, prompts_fts.rank AS score, {TIER} AS tier
            FROM prompts_fts JOIN prompts p ON p.id=prompts_fts.rowid
            WHERE prompts_fts MATCH ?7
        ), best AS (
            SELECT *, row_number() OVER (
                PARTITION BY session_id ORDER BY tier, timestamp DESC, score, seq
            ) AS position FROM scores
        )
        SELECT {columns}, b.seq FROM best b JOIN conversations c ON c.session_id=b.session_id
        WHERE b.position=1 AND FILTERS ORDER BY b.tier, c.start_ts DESC, b.score, c.session_id LIMIT ?6")
    };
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
            best_seq: r.get(9)?,
        })
    })
}

pub fn hits(db: &Connection, q: &str, f: &Filters, limit: i64) -> Result<Vec<Hit>> {
    let columns =
        "p.prompt_text,p.timestamp,coalesce(p.project,''),coalesce(c.display_name,c.name),
        c.md_path,c.source,p.session_id,p.seq";
    let sql = if q.trim().is_empty() {
        format!("SELECT {columns} FROM prompts p JOIN conversations c ON p.session_id=c.session_id
        WHERE FILTERS AND NOT (trim(p.prompt_text) GLOB '/[a-z]*' AND trim(p.prompt_text) NOT LIKE '% %'
        AND instr(trim(p.prompt_text),char(10))=0)
        AND p.prompt_text NOT GLOB '[[]Image #[0-9]*[]]' AND length(trim(p.prompt_text))>0
        ORDER BY p.timestamp DESC LIMIT ?6")
    } else {
        format!(
            "SELECT {columns} FROM prompts_fts JOIN prompts p ON p.id=prompts_fts.rowid
            JOIN conversations c ON c.session_id=p.session_id WHERE prompts_fts MATCH ?7 AND FILTERS
            ORDER BY {TIER}, p.timestamp DESC, prompts_fts.rank, p.id LIMIT ?6"
        )
    };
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
