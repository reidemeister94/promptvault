use crate::{home, preview::vault_file, reader, setting, sync::private_dir};
use anyhow::{Context, Result, ensure};
use std::{
    env, fs,
    io::{self, Write},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    time::{Duration, Instant},
};

pub fn capture() -> Result<()> {
    use serde_json::{Value, json};
    let data: Value = serde_json::from_reader(io::stdin().lock())?;
    ensure!(data.is_object(), "Expected an event");
    let path = setting("CAPTURE_LOG", home()?.join(".claude/prompt-library/capture.jsonl"));
    if let Some(dir) = path.parent() {
        private_dir(dir)?;
    }
    let mut entry = json!({"timestamp":jiff::Timestamp::now().as_millisecond()});
    for key in ["prompt", "session_id", "cwd"] {
        entry[key] = data.get(key).cloned().unwrap_or(json!(""));
    }
    let mut buf = serde_json::to_vec(&entry)?;
    buf.push(b'\n');
    let mut options = fs::OpenOptions::new();
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    options.create(true).append(true).open(path)?.write_all(&buf)?;
    Ok(())
}

pub fn available(prog: &str) -> bool {
    env::var_os("PATH").is_some_and(|paths| {
        env::split_paths(&paths).any(|p| {
            let file = p.join(format!("{prog}{}", env::consts::EXE_SUFFIX));
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                file.metadata().is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
            }
            #[cfg(not(unix))]
            {
                file.is_file()
            }
        })
    })
}
pub fn clipboard() -> Option<&'static [&'static str]> {
    if available("pbcopy") {
        Some(&["pbcopy"])
    } else if env::var_os("WAYLAND_DISPLAY").is_some() && available("wl-copy") {
        Some(&["wl-copy"])
    } else if available("xclip") {
        Some(&["xclip", "-selection", "clipboard"])
    } else if available("xsel") {
        Some(&["xsel", "--clipboard", "--input"])
    } else if cfg!(windows) && available("clip") {
        Some(&["clip"])
    } else {
        None
    }
}

#[derive(clap::Args)]
pub struct Selection {
    #[arg(long,value_parser=["copy","export"])]
    action: String,
    #[arg(long,value_parser=["conv","prompt","auto"])]
    view: String,
    #[arg(long)]
    items_file: PathBuf,
}
pub fn selected(args: Selection, path: &Path, vault: &Path) -> Result<()> {
    if !args.items_file.is_file() {
        return Ok(());
    }
    let items = fs::read_to_string(args.items_file)?;
    let mut db = None;
    let mut parts = Vec::new();
    let mut prompts = false;
    for line in items.lines() {
        let fields: Vec<_> = line.split('\t').collect();
        prompts = args.view == "prompt" || (args.view == "auto" && fields.len() >= 4);
        if prompts {
            if let [_, _, id, seq, ..] = fields.as_slice() {
                if db.is_none() {
                    db = Some(reader(path)?);
                }
                let text: String = db.as_ref().context("Missing database")?.query_row(
                    "SELECT prompt_text FROM prompts WHERE session_id=? AND seq=?",
                    rusqlite::params![id, seq.parse::<i64>()?],
                    |r| r.get(0),
                )?;
                parts.push(text);
            } else if let Some(s) = fields.get(1) {
                parts.push(s.trim().to_owned());
            }
        } else {
            let file = vault_file(vault, fields[0])?;
            if file.is_file() {
                parts.push(fs::read_to_string(file)?);
            }
        }
    }
    let text = parts.join(if prompts { "\n\n" } else { "\n---\n\n" });
    if text.is_empty() {
        return Ok(());
    }
    if args.action == "copy" {
        let clip = clipboard().context("No clipboard tool found")?;
        let mut child = Command::new(clip[0]).args(&clip[1..]).stdin(Stdio::piped()).spawn()?;
        let result =
            child.stdin.take().context("Clipboard unavailable")?.write_all(text.as_bytes());
        ensure!(child.wait()?.success(), "Clipboard failed");
        result?;
    } else {
        save(&text, parts.len())?;
    }
    Ok(())
}

fn save(content: &str, count: usize) -> Result<()> {
    let name = "promptvault-export.md";
    let title = format!("Export {count} conversation(s)");
    let mut dialog = if cfg!(target_os = "macos") && available("osascript") {
        let mut cmd = Command::new("osascript");
        cmd.arg("-e").arg(format!(r#"POSIX path of (choose file name with prompt "{title}" default name "{name}" default location (path to desktop folder))"#));
        Some(cmd)
    } else if available("zenity") {
        let mut cmd = Command::new("zenity");
        cmd.args(["--file-selection", "--save", "--filename", name, "--title", &title]);
        Some(cmd)
    } else {
        None
    };
    let mut dest = home()?.join("Desktop").join(name);
    if let Some(cmd) = dialog.as_mut() {
        let mut child = cmd.stdout(Stdio::piped()).spawn()?;
        let start = Instant::now();
        while child.try_wait()?.is_none() {
            if start.elapsed() > Duration::from_secs(60) {
                child.kill()?;
                child.wait()?;
                return Ok(());
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        let output = child.wait_with_output()?;
        let path = String::from_utf8(output.stdout)?;
        if !output.status.success() || path.trim().is_empty() {
            return Ok(());
        }
        dest = PathBuf::from(path.trim());
    } else {
        fs::create_dir_all(home()?.join("Desktop"))?;
    }
    fs::write(&dest, content)?;
    if cfg!(target_os = "macos") {
        Command::new("open").arg("-R").arg(dest).status()?;
    }
    Ok(())
}
