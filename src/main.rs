use anyhow::{Context, Result};
use std::{
    env,
    path::{Path, PathBuf},
};

macro_rules! pattern {
    ($s:literal) => {{
        static RE: std::sync::LazyLock<regex::Regex> =
            std::sync::LazyLock::new(|| $crate::compile_pattern($s));
        &*RE
    }};
}
#[expect(clippy::expect_used, reason = "Literal patterns are checked by contract tests")]
fn compile_pattern(s: &'static str) -> regex::Regex {
    regex::Regex::new(s).expect("Invalid built-in pattern")
}
mod sync;

fn setting(key: &str, default: PathBuf) -> PathBuf {
    env::var_os(format!("PROMPTVAULT_{key}")).map(PathBuf::from).unwrap_or(default)
}
fn home() -> Result<PathBuf> {
    env::home_dir().context("Home directory unavailable")
}
fn output() -> Result<PathBuf> {
    Ok(setting("OUTPUT", home()?.join(".claude/prompt-library")))
}
fn truncate(text: &str, n: usize) -> String {
    match text.char_indices().nth(n) {
        Some((i, _)) => format!("{}...", &text[..i]),
        None => text.to_owned(),
    }
}
fn date(ts: i64) -> Result<jiff::Timestamp> {
    jiff::Timestamp::from_millisecond(ts).context("Timestamp outside supported range")
}
fn basename(path: &str) -> &str {
    Path::new(path).file_name().and_then(|p| p.to_str()).unwrap_or("~")
}
fn reader(path: &Path) -> Result<rusqlite::Connection> {
    rusqlite::Connection::open_with_flags(path, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)
        .with_context(|| format!("Cannot read {}", path.display()))
}

mod search;
use clap::{Parser, Subcommand};
use search::query::{self, Filters};

#[derive(Parser)]
#[command(version, about)]
struct Cli {
    /// Override the search database.
    #[arg(long, global = true)]
    db: Option<PathBuf>,
    /// Print plain results even on a terminal.
    #[arg(long, global = true)]
    no_fzf: bool,
    #[command(subcommand)]
    command: Option<Action>,
}
#[derive(clap::Args)]
struct Lines {
    #[command(flatten)]
    filters: Filters,
    #[arg(default_value = "")]
    query: String,
}
#[derive(Subcommand)]
enum Action {
    #[command(hide = true, name = "_fzf-tag")]
    Tag(search::tags::Tag),
    #[command(hide = true, name = "_fzf-tags")]
    Tags,
    /// Rebuild the Markdown vault and full-text index.
    Sync,
    /// Search across all prompts.
    Search {
        #[arg(default_value = "")]
        query: String,
        #[arg(short = 'n', long, default_value_t = 20)]
        limit: i64,
    },
    /// Show recent prompts.
    Recent {
        #[arg(default_value_t = 10)]
        count: i64,
    },
    /// Browse conversations by UTC date or project.
    List {
        #[command(flatten)]
        filters: Filters,
        #[arg(short='n',long,default_value_t=-1)]
        limit: i64,
    },
    /// Show vault statistics.
    Stats,
    /// Export up to 1000 matching prompts.
    Export {
        #[arg(long)]
        query: String,
        #[arg(long,value_parser=["md","csv","json"],default_value="md")]
        format: String,
        #[arg(long)]
        output: Option<PathBuf>,
    },
    #[command(hide = true, name = "_fzf-lines")]
    Lines(Lines),
    #[command(hide = true, name = "_fzf-prompt-lines")]
    Prompts(Lines),
    #[command(hide = true, name = "_fzf-widget-lines")]
    Widget,
}

fn database(path: &Path) -> Result<rusqlite::Connection> {
    anyhow::ensure!(
        path.is_file(),
        "database not found at {}\nRun 'promptvault-sync' first to build the database.",
        path.display()
    );
    let db = reader(path)?;
    let tags = path.with_file_name("tags.db");
    if tags.is_file() {
        db.execute("ATTACH DATABASE ? AS favorites", [tags.to_str().context("Invalid tag path")?])?;
    } else {
        db.execute_batch("CREATE TEMP VIEW tags AS SELECT '' AS session_id, '' AS tag WHERE 0")?;
    }
    Ok(db)
}

fn main() -> Result<()> {
    let cli = Cli::parse();
    let out = output()?;
    let path = cli.db.unwrap_or_else(|| setting("DB", out.join("prompts.db")));
    if matches!(cli.command, Some(Action::Sync)) {
        return sync::run(&out, false);
    }
    match cli.command {
        Some(Action::Tag(t)) => return search::tags::run(&path, Some(t)),
        Some(Action::Tags) => return search::tags::run(&path, None),
        Some(Action::Lines(_) | Action::Prompts(_) | Action::Widget) => {}
        _ if path == out.join("prompts.db") => sync::refresh(&out)?,
        _ => {}
    }
    let db = database(&path)?;
    let all = Filters::default();
    match cli.command.unwrap_or(Action::Recent { count: 15 }) {
        Action::Tag(_) | Action::Tags | Action::Sync => unreachable!(),
        Action::Search { query: q, limit } => {
            if q.is_empty() {
                println!("Provide a search query or install fzf for interactive mode.");
            } else {
                search::plain(&query::hits(&db, &q, &all, limit)?, &q)?;
            }
        }
        Action::Recent { count } => search::plain(&query::hits(&db, "", &all, count)?, "")?,
        Action::List { filters, limit } => {
            search::list(&query::conversations(&db, "", &filters, limit)?)?
        }
        Action::Stats => search::stats(&db)?,
        Action::Export { query: q, format, output } => {
            let rows =
                if q.trim().is_empty() { Vec::new() } else { query::hits(&db, &q, &all, 1000)? };
            search::export(&rows, &q, &format, output.as_deref())?;
        }
        Action::Lines(l) => print!(
            "{}",
            search::conversation_lines(&query::conversations(
                &db,
                &l.query,
                &l.filters,
                if l.query.is_empty() { -1 } else { 500 }
            )?)?
        ),
        Action::Prompts(l) => print!(
            "{}",
            search::prompt_lines(&query::hits(&db, &l.query, &l.filters, 500)?, false)?
        ),
        Action::Widget => {
            print!("{}", search::prompt_lines(&query::hits(&db, "", &all, 200)?, true)?)
        }
    }
    Ok(())
}
