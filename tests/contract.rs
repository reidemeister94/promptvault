use rusqlite::{Connection, types::ValueRef};
use serde_json::{Value, json};
use std::{
    fs,
    path::PathBuf,
    process::{Command, Output},
};

struct Vault(tempfile::TempDir);
impl Vault {
    fn new() -> Self {
        Self(tempfile::tempdir().unwrap())
    }
    fn path(&self, name: &str) -> PathBuf {
        self.0.path().join(name)
    }
    fn write(&self, name: &str, body: &str) {
        let path = self.path(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, body).unwrap();
    }
    fn command(&self) -> Command {
        self.command_for(env!("CARGO_BIN_EXE_promptvault"))
    }
    fn command_for(&self, program: &str) -> Command {
        let mut cmd = Command::new(program);
        for (k, _) in std::env::vars_os() {
            if k.to_string_lossy().starts_with("PROMPTVAULT_") {
                cmd.env_remove(k);
            }
        }
        cmd.env("HOME", self.path(""))
            .env("USERPROFILE", self.path(""))
            .env("PROMPTVAULT_HISTORY", self.path("history.jsonl"))
            .env("PROMPTVAULT_PROJECTS", self.path("projects"))
            .env("PROMPTVAULT_PASTE_CACHE", self.path("cache"))
            .env("PROMPTVAULT_CODEX_HOME", self.path("codex"))
            .env("PROMPTVAULT_CODEX_SESSIONS", self.path("codex/sessions"))
            .env("PROMPTVAULT_ANTIGRAVITY", self.path("ag"))
            .env("PROMPTVAULT_OUTPUT", self.path("out"));
        cmd
    }
    fn run(&self, args: &[&str]) -> String {
        success(self.command().args(args).output().unwrap())
    }
    fn db(&self) -> Connection {
        Connection::open(self.path("out/prompts.db")).unwrap()
    }
    fn sample() -> Self {
        let v = Self::new();
        v.write("history.jsonl", include_str!("fixtures/history.jsonl"));
        v.write("projects/p/sessions-index.json", include_str!("fixtures/sessions-index.json"));
        v.run(&["sync"]);
        v
    }
}
fn success(out: Output) -> String {
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    String::from_utf8(out.stdout).unwrap()
}
fn query(db: &Connection, sql: &str) -> Value {
    let mut stmt = db.prepare(sql).unwrap();
    let cols = stmt.column_count();
    let rows = stmt
        .query_map([], |r| {
            Ok((0..cols)
                .map(|i| match r.get_ref(i).unwrap() {
                    ValueRef::Integer(n) => json!(n),
                    ValueRef::Text(s) => json!(std::str::from_utf8(s).unwrap()),
                    _ => panic!("unexpected column"),
                })
                .collect::<Vec<_>>())
        })
        .unwrap()
        .collect::<Result<Vec<_>, _>>()
        .unwrap();
    json!(rows)
}

#[test]
fn sync_matches_python_vault() {
    let v = Vault::sample();
    let expected: Value = serde_json::from_str(include_str!("fixtures/vault.json")).unwrap();
    for _ in 0..2 {
        assert_eq!(
            query(&v.db(), "SELECT * FROM conversations ORDER BY session_id"),
            expected["conversations"]
        );
        assert_eq!(
            query(&v.db(), "SELECT * FROM prompts ORDER BY session_id,seq"),
            expected["prompts"]
        );
        let index = fs::read_to_string(v.path("out/vault/_index.md")).unwrap();
        for (file, body) in expected["markdown"].as_object().unwrap() {
            assert_eq!(
                fs::read_to_string(v.path("out/vault").join(file)).unwrap(),
                body.as_str().unwrap()
            );
            assert!(index.contains(file));
        }
        v.run(&["sync"]);
    }
}

#[test]
fn merges_live_sources_and_retains_pastes() {
    let v = Vault::new();
    v.write("history.jsonl",r#"{"display":"[Pasted text #1]","pastedContents":{"1":{"contentHash":"a82"}},"sessionId":"a","timestamp":1}"#);
    v.write("cache/a82.txt", "retained è\n");
    v.write("codex/sessions/month/rollout-one.jsonl",r#"{"type":"session_meta","payload":{"id":"b","cwd":"/project"}}
bad
{"type":"event_msg","payload":{"type":"user_message","message":"legacy"},"timestamp":"2026-07-09T09:53:20.123456789Z"}
{"type":"event_msg","payload":{"type":"item_completed","completed_at_ms":12,"item":{"type":"UserMessage","content":[{"type":"text","text":"current"}]}}}"#);
    v.write(
        "codex/sessions/rollout-sub.jsonl",
        r#"{"type":"session_meta","payload":{"id":"sub","source":{}}}
{"type":"event_msg","payload":{"type":"user_message","message":"agent"}}"#,
    );
    v.write(
        "codex/history.jsonl",
        r#"{"session_id":"c","text":"discard"}
{"session_id":"d","ts":2,"text":"fallback"}"#,
    );
    v.write("codex/session_index.jsonl", r#"{"id":"d","thread_name":"Old session"}"#);
    let state = Connection::open(v.path("codex/state_10.sqlite")).unwrap();
    state.execute_batch("CREATE TABLE threads(id,cwd,name,source); INSERT INTO threads VALUES('c','project','Old thread','cli'),('agent','','','{}');").unwrap();
    let history = Connection::open(v.path("codex/thread_history_2.sqlite")).unwrap();
    history.execute_batch(r#"PRAGMA journal_mode=WAL;
    CREATE TABLE thread_items(thread_id,created_at_ms,item_json,item_type,rollout_ordinal);
    INSERT INTO thread_items VALUES('c',23,'{"content":[{"type":"text","text":"pruned"}]}','userMessage',1),
    ('b',0,'{"content":[{"type":"text","text":"duplicate"}]}','userMessage',2),
    ('agent',0,'{"content":[{"type":"text","text":"agent"}]}','userMessage',3);"#).unwrap();
    v.write("ag/conversations/corrupt.db", "not a db");
    let ag = Connection::open(v.path("ag/conversations/e.db")).unwrap();
    ag.execute_batch(
        "PRAGMA journal_mode=WAL; CREATE TABLE steps(idx,step_type,step_payload);
    INSERT INTO steps VALUES(1,14,x'2a060a04080310009a0107120568656c6c6f'),(2,15,x'01'),
    (3,14,x'9a01111a0a1208da01050a030a01781a030a0121');",
    )
    .unwrap();
    Connection::open(v.path("ag/conversation_summaries.db"))
        .unwrap()
        .execute_batch(
            r#"CREATE TABLE conversation_summaries(conversation_id,title,workspace_uris);
    INSERT INTO conversation_summaries VALUES('e','AG','["file:///my%20project"]');"#,
        )
        .unwrap();
    for _ in 0..2 {
        let result = v.command().arg("sync").output().unwrap();
        assert!(String::from_utf8_lossy(&result.stderr).contains("corrupt.db"));
        success(result);
        assert_eq!(
            query(
                &v.db(),
                "SELECT session_id,prompt_text,timestamp FROM prompts ORDER BY session_id,seq"
            ),
            json!([
                ["a", "retained è", 1],
                ["b", "current", 12],
                ["b", "legacy", 1783590800123_i64],
                ["c", "pruned", 23],
                ["d", "fallback", 2000],
                ["e", "/x!", 0],
                ["e", "hello", 3000]
            ])
        );
        assert_eq!(
            query(
                &v.db(),
                "SELECT source,display_name,project FROM conversations WHERE session_id>='c' ORDER BY session_id"
            ),
            json!([
                ["codex", "Old thread", "project"],
                ["codex", "Old session", ""],
                ["antigravity", "AG", "/my project"]
            ])
        );
        if v.path("cache/a82.txt").exists() {
            fs::remove_file(v.path("cache/a82.txt")).unwrap();
        }
    }
}

#[test]
fn cli_matches_python_outputs() {
    let v = Vault::sample();
    let cases: Vec<(Vec<String>, String)> =
        serde_json::from_str(include_str!("fixtures/cli.json")).unwrap();
    for (args, expected) in cases {
        let text = success(v.command().args(&args).output().unwrap());
        let expected = expected.replace("v0.0.11", concat!("v", env!("CARGO_PKG_VERSION")));
        assert_eq!(text, expected, "{args:?}");
    }
}

#[test]
fn sync_on_change_and_tags_survive_failures() {
    let v = Vault::new();
    v.write("history.jsonl", r#"{"display":"best-practices","sessionId":"abc","timestamp":1}"#);
    assert!(v.run(&["search", "/best-pr"]).contains("best-practices"));
    v.write("out/vault/notes.md", "my note");
    let args = ["_fzf-tag", "--session-id", "abc", "--tag", "bookmarked"];
    v.run(&args);
    assert_eq!(v.run(&["_fzf-tags"]), "bookmarked\n");
    let snapshot = v.db();
    snapshot.execute_batch("BEGIN").unwrap();
    let sql = "SELECT prompt_text FROM prompts";
    let before = query(&snapshot, sql);
    std::thread::sleep(std::time::Duration::from_millis(10));
    v.write("history.jsonl", r#"{"display":"changed","sessionId":"abc","timestamp":2}"#);
    assert!(v.run(&["recent"]).contains("changed"));
    assert_eq!(query(&snapshot, sql), before);
    assert!(v.run(&["_fzf-lines", "--tag", "bookmarked"]).contains('★'));
    v.write("history.jsonl", "{");
    assert!(!v.command().arg("sync").output().unwrap().status.success());
    assert_eq!(query(&v.db(), sql), json!([["changed"]]));
    assert_eq!(fs::read_to_string(v.path("out/vault/notes.md")).unwrap(), "my note");
    success(v.command().args(args).arg("--toggle").output().unwrap());
    assert!(v.run(&["_fzf-tags"]).is_empty());
}

#[test]
fn preview_scores_body_only_and_locks_selected_prompt() {
    let v = Vault::new();
    v.write("sample.md","---\nproject: auth\n---\n# Title\n**Project:** example\n---\n## Prompt 1\n\nauth\n\n## Prompt 2\n\nauth token /best-pr debug\n");
    let run = |cmd: &str, q: &str, seq: &str| {
        success(
            v.command()
                .current_dir(v.path(""))
                .args([
                    cmd,
                    "--vault=.",
                    "--file=sample.md",
                    &format!("--query={q}"),
                    &format!("--seq={seq}"),
                ])
                .env("PATH", "")
                .output()
                .unwrap(),
        )
    };
    let output = run("_fzf-preview", "auth token", "");
    assert!(output.starts_with("# Title\n"));
    assert!(!output.contains("project: auth"));
    assert!(output.contains("2 matches (#1, #2)"));
    for (q, text) in [("/best-pr", "best-pr"), ("fix", "debug"), ("-tok", "tok")] {
        assert!(
            run("_fzf-preview", q, "")
                .contains(&format!("\x1b[1;30;48;2;250;179;135m{text}\x1b[0m"))
        );
        assert_eq!(run("_fzf-preview-offset", q, ""), "8\n");
    }
    assert_eq!(run("_fzf-preview-offset", "auth token", "1"), "4\n");
    assert_eq!(run("_fzf-preview-offset", "", "2"), "8\n");
    assert_eq!(run("_fzf-preview-offset", "missing", ""), "1\n");
}

#[test]
fn hook_is_silent_and_shell_widgets_are_embedded() {
    use std::{io::Write, process::Stdio};
    let v = Vault::new();
    for input in [r#"{"prompt":"héllo","cwd":"here","session_id":"x"}"#, "bad"] {
        let mut child = v
            .command()
            .arg("hook")
            .env("PROMPTVAULT_CAPTURE_LOG", v.path("log/capture.jsonl"))
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        child.stdin.take().unwrap().write_all(input.as_bytes()).unwrap();
        let out = child.wait_with_output().unwrap();
        assert!(out.status.success() && out.stdout.is_empty() && out.stderr.is_empty());
    }
    let entry: Value =
        serde_json::from_slice(&fs::read(v.path("log/capture.jsonl")).unwrap()).unwrap();
    assert_eq!(entry["prompt"], "héllo");
    assert_eq!(entry["session_id"], "x");
    assert_eq!(entry["cwd"], "here");
    assert!(entry["timestamp"].is_i64());
    for name in ["bash", "zsh"] {
        let widget = v.run(&["shell-init", name]);
        assert!(widget.contains("PROMPTVAULT_WIDGET_KEY") && widget.contains("_fzf-widget-lines"));
    }
}
#[cfg(unix)]
#[test]
fn ranked_conversation_previews_the_best_prompt_and_copies_the_whole_session() {
    use std::os::unix::fs::PermissionsExt;
    let v = Vault::new();
    v.write(
        "history.jsonl",
        r#"{"display":"sia quindi ma","timestamp":1,"sessionId":"chat"}
{"display":"ma quindi sia chiaro che sto cercando questa frase","timestamp":2,"sessionId":"chat"}"#,
    );
    v.run(&["sync"]);
    let q = "ma quindi sia";
    let rows = v.run(&["_fzf-lines", q]);
    assert_eq!(rows.lines().count(), 1);
    let fields: Vec<_> = rows.trim_end().split('\t').collect();
    assert_eq!(fields.get(3), Some(&"2"));
    let preview = success(
        v.command()
            .args(["_fzf-preview", "--inline-scroll", "--query", q, "--seq", fields[3]])
            .args(["--file", fields[0], "--vault"])
            .arg(v.path("out/vault"))
            .env("PATH", "")
            .output()
            .unwrap(),
    );
    assert!(preview.lines().nth(3).unwrap().contains("## Prompt 2"));
    v.write("pbcopy", "#!/bin/sh\n/bin/cat > \"$HOME/result\"\n");
    fs::set_permissions(v.path("pbcopy"), fs::Permissions::from_mode(0o700)).unwrap();
    v.write("items", &rows);
    success(
        v.command()
            .env("PATH", v.path(""))
            .args(["_fzf-action", "--view", "auto", "--action", "copy", "--items-file"])
            .arg(v.path("items"))
            .output()
            .unwrap(),
    );
    assert_eq!(
        fs::read(v.path("result")).unwrap(),
        fs::read(v.path("out/vault").join(fields[0])).unwrap()
    );
}

#[cfg(unix)]
#[test]
fn copies_full_selected_prompts_and_opens_editor_at_match() {
    use std::os::unix::fs::PermissionsExt;
    let v = Vault::sample();
    for (name, cmd) in [("pbcopy", "/bin/cat"), ("nano", "printf '%s\\n' \"$@\"")] {
        v.write(name, &format!("#!/bin/sh\n{cmd} > \"$HOME/result\"\n"));
        fs::set_permissions(v.path(name), fs::Permissions::from_mode(0o700)).unwrap();
    }
    let lines = v.run(&["_fzf-prompt-lines", "docker"]);
    v.write("items", &lines);
    let output = v
        .command()
        .env("PATH", v.path(""))
        .args(["_fzf-action", "--view", "prompt", "--action", "copy", "--items-file"])
        .arg(v.path("items"))
        .output()
        .unwrap();
    success(output);
    assert_eq!(
        fs::read_to_string(v.path("result")).unwrap(),
        "can you show me a docker-compose example with two services?\n\nexplain how docker networking works"
    );
    let file = lines.split('\t').next().unwrap();
    success(
        v.command()
            .env("PATH", v.path(""))
            .args(["_fzf-open", "--editor=nano --flag", "--query=redis", "--file", file, "--vault"])
            .arg(v.path("out/vault"))
            .output()
            .unwrap(),
    );
    assert!(fs::read_to_string(v.path("result")).unwrap().starts_with("--flag\n+31\n"));
}

#[test]
fn installed_commands_share_one_engine() {
    let v = Vault::new();
    v.write("history.jsonl", include_str!("fixtures/history.jsonl"));
    for alias in [env!("CARGO_BIN_EXE_pv-sync"), env!("CARGO_BIN_EXE_promptvault-sync")] {
        let mut cmd = v.command_for(alias);
        assert!(success(cmd.output().unwrap()).contains("11 conversations"));
    }
    let mut pv = v.command_for(env!("CARGO_BIN_EXE_pv"));
    assert_eq!(success(pv.args(["recent", "3"]).output().unwrap()), v.run(&["recent", "3"]));
}

#[test]
fn sync_does_not_replace_unrelated_notes_or_publish_half_a_vault() {
    let v = Vault::sample();
    let first = query(&v.db(), "SELECT md_path FROM conversations ORDER BY session_id LIMIT 1");
    let file = v.path("out/vault").join(first[0][0].as_str().unwrap());
    let original = fs::read(&file).unwrap();
    let history = include_str!("fixtures/history.jsonl")
        .replace("now add a redis container", "now add another container");
    v.write("history.jsonl", &history);
    let collision = v.path("out/vault/_index.md");
    fs::remove_file(&collision).unwrap();
    fs::create_dir(&collision).unwrap();
    assert!(!v.command().arg("sync").output().unwrap().status.success());
    assert_eq!(fs::read(&file).unwrap(), original);
    fs::remove_dir(collision).unwrap();
    fs::write(&file, "This is a personal note").unwrap();
    assert!(!v.command().arg("sync").output().unwrap().status.success());
    assert_eq!(fs::read_to_string(file).unwrap(), "This is a personal note");
}

#[test]
fn ignores_tool_output_but_accepts_escaped_codex_events_and_old_schemas() {
    let v = Vault::new();
    v.write("codex/sessions/rollout-example.jsonl",r#"{"type":"session_meta","timestamp":"2026-07-09T11:53:20+02:00","payload":{"session_id":"older","cwd":"unix"}}
{"type":"response_item","payload":{"type":"message","role":"developer","content":[{"type":"text","text":"noise"}]}}
{"type":"event_msg","payload":{"type":"user_\u006dessage","message":"discarded duplicate"}}
{"type":"event_msg","payload":{"type":"user_message","message":"discarded duplicate "}}
{"type":"event_msg","payload":{"type":"item_completed","item":{"type":"UserMessage","content":[{"type":"text","text":"/skill "},{"type":"image"},{"type":"text","text":"argument"}]}}}"#);
    v.write("codex/state_2.sqlite", "ignored version");
    let state = Connection::open(v.path("codex/state_10.sqlite")).unwrap();
    state.execute_batch("CREATE TABLE threads(id,cwd,source); INSERT INTO threads VALUES('x','other project','cli')").unwrap();
    v.write(
        "codex/history.jsonl",
        r#"{"session_id":"x","text":"first"}
{"session_id":"x","text":"second"}"#,
    );
    v.run(&["sync"]);
    assert_eq!(
        query(&v.db(), "SELECT prompt_text,timestamp,project FROM prompts ORDER BY session_id,seq"),
        json!([
            ["discarded duplicate", 1783590800000_i64, "unix"],
            ["/skill argument", 1783590800000_i64, "unix"],
            ["first", 0, "other project"],
            ["second", 0, "other project"]
        ])
    );
    assert_eq!(v.run(&["_fzf-lines", "--source", "codex"]).lines().count(), 2);
    assert!(v.run(&["_fzf-lines", "--source", "antigravity"]).is_empty());
}
#[test]
fn live_search_ranks_phrases_before_prefixes_nearby_and_scattered_terms() {
    let v = Vault::new();
    v.write(
        "history.jsonl",
        r#"{"display":"Review this example. Ma, quindi sia chiaro che serve solo per il test","timestamp":1,"sessionId":"exact"}
{"display":"ma quindi siamo pronti","timestamp":2,"sessionId":"prefix"}
{"display":"sia quindi ma in a longer document with additional context for the reader","timestamp":3,"sessionId":"near"}
{"display":"ma one two three four five six quindi sia","timestamp":4,"sessionId":"far"}
{"display":"ma quindi","timestamp":5,"sessionId":"split"}
{"display":"sia","timestamp":6,"sessionId":"split"}"#,
    );
    v.run(&["sync"]);
    for mode in ["conv", "prompt"] {
        let rows = success(
            v.command()
                .env("FZF_PROMPT", format!("{mode}> "))
                .args(["_fzf-reload", "ma quindi sia"])
                .output()
                .unwrap(),
        );
        let ids: Vec<_> = rows.lines().map(|line| line.split('\t').nth(2).unwrap()).collect();
        assert_eq!(ids, ["exact", "prefix", "near", "far"], "{mode}");
    }
}

#[test]
fn newest_results_win_within_each_match_tier() {
    let v = Vault::new();
    v.write(
        "history.jsonl",
        r#"{"display":"ma quindi","timestamp":1,"sessionId":"old"}
{"display":"ma quindi come funziona questo nuovo sistema di ricerca","timestamp":2,"sessionId":"new"}
{"display":"quindi ma","timestamp":3,"sessionId":"reversed"}
{"display":"ma quindi cosa succede se aggiungo altre parole","timestamp":4,"sessionId":"old"}"#,
    );
    v.run(&["sync"]);
    let conversations = v.run(&["_fzf-lines", "ma quindi"]);
    let prompts = v.run(&["_fzf-prompt-lines", "ma quindi"]);
    let order = |rows: &str| {
        rows.lines()
            .map(|line| line.split('\t').skip(2).take(2).collect::<Vec<_>>().join("/"))
            .collect::<Vec<_>>()
    };
    assert_eq!(order(&conversations), ["new/1", "old/2", "reversed/1"]);
    assert_eq!(order(&prompts), ["old/2", "new/1", "old/1", "reversed/1"]);
}

#[test]
fn typed_prefix_outranks_synonyms_and_filters_apply_before_fallback() {
    let v = Vault::new();
    v.write(
        "history.jsonl",
        r#"{"display":"fix the connection to the file server","timestamp":1,"sessionId":"exact","project":"/a"}
{"display":"fixing several unrelated issues in the interface","timestamp":2,"sessionId":"prefix","project":"/b"}
{"display":"debug","timestamp":3,"sessionId":"synonym","project":"/b"}"#,
    );
    v.run(&["sync"]);
    let rows = v.run(&["_fzf-prompt-lines", "fix"]);
    let ids: Vec<_> = rows.lines().map(|line| line.split('\t').nth(2).unwrap()).collect();
    assert_eq!(ids, ["exact", "prefix", "synonym"]);
    let fallback = v.run(&["_fzf-lines", "--project", "/b", "fix server"]);
    assert_eq!(fallback.lines().count(), 1);
    assert_eq!(fallback.split('\t').nth(2), Some("prefix"));
}

#[test]
fn fts_literals_and_synonyms_are_safe_in_multiword_queries() {
    let v = Vault::new();
    v.write(
        "history.jsonl",
        r#"{"display":"debug file.txt and repair tests","timestamp":1,"sessionId":"a"}
{"display":"run pytest --log-cli","timestamp":2,"sessionId":"b"}
{"display":"repair a connection","timestamp":3,"sessionId":"c"}"#,
    );
    v.run(&["sync"]);
    for (q, n) in
        [("fix file.txt", 1), ("test", 2), ("/log-cl", 1), ("AND", 1), ("()^+/~", 0), ("fix", 2)]
    {
        let text = v.run(&["export", "--query", q, "--format", "json"]);
        let items: Vec<Value> = serde_json::from_str(&text).unwrap();
        assert_eq!(items.len(), n, "{q}");
    }
    assert!(!v.command().args(["list", "--date", "2024-02-31"]).output().unwrap().status.success());
}
#[test]
fn equal_prefix_ids_and_user_commands_keep_distinct_files() {
    let v = Vault::new();
    v.write(
        "history.jsonl",
        r#"{"display":"/help me","sessionId":"12345678a","timestamp":1}
{"display":"same","sessionId":"12345678a","timestamp":2}
{"display":"same","sessionId":"12345678b","timestamp":2}
{"display":"second","sessionId":"12345678b","timestamp":3}"#,
    );
    v.run(&["sync"]);
    assert_eq!(
        query(&v.db(), "SELECT COUNT(DISTINCT md_path),sum(prompt_count) FROM conversations"),
        json!([[2, 3]])
    );
    for line in v.run(&["_fzf-lines"]).lines() {
        let (file, rest) = line.split_once('\t').unwrap();
        let body = fs::read_to_string(v.path("out/vault").join(file)).unwrap();
        assert!(body.contains(rest.rsplit('\t').next().unwrap()));
    }
}

#[test]
fn unavailable_cache_keeps_marker_but_broken_archive_aborts_rebuild() {
    let v = Vault::new();
    v.write("history.jsonl",r#"{"display":"[Pasted text #1] [Pasted text #2] [Pasted text #3]","sessionId":"a","timestamp":1,"pastedContents":{"1":{"contentHash":"abcd"},"2":{"contentHash":"../abad"},"3":{"contentHash":"aaaa","content":"inline"}}}"#);
    v.write("cache/abcd.txt/unreadable", "not a file");
    v.write("abad.txt", "outside");
    v.run(&["sync"]);
    let sql = "SELECT prompt_text FROM prompts";
    let expected = json!([["[Pasted text #1] [Pasted text #2] inline"]]);
    assert_eq!(query(&v.db(), sql), expected);
    v.write("out/pastes", "blocked");
    fs::remove_dir_all(v.path("cache/abcd.txt")).unwrap();
    v.write("cache/abcd.txt", "resolved");
    assert!(!v.command().arg("sync").output().unwrap().status.success());
    assert_eq!(query(&v.db(), sql), expected);
}

#[cfg(unix)]
#[test]
fn bash_widget_binds_configured_key_and_keeps_backslashes() {
    let v = Vault::new();
    let script = v.run(&["shell-init", "bash"]);
    let setup = r#"bind() { printf '%s\n' "$2"; }
promptvault() { printf '12:00\tkeep\\tthis\\path\n'; }
fzf() { cat; }"#;
    let cmd = format!("{setup}\n{script}\n__promptvault_widget\nprintf '%s' \"$READLINE_LINE\"");
    let out = success(
        Command::new("bash")
            .args(["--noprofile", "--norc", "-c", &cmd])
            .env("HOME", v.path(""))
            .env("PROMPTVAULT_WIDGET_KEY", r"\eq")
            .output()
            .unwrap(),
    );
    assert_eq!(out, "\"\\eq\": __promptvault_widget\nkeep\\tthis\\path");
}

#[test]
fn legacy_path_stays_with_the_session_in_its_header() {
    let v = Vault::new();
    let later = r#"{"sessionId":"019f5a9e-b","display":"/align-stack review","timestamp":2}"#;
    let earlier = r#"{"sessionId":"019f5a9e-a","display":"/align-stack review","timestamp":1}"#;
    v.write("history.jsonl", later);
    v.run(&["sync"]);
    let short = "1970/01/1970-01-01__019f5a9e__align-stack-review.md";
    let full = "1970/01/1970-01-01__019f5a9e-a__align-stack-review.md";
    let original = fs::read(v.path("out/vault").join(short)).unwrap();
    // The Python importer could index two sessions under the same short path.
    v.db().execute("INSERT INTO conversations SELECT '019f5a9e-a', name, display_name, project, start_ts, end_ts, prompt_count, md_path, source FROM conversations",[]).unwrap();
    v.write("history.jsonl", &format!("{earlier}\n{later}"));
    for _ in 0..2 {
        v.run(&["sync"]);
        assert_eq!(
            query(&v.db(), "SELECT session_id,md_path FROM conversations ORDER BY session_id"),
            json!([["019f5a9e-a", full], ["019f5a9e-b", short]])
        );
        assert_eq!(fs::read(v.path("out/vault").join(short)).unwrap(), original);
        let other = fs::read_to_string(v.path("out/vault").join(full)).unwrap();
        assert!(other.contains("session_id: 019f5a9e-a\n"));
        let index = fs::read_to_string(v.path("out/vault/_index.md")).unwrap();
        assert!(index.contains(full) && index.contains(short));
    }
}
