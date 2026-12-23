use crate::search::{
    B, R,
    query::{clean_query, synonyms},
};
use anyhow::{Context, Result, ensure};
use regex::Regex;
use std::{
    fs,
    io::Write,
    ops::Range,
    path::{Path, PathBuf},
    process::{Command, Stdio},
};

const PEACH: &str = "\x1b[38;2;250;179;135m";
const MARK: &str = "\x1b[1;30;48;2;250;179;135m";

#[derive(clap::Args)]
pub struct Preview {
    #[arg(long)]
    vault: PathBuf,
    #[arg(long, default_value = "")]
    file: String,
    #[arg(long, default_value = "")]
    query: String,
    #[arg(long, default_value = "")]
    seq: String,
    #[arg(long)]
    inline_scroll: bool,
    #[arg(long, default_value = "less")]
    editor: String,
}
pub enum Mode {
    Render,
    Offset,
    Open,
}

struct Term {
    re: Regex,
    boundary: bool,
    prefix: bool,
}
impl Term {
    fn new(word: &str, prefix: bool) -> Result<Self> {
        Ok(Self {
            re: Regex::new(&format!("(?i){}", regex::escape(word)))?,
            prefix,
            boundary: true,
        })
    }
    fn matches<'a>(&'a self, line: &'a str) -> impl Iterator<Item = Range<usize>> + 'a {
        self.re
            .find_iter(line)
            .filter(|m| {
                !self.boundary
                    || (!line[..m.start()].ends_with(char::is_alphanumeric)
                        && (self.prefix || !line[m.end()..].starts_with(char::is_alphanumeric)))
            })
            .map(|m| m.range())
    }
    fn found(&self, text: &str) -> bool {
        self.matches(text).next().is_some()
    }

    fn phrase(query: &str) -> Result<Option<Self>> {
        let words: Vec<_> = clean_query(query)
            .split(|c: char| !c.is_alphanumeric())
            .filter(|s| !s.is_empty())
            .map(regex::escape)
            .collect();
        if words.len() < 2 {
            return Ok(None);
        }
        Ok(Some(Self {
            re: Regex::new(&format!("(?i){}", words.join(r"[\W_]+")))?,
            boundary: true,
            prefix: true,
        }))
    }
}
#[derive(Default)]
struct Matches {
    groups: Vec<Vec<Term>>,
    phrases: Vec<Term>,
    words: Vec<String>,
    numbers: Vec<usize>,
    offset: usize,
    line: usize,
}
impl Matches {
    fn terms(&mut self, query: &str, body: &str) -> Result<()> {
        let clean = clean_query(query);
        for phrase in clean.split_whitespace().filter(|s| s.contains('-')) {
            self.phrases.push(Term::new(phrase, true)?);
        }
        let split = clean.replace('-', " ");
        let mut words = split.split_whitespace().peekable();
        while let Some(word) = words.next() {
            let prefix = words.peek().is_none();
            let mut term = Term::new(word, prefix)?;
            let mut group = Vec::new();
            if !term.found(body) {
                for syn in synonyms(word) {
                    let alt = Term::new(syn, prefix)?;
                    if alt.found(body) {
                        group.push(alt);
                        self.words.push((*syn).into());
                    }
                }
                term.boundary = false;
            }
            if group.is_empty() && term.found(body) {
                self.words.push(word.into());
                group.push(term);
            }
            if !group.is_empty() {
                self.groups.push(group);
            }
        }
        Ok(())
    }
    fn locate(lines: &[&str], base: usize, q: &str, seq: Option<usize>) -> Result<Self> {
        let mut result = Self { line: 1, offset: 1, ..Self::default() };
        if q.is_empty() && seq.is_none() {
            return Ok(result);
        }
        if !q.is_empty() {
            result.terms(q, &lines.join("\n"))?;
        }
        let mut starts: Vec<_> = lines
            .iter()
            .enumerate()
            .filter_map(|(i, l)| heading(l).map(|n| (i, Some(n))))
            .collect();
        if starts.is_empty() && !lines.is_empty() {
            starts.push((0, None));
        }
        let phrase = Term::phrase(q)?;
        let mut best = 0;
        for (i, &(start, num)) in starts.iter().enumerate() {
            let end = starts.get(i + 1).map_or(lines.len(), |s| s.0);
            let mut seen = vec![false; result.groups.len()];
            let mut line = start;
            let mut score = (None, 0);
            for (j, text) in
                lines.iter().enumerate().take(end).skip(start + usize::from(num.is_some()))
            {
                let mut hits = 0;
                for (idx, group) in result.groups.iter().enumerate() {
                    if group.iter().any(|t| t.found(text)) {
                        seen[idx] = true;
                        hits += 1;
                    }
                }
                // A whole phrase beats a prefix, which beats separate terms on the same line.
                let complete = phrase.as_ref().and_then(|term| {
                    term.matches(text)
                        .map(|r| !text[r.end..].starts_with(char::is_alphanumeric))
                        .max()
                });
                let quality = (complete, hits);
                if quality > score {
                    line = j;
                    score = quality;
                }
            }
            let count = seen.iter().filter(|v| **v).count();
            if count > 0
                && let Some(n) = num
            {
                result.numbers.push(n);
            }
            let selected = num.is_some() && num == seq;
            if selected || count > best {
                best = if selected { usize::MAX } else { count };
                result.line = base + line;
                result.offset = 4 + if line - start <= 5 { start } else { line - 2 };
            }
        }
        Ok(result)
    }

    fn highlight(&self, line: &str) -> String {
        if self.groups.is_empty() {
            return line.to_owned();
        }
        let sgr = pattern!(r"\x1b\[[0-9;]*m");
        let plain = sgr.replace_all(line, "");
        let mut ranges: Vec<_> = self
            .phrases
            .iter()
            .chain(self.groups.iter().flatten())
            .flat_map(|t| t.matches(&plain))
            .collect();
        if ranges.is_empty() {
            return line.to_owned();
        }
        ranges.sort_by_key(|r| (r.start, std::cmp::Reverse(r.end)));
        let mut ranges = ranges.into_iter().peekable();
        let mut out = String::new();
        let mut style = "";
        let mut pos = 0;
        let mut marked = false;
        let mut tokens = sgr.find_iter(line).peekable();
        let mut i = 0;
        // Byte offsets refer to visible UTF-8. Bat can change style inside a matched word.
        while i < line.len() {
            if let Some(token) = tokens.next_if(|m| m.start() == i) {
                style = match token.as_str() {
                    "\x1b[0m" | "\x1b[m" => "",
                    s => s,
                };
                if !marked {
                    out.push_str(token.as_str());
                }
                i = token.end();
                continue;
            }
            while ranges.next_if(|r| r.end <= pos).is_some() {}
            if !marked && ranges.peek().is_some_and(|r| r.contains(&pos)) {
                out.push_str(MARK);
                marked = true;
            }
            let Some(ch) = line[i..].chars().next() else { break };
            out.push(ch);
            pos += ch.len_utf8();
            i += ch.len_utf8();
            if marked && ranges.peek().is_some_and(|r| r.end == pos) {
                out.push_str(R);
                out.push_str(style);
                marked = false;
            }
        }
        out
    }

    fn badge(&self) -> String {
        let n = self.numbers.len();
        if n == 0 {
            return String::new();
        }
        let label = if n == 1 { "match" } else { "matches" };
        let shown =
            self.numbers.iter().take(5).map(|n| format!("#{n}")).collect::<Vec<_>>().join(", ");
        let extra = if n > 5 { format!(" +{}", n - 5) } else { String::new() };
        format!("{PEACH}{B}{n} {label} ({shown}{extra}){R}")
    }
}

fn heading(line: &str) -> Option<usize> {
    line.strip_prefix("## Prompt ")?.split_whitespace().next()?.parse().ok()
}
fn bat(lines: &[&str]) -> Option<String> {
    if lines.is_empty() {
        return None;
    }
    let mut child = Command::new("bat")
        .args([
            "--paging=never",
            "--wrap=never",
            "--style=plain",
            "--color=always",
            "--language=markdown",
        ])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .ok()?;
    let mut stdin = child.stdin.take()?;
    // Drain stdout while writing so a long conversation cannot fill both pipes.
    let output = std::thread::scope(|scope| {
        scope.spawn(move || stdin.write_all((lines.join("\n") + "\n").as_bytes()));
        child.wait_with_output()
    })
    .ok()?;
    let text = String::from_utf8(output.stdout).ok()?;
    (output.status.success() && text.lines().count() == lines.len()).then_some(text)
}

pub fn vault_file(vault: &Path, file: &str) -> Result<PathBuf> {
    let path = Path::new(file);
    ensure!(
        path.components().all(|c| matches!(c, std::path::Component::Normal(_))),
        "Invalid vault path"
    );
    let full = vault.join(path);
    if full.exists() {
        ensure!(full.canonicalize()?.starts_with(vault.canonicalize()?), "File outside vault");
    }
    Ok(full)
}
pub fn run(args: Preview, mode: Mode) -> Result<()> {
    let path = vault_file(&args.vault, &args.file)?;
    if !path.is_file() {
        match mode {
            Mode::Render => println!("File not found"),
            Mode::Offset => println!("1"),
            Mode::Open => {}
        }
        return Ok(());
    }
    let bytes = fs::read(&path)?;
    let text = String::from_utf8_lossy(&bytes);
    let lines: Vec<_> = text.lines().collect();
    let mut start = 0;
    let mut yaml = lines.first().is_some_and(|s| s.trim() == "---");
    let mut title = "";
    let mut meta = Vec::new();
    for (i, &line) in lines.iter().enumerate() {
        if yaml {
            if i > 0 && line.trim() == "---" {
                yaml = false;
            }
            continue;
        }
        if heading(line).is_some() {
            start = i;
            break;
        }
        if line.starts_with("# ") {
            title = line;
        }
        if line.starts_with("**") && meta.len() < 3 {
            meta.push(line);
        }
        if line.trim() == "---" {
            start = i + 1;
        }
    }
    let body = &lines[start..];
    let m = Matches::locate(body, start + 1, &args.query, args.seq.parse().ok())?;
    match mode {
        Mode::Offset => println!("{}", m.offset),
        Mode::Open => return open(&args.editor, &path, &m),
        Mode::Render => {
            let badge = m.badge();
            let sep = if !badge.is_empty() && !meta.is_empty() { " · " } else { "" };
            println!("{title}\n{badge}{sep}{}\n---", meta.join(" "));
            let rendered = bat(body);
            let skip = if args.inline_scroll { m.offset.saturating_sub(4) } else { 0 };
            if let Some(text) = rendered {
                for line in text.lines().skip(skip) {
                    println!("{}", m.highlight(line));
                }
            } else {
                for line in body.iter().skip(skip) {
                    let s = m.highlight(line);
                    if heading(line).is_some() {
                        println!("{PEACH}{B}{s}{R}");
                    } else {
                        println!("{s}");
                    }
                }
            }
        }
    }
    Ok(())
}
fn open(editor: &str, path: &Path, m: &Matches) -> Result<()> {
    let parts = shlex::split(if editor.trim().is_empty() { "less" } else { editor })
        .context("Invalid editor command")?;
    let prog = parts.first().context("Missing editor")?;
    let mut cmd = Command::new(prog);
    cmd.args(&parts[1..]);
    let line = m.line;
    let mut file = path.as_os_str().to_owned();
    if line > 1 || !m.words.is_empty() {
        let ere = m
            .words
            .iter()
            .map(|w| regex::escape(w).replace('/', r"\/"))
            .collect::<Vec<_>>()
            .join("|");
        match crate::basename(prog) {
            "less" if !ere.is_empty() => {
                cmd.args(["-I", "-j", "4", &format!("+/({ere})\n{line}g")]);
            }
            "less" => {
                cmd.args(["-j", "4", &format!("+{line}g")]);
            }
            "vim" | "vi" | "nvim" => {
                cmd.arg(format!("+{line}"));
                if !ere.is_empty() {
                    cmd.arg("-c").arg(format!(
                        "set hlsearch ic | let @/='\\v({})'",
                        ere.replace('\'', "''")
                    ));
                }
            }
            "nano" | "emacs" | "micro" => {
                cmd.arg(format!("+{line}"));
            }
            "code" | "cursor" | "subl" => {
                cmd.arg("-g");
                file.push(format!(":{line}"));
            }
            _ => {}
        }
    }
    cmd.arg(file);
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        Err(cmd.exec().into())
    }
    #[cfg(not(unix))]
    {
        ensure!(cmd.status()?.success(), "Editor failed");
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn ansi_changes_inside_a_match_restore_the_last_style() {
        let m = Matches::locate(&["## Prompt 1", "café"], 1, "café", None).unwrap();
        assert_eq!(
            m.highlight("\x1b[31mca\x1b[32mfé!\x1b[0m"),
            format!("\x1b[31m{MARK}café{R}\x1b[32m!{R}")
        );
        let m = Matches::locate(&["31"], 1, "31", None).unwrap();
        assert_eq!(m.highlight("\x1b[31mabc"), "\x1b[31mabc");
    }
    #[test]
    fn preview_prefers_the_complete_phrase_within_the_selected_prompt() {
        let lines = [
            "## Prompt 1",
            "sia quindi ma",
            "ma quindi siamo pronti",
            "one",
            "two",
            "three",
            "Ma, quindi sia chiaro",
        ];
        let m = Matches::locate(&lines, 21, "ma quindi sia", Some(1)).unwrap();
        assert_eq!((m.offset, m.line), (8, 27));
    }

    #[test]
    fn long_match_keeps_two_lines_of_context() {
        let m = Matches::locate(
            &["## Prompt 1", "a", "b", "c", "d", "e", "f", "token"],
            21,
            "token",
            None,
        )
        .unwrap();
        assert_eq!((m.offset, m.line), (9, 28));
    }
}
