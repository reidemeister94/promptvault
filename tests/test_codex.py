"""Tests for Codex rollout session parsing in promptvault.sync."""

from __future__ import annotations

from pathlib import Path

import json
import sqlite3

import pytest

from promptvault.search import (
    _build_conversation_lines,
    _build_prompt_lines,
    _source_badge,
)
from promptvault.sync import (
    _iso_to_ms,
    build_database,
    generate_markdown,
    main,
    parse_codex_sessions,
    parse_history,
)


class TestIsoToMs:
    def test_converts_iso_z_to_epoch_ms(self):
        assert _iso_to_ms("2026-07-09T09:53:20.000Z") == 1783590800000

    def test_handles_fractional_seconds(self):
        assert _iso_to_ms("2026-07-09T09:53:20.739Z") == 1783590800739

    def test_tolerates_nanosecond_precision(self):
        # Python 3.10 fromisoformat rejects 9-digit fractions; must not crash.
        assert _iso_to_ms("2026-07-09T09:53:20.123456789Z") == 1783590800123

    def test_tolerates_odd_fractional_digit_counts(self):
        # 1, 2, 4, 5-digit fractions are invalid for 3.10 fromisoformat.
        assert _iso_to_ms("2026-07-09T09:53:20.1Z") == 1783590800100

    def test_returns_none_on_garbage(self):
        assert _iso_to_ms("not-a-timestamp") is None


class TestParseCodexSessions:
    def test_extracts_user_prompts_only(self, tmp_codex_sessions: Path):
        sessions = parse_codex_sessions(tmp_codex_sessions)
        texts = [p["display"] for p in sessions["codex-sess-1111"]]
        # noise (developer blob) excluded; consecutive duplicate collapsed
        assert texts == ["refactor the parser for codex", "now add a test for it"]

    def test_project_comes_from_cwd(self, tmp_codex_sessions: Path):
        sessions = parse_codex_sessions(tmp_codex_sessions)
        assert sessions["codex-sess-1111"][0]["project"] == "/Users/test/project-c"

    def test_timestamps_are_epoch_ms(self, tmp_codex_sessions: Path):
        sessions = parse_codex_sessions(tmp_codex_sessions)
        assert sessions["codex-sess-1111"][0]["timestamp"] == 1783590800000

    def test_source_tagged_codex(self, tmp_codex_sessions: Path):
        sessions = parse_codex_sessions(tmp_codex_sessions)
        assert all(p["source"] == "codex" for p in sessions["codex-sess-1111"])

    def test_entry_shape_matches_claude(self, tmp_codex_sessions: Path):
        sessions = parse_codex_sessions(tmp_codex_sessions)
        entry = sessions["codex-sess-1111"][0]
        assert set(entry) >= {"sessionId", "display", "timestamp", "project", "source"}
        assert entry["sessionId"] == "codex-sess-1111"

    def test_session_without_user_message_is_dropped(self, tmp_codex_sessions: Path):
        sessions = parse_codex_sessions(tmp_codex_sessions)
        assert "codex-empty" not in sessions

    def test_file_without_session_meta_is_skipped(self, tmp_codex_sessions: Path):
        sessions = parse_codex_sessions(tmp_codex_sessions)
        assert "codex-nometa" not in sessions
        assert all("orphan prompt" not in p["display"] for ps in sessions.values() for p in ps)

    def test_malformed_line_does_not_break_file(self, tmp_codex_sessions: Path):
        # File A had a trailing malformed line; its valid prompts still parse.
        sessions = parse_codex_sessions(tmp_codex_sessions)
        assert len(sessions["codex-sess-1111"]) == 2

    def test_second_file_parsed(self, tmp_codex_sessions: Path):
        sessions = parse_codex_sessions(tmp_codex_sessions)
        assert [p["display"] for p in sessions["codex-sess-2222"]] == ["what does uv.lock do"]

    def test_missing_sessions_dir_returns_empty(self, tmp_path: Path):
        assert parse_codex_sessions(tmp_path / "nope") == {}

    def test_bad_event_timestamp_does_not_abort(self, tmp_path: Path):
        """A user_message with an unparseable timestamp keeps the prompt (falls back to meta ts)."""
        day = tmp_path / "sessions" / "2026" / "07" / "09"
        day.mkdir(parents=True)
        lines = [
            {
                "timestamp": "2026-07-09T09:53:16.000Z",
                "type": "session_meta",
                "payload": {"session_id": "codex-badts", "cwd": "/proj"},
            },
            {
                "timestamp": "garbage-timestamp",
                "type": "event_msg",
                "payload": {"type": "user_message", "message": "prompt with a bad ts"},
            },
        ]
        (day / "rollout-2026-07-09T09-53-16-codex-badts.jsonl").write_text(
            "\n".join(json.dumps(x) for x in lines) + "\n"
        )
        sessions = parse_codex_sessions(tmp_path / "sessions")
        assert [p["display"] for p in sessions["codex-badts"]] == ["prompt with a bad ts"]
        # falls back to the session_meta timestamp
        assert sessions["codex-badts"][0]["timestamp"] == 1783590796000

    def test_parses_item_completed_user_message_and_skips_subagents(self, tmp_path: Path):
        """Current Codex rollouts emit item_completed/UserMessage; subagent rollouts are skipped."""
        day = tmp_path / "sessions" / "2026" / "12" / "12"
        day.mkdir(parents=True)
        main_lines = [
            {
                "timestamp": "2026-12-12T08:24:20.349Z",
                "type": "session_meta",
                "payload": {
                    "id": "codex-new-1111",
                    "session_id": "codex-new-1111",
                    "cwd": "/Users/test/mac-cleanup",
                    "source": "vscode",
                },
            },
            {
                "timestamp": "2026-12-12T08:24:56.298Z",
                "type": "event_msg",
                "payload": {
                    "type": "item_completed",
                    "item": {
                        "type": "UserMessage",
                        "content": [
                            {"type": "text", "text": "il disco del mac è pieno"},
                            {"type": "localImage", "path": "/tmp/img.png"},
                        ],
                    },
                },
            },
            {
                "timestamp": "2026-12-12T08:25:10.000Z",
                "type": "event_msg",
                "payload": {
                    "type": "item_completed",
                    "item": {
                        "type": "AgentMessage",
                        "content": [{"type": "text", "text": "not a user prompt"}],
                    },
                },
            },
        ]
        subagent_lines = [
            {
                "timestamp": "2026-12-12T08:31:57.245Z",
                "type": "session_meta",
                "payload": {
                    "id": "codex-sub-9999",
                    "session_id": "codex-new-1111",
                    "parent_thread_id": "codex-new-1111",
                    "cwd": "/Users/test/mac-cleanup",
                    "source": {
                        "subagent": {"thread_spawn": {"parent_thread_id": "codex-new-1111"}}
                    },
                },
            },
            {
                "timestamp": "2026-12-12T08:31:58.000Z",
                "type": "event_msg",
                "payload": {
                    "type": "item_completed",
                    "item": {
                        "type": "UserMessage",
                        "content": [{"type": "text", "text": "internal subagent prompt"}],
                    },
                },
            },
        ]
        (day / "rollout-2026-12-12T09-24-20-codex-new-1111.jsonl").write_text(
            "\n".join(json.dumps(x) for x in main_lines) + "\n"
        )
        (day / "rollout-2026-12-12T09-31-57-codex-sub-9999.jsonl").write_text(
            "\n".join(json.dumps(x) for x in subagent_lines) + "\n"
        )

        sessions = parse_codex_sessions(tmp_path / "sessions")
        assert list(sessions.keys()) == ["codex-new-1111"]
        assert [p["display"] for p in sessions["codex-new-1111"]] == ["il disco del mac è pieno"]
        assert sessions["codex-new-1111"][0]["project"] == "/Users/test/mac-cleanup"


class TestCodexSqliteAndHistory:
    def _build_codex_home(self, codex_home: Path) -> None:
        codex_home.mkdir(parents=True, exist_ok=True)
        # state_5.sqlite: metadata (cwd, title/name, source) for main + subagent + history-only
        st = sqlite3.connect(codex_home / "state_5.sqlite")
        st.execute("CREATE TABLE threads (id TEXT PRIMARY KEY, cwd TEXT, name TEXT, source TEXT)")
        st.executemany(
            "INSERT INTO threads VALUES (?, ?, ?, ?)",
            [
                ("codex-db-1", "/Users/test/proj-db", "Analizza spazio sul Mac", "vscode"),
                ("codex-sub-1", "/Users/test/proj-db", "", '{"subagent":{"thread_spawn":{}}}'),
                ("codex-hist-1", "/Users/test/proj-hist", "", "cli"),
            ],
        )
        st.commit()
        st.close()

        # thread_history_1.sqlite: pruned rollout whose history survives in SQLite
        th = sqlite3.connect(codex_home / "thread_history_1.sqlite")
        th.execute(
            "CREATE TABLE thread_items ("
            "thread_id TEXT, rollout_ordinal INTEGER, created_at_ms INTEGER, "
            "item_type TEXT, item_json TEXT)"
        )
        th.executemany(
            "INSERT INTO thread_items VALUES (?, ?, ?, ?, ?)",
            [
                (
                    "codex-db-1",
                    10,
                    1797063896298,
                    "userMessage",
                    json.dumps(
                        {
                            "type": "userMessage",
                            "content": [{"type": "text", "text": "pulisci il disco"}],
                        }
                    ),
                ),
                (
                    "codex-db-1",
                    20,
                    1797063897000,
                    "agentMessage",
                    json.dumps({"type": "agentMessage", "content": []}),
                ),
                (
                    "codex-sub-1",
                    10,
                    1797063898000,
                    "userMessage",
                    json.dumps(
                        {
                            "type": "userMessage",
                            "content": [{"type": "text", "text": "subagent internal task"}],
                        }
                    ),
                ),
            ],
        )
        th.commit()
        th.close()

        # history.jsonl: contains one session already in SQLite + one older session only in history
        (codex_home / "history.jsonl").write_text(
            "\n".join(
                [
                    json.dumps(
                        {
                            "session_id": "codex-db-1",
                            "ts": 1797063896,
                            "text": "pulisci il disco",
                        }
                    ),
                    json.dumps(
                        {
                            "session_id": "codex-hist-1",
                            "ts": 1780000000,
                            "text": "vecchia conversazione solo in history",
                        }
                    ),
                ]
            )
            + "\n"
        )

    def test_sync_main_loads_pruned_sqlite_and_history_codex_sessions(
        self, tmp_path: Path, monkeypatch
    ):
        codex_home = tmp_path / "codex"
        self._build_codex_home(codex_home)
        monkeypatch.setenv("PROMPTVAULT_HISTORY", str(tmp_path / "no-claude.jsonl"))
        monkeypatch.setenv("PROMPTVAULT_OUTPUT", str(tmp_path / "output"))
        monkeypatch.setenv("PROMPTVAULT_PROJECTS", str(tmp_path / "projects"))
        monkeypatch.setenv("PROMPTVAULT_CODEX_HOME", str(codex_home))
        monkeypatch.setenv("PROMPTVAULT_CODEX_SESSIONS", str(codex_home / "sessions"))

        main(quiet=True)

        conn = sqlite3.connect(str(tmp_path / "output" / "prompts.db"))
        rows = {
            r[0]: (r[1], r[2], r[3], r[4])
            for r in conn.execute(
                "SELECT session_id, display_name, project, source, start_ts FROM conversations"
            ).fetchall()
        }
        conn.close()
        assert "codex-db-1" in rows
        assert rows["codex-db-1"][0] == "Analizza spazio sul Mac"
        assert rows["codex-db-1"][1] == "/Users/test/proj-db"
        assert rows["codex-db-1"][2] == "codex"
        assert "codex-sub-1" not in rows
        assert "codex-hist-1" in rows
        assert rows["codex-hist-1"][1] == "/Users/test/proj-hist"
        assert rows["codex-hist-1"][3] == 1780000000000

    def test_newer_codex_sqlite_triggers_auto_sync(self, tmp_path: Path, monkeypatch):
        from promptvault.search import _auto_sync_if_stale

        codex_home = tmp_path / "codex"
        self._build_codex_home(codex_home)
        output_dir = tmp_path / "output"
        monkeypatch.setenv("PROMPTVAULT_HISTORY", str(tmp_path / "no-claude.jsonl"))
        monkeypatch.setenv("PROMPTVAULT_OUTPUT", str(output_dir))
        monkeypatch.setenv("PROMPTVAULT_PROJECTS", str(tmp_path / "projects"))
        monkeypatch.setenv("PROMPTVAULT_CODEX_HOME", str(codex_home))
        monkeypatch.setenv("PROMPTVAULT_CODEX_SESSIONS", str(codex_home / "sessions"))

        db_path = output_dir / "prompts.db"
        _auto_sync_if_stale(db_path)
        assert db_path.exists()
        conn = sqlite3.connect(str(db_path))
        ids = {r[0] for r in conn.execute("SELECT session_id FROM conversations")}
        conn.close()
        assert "codex-db-1" in ids


class TestCodexDatabase:
    def test_source_column_is_codex(self, tmp_codex_sessions: Path, tmp_path: Path):
        sessions = parse_codex_sessions(tmp_codex_sessions)
        md_paths = {sid: f"fake/{sid}.md" for sid in sessions}
        db_path = tmp_path / "prompts.db"
        build_database(sessions, md_paths, db_path)

        conn = sqlite3.connect(str(db_path))
        sources = {r[0] for r in conn.execute("SELECT DISTINCT source FROM conversations")}
        assert sources == {"codex"}


class TestCodexMarkdown:
    def test_markdown_tagged_codex(self, tmp_codex_sessions: Path):
        sessions = parse_codex_sessions(tmp_codex_sessions)
        md = generate_markdown("codex-sess-1111", sessions["codex-sess-1111"], "name")
        assert "source: codex" in md
        assert "  - codex" in md
        assert "  - claude-code" not in md


def _write_claude_history(path: Path) -> None:
    entry = {
        "display": "explain claude side prompt",
        "pastedContents": {},
        "timestamp": 1700000000000,
        "project": "/Users/test/project-a",
        "sessionId": "claude-sess-aaaa",
    }
    path.write_text(json.dumps(entry) + "\n")


class TestSyncMainMerge:
    def _env(self, monkeypatch, tmp_path, *, history, codex):
        monkeypatch.setenv("PROMPTVAULT_HISTORY", str(history))
        monkeypatch.setenv("PROMPTVAULT_OUTPUT", str(tmp_path / "output"))
        monkeypatch.setenv("PROMPTVAULT_PROJECTS", str(tmp_path / "projects"))
        monkeypatch.setenv("PROMPTVAULT_CODEX_SESSIONS", str(codex))

    def _sources(self, tmp_path) -> set[str]:
        conn = sqlite3.connect(str(tmp_path / "output" / "prompts.db"))
        return {r[0] for r in conn.execute("SELECT DISTINCT source FROM conversations")}

    def test_merges_both_sources(self, tmp_path, monkeypatch, tmp_codex_sessions):
        history = tmp_path / "history.jsonl"
        _write_claude_history(history)
        self._env(monkeypatch, tmp_path, history=history, codex=tmp_codex_sessions)

        main(quiet=True)

        assert self._sources(tmp_path) == {"claude-code", "codex"}
        conn = sqlite3.connect(str(tmp_path / "output" / "prompts.db"))
        ids = {r[0] for r in conn.execute("SELECT session_id FROM conversations")}
        assert "claude-sess-aaaa" in ids and "codex-sess-1111" in ids

    def test_codex_only_builds_when_claude_history_absent(
        self, tmp_path, monkeypatch, tmp_codex_sessions
    ):
        self._env(monkeypatch, tmp_path, history=tmp_path / "nope.jsonl", codex=tmp_codex_sessions)

        main(quiet=True)

        assert self._sources(tmp_path) == {"codex"}

    def test_neither_source_exits_1(self, tmp_path, monkeypatch):
        self._env(
            monkeypatch, tmp_path, history=tmp_path / "nope.jsonl", codex=tmp_path / "no-codex"
        )

        with pytest.raises(SystemExit) as exc:
            main(quiet=False)
        assert exc.value.code == 1


@pytest.fixture
def mixed_db(tmp_history: Path, tmp_codex_sessions: Path, tmp_path: Path) -> Path:
    """A prompts.db built from both a Claude history and Codex rollout sessions."""
    sessions = parse_history(tmp_history)
    sessions.update(parse_codex_sessions(tmp_codex_sessions))
    md_paths = {sid: f"fake/{sid}.md" for sid in sessions}
    db_path = tmp_path / "mixed.db"
    build_database(sessions, md_paths, db_path)
    return db_path


class TestSourceBadge:
    def test_badges_are_distinct_and_nonempty(self):
        assert _source_badge("codex") and _source_badge("claude-code")
        assert _source_badge("codex") != _source_badge("claude-code")

    def test_conversation_lines_carry_source_badge(self, mixed_db: Path):
        conn = sqlite3.connect(str(mixed_db))
        lines = _build_conversation_lines(conn)
        codex_line = next(line for line in lines if line.endswith("codex-sess-1111"))
        claude_line = next(line for line in lines if line.endswith("aaaa-1111-2222-3333"))
        assert _source_badge("codex") in codex_line
        assert _source_badge("claude-code") in claude_line

    def test_prompt_lines_carry_source_badge(self, mixed_db: Path):
        conn = sqlite3.connect(str(mixed_db))
        lines = _build_prompt_lines(conn)
        blob = "\n".join(lines)
        assert _source_badge("codex") in blob
        assert _source_badge("claude-code") in blob


class TestSourceFilter:
    def test_filter_codex_only(self, mixed_db: Path):
        conn = sqlite3.connect(str(mixed_db))
        lines = _build_conversation_lines(conn, source="codex")
        assert lines
        assert all(_source_badge("codex") in line for line in lines)
        assert all(_source_badge("claude-code") not in line for line in lines)

    def test_filter_claude_only(self, mixed_db: Path):
        conn = sqlite3.connect(str(mixed_db))
        lines = _build_conversation_lines(conn, source="claude-code")
        assert lines
        assert all(_source_badge("claude-code") in line for line in lines)
        assert all(_source_badge("codex") not in line for line in lines)

    def test_no_filter_returns_both(self, mixed_db: Path):
        conn = sqlite3.connect(str(mixed_db))
        blob = "\n".join(_build_conversation_lines(conn))
        assert _source_badge("codex") in blob and _source_badge("claude-code") in blob
