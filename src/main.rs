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

mod actions;
mod preview;
mod search;
mod ui;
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
    #[command(hide = true, name = "_fzf-transform")]
    Transform { key: String },
    #[command(hide = true, name = "_fzf-reload")]
    Reload {
        #[arg(default_value = "")]
        query: String,
    },
    /// Record a Claude Code UserPromptSubmit event from stdin.
    Hook,
    /// Print the shell widget for Alt-P.
    ShellInit {
        #[arg(value_parser=["zsh","bash"])]
        shell: String,
    },
    #[command(hide = true, name = "_fzf-action")]
    Selection(actions::Selection),
    #[command(hide = true, name = "_fzf-preview")]
    Preview(preview::Preview),
    #[command(hide = true, name = "_fzf-preview-offset")]
    Offset(preview::Preview),
    #[command(hide = true, name = "_fzf-open")]
    Open(preview::Preview),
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
    // UserPromptSubmit must never interrupt the caller, even on an invalid event.
    if matches!(cli.command, Some(Action::Hook)) {
        let _ = actions::capture();
        return Ok(());
    }
    if let Some(Action::ShellInit { shell }) = &cli.command {
        println!(
            "{}",
            if shell == "zsh" {
                include_str!("../shell/pv-widget.zsh")
            } else {
                include_str!("../shell/pv-widget.bash")
            }
        );
        return Ok(());
    }
    let out = output()?;
    let path = cli.db.unwrap_or_else(|| setting("DB", out.join("prompts.db")));
    let all = Filters::default();
    let db = || database(&path);
    let interactive = || ui::enabled(cli.no_fzf);
    let public = || {
        if path == out.join("prompts.db") {
            sync::refresh(&out)?;
        }
        db()
    };
    match cli.command {
        Some(Action::Hook | Action::ShellInit { .. }) => unreachable!(),
        Some(Action::Sync) => sync::run(&out, false)?,
        Some(Action::Selection(args)) => {
            actions::selected(args, &path, &setting("VAULT", out.join("vault")))?
        }
        Some(Action::Preview(p)) => preview::run(p, preview::Mode::Render)?,
        Some(Action::Offset(p)) => preview::run(p, preview::Mode::Offset)?,
        Some(Action::Open(p)) => preview::run(p, preview::Mode::Open)?,
        Some(Action::Tag(t)) => search::tags::run(&path, Some(t))?,
        Some(Action::Tags) => search::tags::run(&path, None)?,
        Some(Action::Transform { key }) => ui::transform(&db()?, &key)?,
        Some(Action::Reload { query }) => ui::reload(&db()?, &query)?,
        Some(Action::Lines(l)) => print!(
            "{}",
            search::conversation_lines(&query::conversations(
                &db()?,
                &l.query,
                &l.filters,
                if l.query.is_empty() { -1 } else { 500 }
            )?)?
        ),
        Some(Action::Prompts(l)) => print!(
            "{}",
            search::prompt_lines(&query::hits(&db()?, &l.query, &l.filters, 500)?, false)?
        ),
        Some(Action::Widget) => {
            print!("{}", search::prompt_lines(&query::hits(&db()?, "", &all, 200)?, true)?)
        }
        Some(Action::Search { query: q, limit }) => {
            let conn = public()?;
            if interactive() {
                ui::browse(&conn, &path, "conv", &q, &all, if q.is_empty() { -1 } else { 500 })?;
            } else if q.is_empty() {
                println!("Provide a search query or install fzf for interactive mode.");
            } else {
                search::plain(&query::hits(&conn, &q, &all, limit)?, &q)?;
            }
        }
        None if interactive() => ui::browse(&public()?, &path, "conv", "", &all, -1)?,
        None => search::plain(&query::hits(&public()?, "", &all, 15)?, "")?,
        Some(Action::Recent { count }) if interactive() => {
            ui::browse(&public()?, &path, "recent", "", &all, count)?
        }
        Some(Action::Recent { count }) => {
            search::plain(&query::hits(&public()?, "", &all, count)?, "")?
        }
        Some(Action::List { filters, limit }) if interactive() => {
            ui::browse(&public()?, &path, "list", "", &filters, limit)?
        }
        Some(Action::List { filters, limit }) => {
            search::list(&query::conversations(&public()?, "", &filters, limit)?)?
        }
        Some(Action::Stats) if interactive() => ui::stats(&public()?, &path)?,
        Some(Action::Stats) => search::stats(&public()?)?,
        Some(Action::Export { query: q, format, output }) => {
            let rows = if q.trim().is_empty() {
                Vec::new()
            } else {
                query::hits(&public()?, &q, &all, 1000)?
            };
            search::export(&rows, &q, &format, output.as_deref())?;
        }
    }
    Ok(())
}
