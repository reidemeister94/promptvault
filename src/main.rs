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
fn main() -> Result<()> {
    anyhow::ensure!(env::args_os().nth(1).is_some_and(|s| s == "sync"), "Usage: promptvault sync");
    sync::run(&output()?, false)
}
fn reader(path: &Path) -> Result<rusqlite::Connection> {
    rusqlite::Connection::open_with_flags(path, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)
        .with_context(|| format!("Cannot read {}", path.display()))
}
