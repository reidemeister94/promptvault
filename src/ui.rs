use crate::{
    actions, output,
    search::{
        self,
        query::{self, Filters},
    },
    setting, sync,
};
use anyhow::{Context, Result, ensure};
use rusqlite::Connection;
use std::{
    env,
    io::{IsTerminal, Write},
    path::Path,
    process::{Command, Stdio},
};

const RELOAD: &str = r#""$PV_EXE" _fzf-reload -- {q}"#;
const WINDOW: &str = "down:40%:wrap:~3";

pub fn enabled(disabled: bool) -> bool {
    !disabled && std::io::stdout().is_terminal() && actions::available("fzf")
}
fn version() -> u32 {
    Command::new("fzf")
        .arg("--version")
        .output()
        .ok()
        .and_then(|output| {
            let s = String::from_utf8(output.stdout).ok()?;
            let mut v = s.split('.');
            Some(v.next()?.parse::<u32>().ok()? * 1000 + v.next()?.parse::<u32>().ok()?)
        })
        .unwrap_or(0)
}

fn projects(db: &Connection) -> Result<Vec<String>> {
    let mut stmt=db.prepare("SELECT DISTINCT project FROM conversations WHERE prompt_count>0 AND project!='' ORDER BY project")?;
    Ok(stmt.query_map([], |r| r.get(0))?.collect::<Result<_, _>>()?)
}

const SOURCES: [(&str, &str); 4] =
    [("", ""), ("cc", "claude-code"), ("cx", "codex"), ("ag", "antigravity")];
const DATES: [&str; 4] = ["", "today", "week", "month"];

#[derive(Default)]
struct View {
    prompts: bool,
    source: usize,
    date: usize,
    star: bool,
    project: usize,
}
impl View {
    fn current() -> Self {
        let text = env::var("FZF_PROMPT").unwrap_or_default();
        let mut view = Self { prompts: text.starts_with("prompt"), ..Self::default() };
        for part in text.split('[').skip(1).filter_map(|s| s.split_once(']').map(|x| x.0)) {
            if let Some(i) = SOURCES.iter().position(|s| s.0 == part) {
                view.source = i;
            } else if let Some(i) = DATES.iter().position(|&s| s == part) {
                view.date = i;
            } else if part == "★" {
                view.star = true;
            } else if let Some(n) = part.strip_prefix('#') {
                view.project = n.parse().unwrap_or_default();
            }
        }
        view
    }
    fn label(&self) -> String {
        let mut s = if self.prompts { "prompt" } else { "conv" }.to_owned();
        if self.project > 0 {
            s.push_str(&format!(" [#{}]", self.project));
        }
        for item in [SOURCES[self.source].0, DATES[self.date], if self.star { "★" } else { "" }] {
            if !item.is_empty() {
                s.push_str(&format!(" [{item}]"));
            }
        }
        s + "> "
    }
}

pub fn transform(db: &Connection, key: &str) -> Result<()> {
    let mut view = View::current();
    let names = if view.project > 0 || key == "project" { projects(db)? } else { vec![] };
    match key {
        "mode" => view.prompts = !view.prompts,
        "project" => view.project = (view.project + 1) % (names.len() + 1),
        "source" => view.source = (view.source + 1) % SOURCES.len(),
        "date" => view.date = (view.date + 1) % DATES.len(),
        "star" => view.star = !view.star,
        _ => anyhow::bail!("Unknown filter"),
    }
    let header = if view.project > 0 && view.project <= names.len() {
        // fzf parses the transform result as actions. Never embed shell metacharacters.
        search::project(&names[view.project - 1])
            .chars()
            .filter(|c| c.is_alphanumeric() || " ._-~".contains(*c))
            .collect()
    } else if view.prompts {
        "Prompts".to_owned()
    } else {
        "Conversations".to_owned()
    };
    println!(
        "change-prompt({})+change-header({header})+reload({})",
        view.label(),
        shell_template(RELOAD, cfg!(windows))
    );
    Ok(())
}
pub fn reload(db: &Connection, q: &str) -> Result<()> {
    let view = View::current();
    let mut f = Filters::default();
    if view.project > 0 {
        f.project = projects(db)?.get(view.project - 1).cloned();
        f.exact = true;
    }
    if view.source > 0 {
        f.source = Some(SOURCES[view.source].1.into());
    }
    if view.date > 0 {
        f.date_range = Some(DATES[view.date].into());
    }
    if view.star {
        f.tag = Some("bookmarked".into());
    }
    if view.prompts {
        print!("{}", search::prompt_lines(&query::hits(db, q, &f, 500)?, false)?);
    } else {
        print!(
            "{}",
            search::conversation_lines(&query::conversations(
                db,
                q,
                &f,
                if q.is_empty() { -1 } else { 500 }
            )?)?
        );
    }
    Ok(())
}
fn shell_template(text: &str, windows: bool) -> std::borrow::Cow<'_, str> {
    if windows {
        text.replace("$PV_EXE", "%PV_EXE%")
            .replace("$PV_EDITOR", "%PV_EDITOR%")
            .replace("$PROMPTVAULT_VAULT", "%PROMPTVAULT_VAULT%")
            .into()
    } else {
        text.into()
    }
}
fn bind(cmd: &mut Command, binding: &str) {
    cmd.arg("--bind").arg(shell_template(binding, cfg!(windows)).as_ref());
}
fn options(cmd: &mut Command, v: u32, count: usize, live: bool) {
    if v >= 33 {
        cmd.arg("--scheme=history");
    }
    if v >= 53 {
        cmd.arg("--highlight-line");
        if env::var_os("TMUX").is_some() {
            cmd.args(["--tmux", "center,80%,60%"]);
        }
    }
    if v >= 54 {
        cmd.arg("--ghost=Type to search prompts...");
    }
    if v >= 58 {
        cmd.args([
            "--border=none",
            "--input-border=rounded",
            "--preview-border=line",
            "--preview-label= Preview ",
        ])
        .arg(format!("--input-label= {count} conversations "));
    } else {
        cmd.arg("--border=rounded");
    }
    if v >= 60 {
        bind(cmd, "ctrl-x:exclude");
    }
    if v >= 62 {
        cmd.arg(concat!(
            "--color=bg:-1,fg:#cdd6f4,fg+:#cdd6f4,bg+:#45475a,",
            "hl:#cba6f7,hl+:#fab387:bold,info:#6c7086,prompt:#b4befe,pointer:#b4befe,",
            "marker:#a6e3a1,header:#a6adc8:italic,border:#585b70,separator:#585b70,",
            "gutter:-1,scrollbar:#585b70,preview-border:#585b70,label:#a6adc8,",
            "preview-label:#a6adc8,query:#cdd6f4,alt-bg:#313244"
        ));
    } else {
        cmd.arg("--color=header:italic:dim,prompt:cyan,pointer:cyan,marker:green");
    }
    if v >= 63 {
        let filters = if live {
            "^t mode · ^p proj · ^d date · ^s src · ^b ★fav · ^g show★\n"
        } else {
            ""
        };
        cmd.arg(format!(
            "--footer={filters}^o open · ^y copy · ^e export · ^x excl · ^/ prev · esc"
        ));
    }
}
fn bindings(cmd: &mut Command, v: u32, live: bool) {
    let file = r#"--vault="$PROMPTVAULT_VAULT" --file={1} --query={q} --seq={4}"#;
    let open = format!(r#""$PV_EXE" _fzf-open --editor="$PV_EDITOR" {file}"#);
    let native_scroll = v >= 46 && !cfg!(windows);
    let inline = if !native_scroll { " --inline-scroll" } else { "" };
    let preview = format!(r#""$PV_EXE" _fzf-preview {file}{inline}"#);
    cmd.arg("--preview").arg(shell_template(&preview, cfg!(windows)).as_ref());
    bind(cmd, &format!("enter:execute({open})"));
    if v >= 38 && !cfg!(windows) {
        bind(cmd, &format!("ctrl-o:become({open})"));
    }
    bind(cmd, "tab:toggle,btab:toggle");
    bind(cmd, "shift-up:preview-up,shift-down:preview-down");
    if actions::clipboard().is_some() {
        bind(
            cmd,
            r#"ctrl-y:execute-silent("$PV_EXE" _fzf-action --action copy --view auto --items-file {+f})+bell"#,
        );
    }
    bind(
        cmd,
        r#"ctrl-e:execute("$PV_EXE" _fzf-action --action export --view auto --items-file {+f})"#,
    );
    if native_scroll {
        let scroll = format!(
            r#"if [ "${{FZF_PREVIEW_LINES:-0}}" -gt 0 ]; then line=1; if [ -n {qquery} ] || [ -n {{4}} ]; then line=$("$PV_EXE" _fzf-preview-offset {file}); fi; echo "change-preview-window({WINDOW}:+${{line:-1}})"; fi"#,
            qquery = "{q}"
        );
        bind(cmd, &format!("focus,result:transform:{scroll}"));
        bind(cmd, &format!("ctrl-/:toggle-preview+transform:{scroll}"));
    } else {
        bind(cmd, "ctrl-/:toggle-preview");
    }
    if live {
        cmd.arg("--disabled");
        bind(cmd, &format!("change:reload({RELOAD})"));
        if v >= 46 {
            for (key, action) in
                [("t", "mode"), ("p", "project"), ("s", "source"), ("d", "date"), ("g", "star")]
            {
                bind(cmd, &format!(r#"ctrl-{key}:transform:"$PV_EXE" _fzf-transform {action}"#));
            }
            bind(
                cmd,
                &format!(
                    r#"ctrl-b:execute-silent("$PV_EXE" _fzf-tag --toggle --session-id={{3}} --tag bookmarked)+reload({RELOAD})"#
                ),
            );
        }
    }
}

fn feed(cmd: &mut Command, lines: String) -> Result<Option<String>> {
    let mut child = cmd.stdin(Stdio::piped()).stdout(Stdio::piped()).spawn()?;
    let result = child.stdin.take().context("No fzf stdin")?.write_all(lines.as_bytes());
    let output = child.wait_with_output()?;
    if matches!(output.status.code(), Some(1 | 130)) {
        return Ok(None);
    }
    ensure!(output.status.success(), "fzf exited with {}", output.status);
    if let Err(e) = result
        && e.kind() != std::io::ErrorKind::BrokenPipe
    {
        return Err(e.into());
    }
    Ok(Some(String::from_utf8(output.stdout)?))
}
pub fn browse(
    db: &Connection,
    path: &Path,
    mode: &str,
    q: &str,
    filters: &Filters,
    limit: i64,
) -> Result<()> {
    let rows = query::conversations(db, q, filters, limit)?;
    if rows.is_empty() {
        if q.is_empty() {
            println!("No conversations found.");
        } else {
            println!("No conversations found for '{q}'");
        }
        return Ok(());
    }
    let live = mode == "conv";
    let out = output()?;
    sync::private_dir(&out)?;
    let v = version();
    let mut cmd = Command::new("fzf");
    // The preview scroll action uses POSIX syntax even when the user's shell is fish.
    #[cfg(unix)]
    cmd.env("SHELL", "/bin/sh");
    #[cfg(windows)]
    cmd.env_remove("SHELL");
    cmd.env("PV_EXE", env::current_exe()?)
        .env("PROMPTVAULT_DB", path)
        .env("PV_EDITOR", env::var_os("EDITOR").unwrap_or_else(|| "less".into()))
        .env("PROMPTVAULT_VAULT", setting("VAULT", out.join("vault")))
        .args([
            "--ansi",
            "--delimiter=\t",
            "--with-nth=2",
            "--multi",
            "--no-sort",
            "--no-mouse",
            "--height=90%",
            "--layout=reverse",
        ])
        .arg(format!("--prompt={mode}> "))
        .arg(format!("--preview-window={WINDOW}"))
        .arg(format!("--header={} conversations", rows.len()))
        .arg("--history")
        .arg(out.join(".search_history"))
        .arg(format!("--query={q}"));
    options(&mut cmd, v, rows.len(), live);
    bindings(&mut cmd, v, live);
    feed(&mut cmd, search::conversation_lines(&rows)?)?;
    Ok(())
}

pub fn stats(db: &Connection, path: &Path) -> Result<()> {
    let mut stmt=db.prepare("SELECT project,count(*),sum(prompt_count),min(start_ts),max(end_ts) FROM conversations WHERE prompt_count>0 GROUP BY project ORDER BY count(*) DESC")?;
    let mut rows = stmt.query([])?;
    let mut lines = String::new();
    let mut names = Vec::new();
    while let Some(row) = rows.next()? {
        let name: String = row.get(0)?;
        lines.push_str(&format!(
            "{}\t{}  {} convs | {} prompts | {} — {}\n",
            names.len(),
            search::project(&name),
            row.get::<_, i64>(1)?,
            row.get::<_, i64>(2)?,
            crate::date(row.get(3)?)?.strftime("%m-%d %R"),
            crate::date(row.get(4)?)?.strftime("%m-%d %R")
        ));
        names.push(name);
    }
    if names.is_empty() {
        return search::stats(db);
    }
    let mut cmd = Command::new("fzf");
    cmd.args([
        "--prompt=stats> ",
        "--delimiter=\t",
        "--with-nth=2",
        "--layout=reverse",
        "--height=90%",
        "--header=Projects · select to browse conversations",
    ]);
    if let Some(selected) = feed(&mut cmd, lines)?
        && let Some(i) = selected.split('\t').next().and_then(|s| s.parse::<usize>().ok())
        && let Some(name) = names.get(i)
    {
        let f = Filters { project: Some(name.clone()), exact: true, ..Filters::default() };
        browse(db, path, "list", "", &f, -1)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn native_shell_expands_only_configured_paths() {
        let template = r#""$PV_EXE" _fzf-preview --vault="$PROMPTVAULT_VAULT" --query={q}"#;
        assert_eq!(shell_template(template, false), template);
        assert_eq!(
            shell_template(template, true),
            r#""%PV_EXE%" _fzf-preview --vault="%PROMPTVAULT_VAULT%" --query={q}"#
        );
    }
    #[test]
    fn older_versions_do_not_get_new_fzf_options() {
        for v in [32, 33, 38, 45, 46, 53, 54, 58, 60, 62, 63, 76] {
            let mut cmd = Command::new("fzf");
            options(&mut cmd, v, 10, true);
            bindings(&mut cmd, v, true);
            for (flag, min) in [
                ("--scheme", 33),
                ("ctrl-t:", 46),
                ("--ghost=", 54),
                ("--input-border", 58),
                ("ctrl-x:", 60),
                ("--footer", 63),
            ] {
                assert_eq!(
                    cmd.get_args().any(|a| a.to_string_lossy().starts_with(flag)),
                    v >= min,
                    "{flag} on {v}"
                );
            }
        }
    }
}
