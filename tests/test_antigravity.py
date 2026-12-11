"""Tests for Antigravity conversation parsing and the 'antigravity' source in search."""

from __future__ import annotations

import json
import os
import sqlite3
import sys
import time
from pathlib import Path
from unittest.mock import MagicMock

import pytest

from promptvault.search import (
    _auto_sync_if_stale,
    _build_conversation_lines,
    _build_transform_bindings,
    _source_badge,
    build_parser,
)
from promptvault.sync import (
    antigravity_roots,
    build_database,
    load_antigravity_summaries,
    main,
    parse_antigravity_sessions,
    parse_history,
)

BASE_S = 1783590800  # 2026-07-09T09:53:20Z


# Minimal protobuf encoder: Antigravity stores each step as an undocumented protobuf blob.
def _varint(n: int) -> bytes:
    out = bytearray()
    while True:
        byte, n = n & 0x7F, n >> 7
        out.append(byte | (0x80 if n else 0))
        if not n:
            return bytes(out)


def _msg(*fields: tuple[int, int | str | bytes]) -> bytes:
    out = b""
    for num, value in fields:
        if isinstance(value, int):
            out += _varint(num << 3) + _varint(value)
        else:
            data = value.encode() if isinstance(value, str) else value
            out += _varint(num << 3 | 2) + _varint(len(data)) + data
    return out


def _text_item(text: str) -> bytes:
    return _msg((1, text))


def _skill_item(name: str) -> bytes:
    skill = _msg((1, name), (2, f"<SKILL>read the {name} skill</SKILL>"), (3, 2))
    return _msg((2, _msg((27, _msg((1, skill))))))


def _user_step(seconds: int, nanos: int = 0, *, text: str | None = None, items=()) -> bytes:
    meta = _msg((1, _msg((1, seconds), (2, nanos))), (3, 4))
    user = ([(2, text)] if text is not None else []) + [(3, item) for item in items]
    # fixed64 (wire 1) and fixed32 (wire 5) fields appear in real steps and must be skipped.
    fixed = _varint(6 << 3 | 1) + bytes(8) + _varint(7 << 3 | 5) + bytes(4)
    return _msg((1, 14), (4, 5), (5, meta)) + fixed + _msg((19, _msg(*user)))


def _write_conversation(root: Path, conv_id: str, steps: list[tuple[int, bytes]]) -> None:
    conn = sqlite3.connect(root / "conversations" / f"{conv_id}.db")
    conn.execute("CREATE TABLE steps (idx INTEGER PRIMARY KEY, step_type INTEGER, step_payload)")
    conn.executemany(
        "INSERT INTO steps VALUES (?, ?, ?)",
        [(idx, step_type, payload) for idx, (step_type, payload) in enumerate(steps)],
    )
    conn.commit()
    conn.close()


def _write_summaries(root: Path, rows: dict[str, tuple[str, list[str]]]) -> None:
    conn = sqlite3.connect(root / "conversation_summaries.db")
    conn.execute(
        "CREATE TABLE conversation_summaries (conversation_id TEXT, title TEXT, workspace_uris TEXT)"
    )
    conn.executemany(
        "INSERT INTO conversation_summaries VALUES (?, ?, ?)",
        [(cid, title, json.dumps(uris)) for cid, (title, uris) in rows.items()],
    )
    conn.commit()
    conn.close()


def _make_root(root: Path) -> Path:
    (root / "conversations").mkdir(parents=True)
    _write_conversation(
        root,
        "ag-sess-1111",
        [
            (14, _user_step(BASE_S, items=[_skill_item("refactor-loop"), _text_item(" ")])),
            (15, b"\x08\x0f agent reply, not a prompt"),
            (14, _user_step(BASE_S + 60, 739_000_000, text="explain the gpu pipeline")),
            (14, _user_step(BASE_S + 120, text="full text wins", items=[_text_item("partial")])),
        ],
    )
    _write_conversation(root, "ag-empty", [(15, b"\x08\x0f")])
    _write_conversation(root, "ag-nosummary", [(14, _user_step(BASE_S, text="orphan workspace"))])
    (root / "conversations" / "ag-corrupt.db").write_bytes(b"not a sqlite database at all")
    _write_summaries(
        root,
        {
            "ag-sess-1111": (
                "GPU pipeline review",
                ["file:///Users/test/project%20d", "file:///Users/test/other"],
            ),
            "ag-cli-untitled": ("", ["file:///Users/test/cli"]),
        },
    )
    return root


@pytest.fixture
def tmp_antigravity(tmp_path: Path) -> Path:
    """Synthetic ~/.gemini/antigravity root covering the step formats seen in real data."""
    return _make_root(tmp_path / "antigravity")


class TestParseAntigravitySessions:
    def test_extracts_user_prompts_in_order(self, tmp_antigravity: Path):
        sessions = parse_antigravity_sessions(tmp_antigravity)
        texts = [p["display"] for p in sessions["ag-sess-1111"]]
        assert texts == ["/refactor-loop", "explain the gpu pipeline", "full text wins"]

    def test_timestamps_are_epoch_ms_with_nanos(self, tmp_antigravity: Path):
        sessions = parse_antigravity_sessions(tmp_antigravity)
        stamps = [p["timestamp"] for p in sessions["ag-sess-1111"]]
        assert stamps == [BASE_S * 1000, (BASE_S + 60) * 1000 + 739, (BASE_S + 120) * 1000]

    def test_project_is_first_workspace_path(self, tmp_antigravity: Path):
        sessions = parse_antigravity_sessions(tmp_antigravity)
        assert sessions["ag-sess-1111"][0]["project"] == "/Users/test/project d"

    def test_conversation_without_summary_has_empty_project(self, tmp_antigravity: Path):
        sessions = parse_antigravity_sessions(tmp_antigravity)
        assert sessions["ag-nosummary"][0]["project"] == ""

    def test_entry_shape_and_source(self, tmp_antigravity: Path):
        entry = parse_antigravity_sessions(tmp_antigravity)["ag-sess-1111"][0]
        assert set(entry) >= {"sessionId", "display", "timestamp", "project", "source"}
        assert entry["sessionId"] == "ag-sess-1111"
        assert entry["source"] == "antigravity"

    def test_conversation_without_user_steps_is_dropped(self, tmp_antigravity: Path):
        assert "ag-empty" not in parse_antigravity_sessions(tmp_antigravity)

    def test_unreadable_conversation_is_skipped_with_warning(self, tmp_antigravity: Path, capsys):
        sessions = parse_antigravity_sessions(tmp_antigravity)
        assert "ag-corrupt" not in sessions
        assert "ag-sess-1111" in sessions
        assert "ag-corrupt.db" in capsys.readouterr().err

    def test_missing_root_returns_empty(self, tmp_path: Path):
        assert parse_antigravity_sessions(tmp_path / "nope") == {}

    def test_corrupt_summaries_db_keeps_prompts_without_project(
        self, tmp_antigravity: Path, capsys
    ):
        (tmp_antigravity / "conversation_summaries.db").write_bytes(b"not a sqlite database")
        sessions = parse_antigravity_sessions(tmp_antigravity)
        assert sessions["ag-sess-1111"][0]["project"] == ""
        assert "conversation_summaries.db" in capsys.readouterr().err


class TestLoadAntigravitySummaries:
    def test_returns_project_and_title(self, tmp_antigravity: Path):
        summaries = load_antigravity_summaries(tmp_antigravity)
        assert summaries["ag-sess-1111"] == ("/Users/test/project d", "GPU pipeline review")
        assert summaries["ag-cli-untitled"] == ("/Users/test/cli", "")


class TestAntigravityRoots:
    def test_relative_root_is_made_absolute(self, monkeypatch, tmp_path):
        monkeypatch.chdir(tmp_path)
        # Built from tmp_path: "/abs/ag" is not absolute on Windows (no drive letter).
        absolute = tmp_path / "abs" / "ag"
        monkeypatch.setenv(
            "PROMPTVAULT_ANTIGRAVITY", os.pathsep.join(["rel/ag", "", str(absolute)])
        )
        assert antigravity_roots() == [tmp_path / "rel" / "ag", absolute]


class TestSyncMainWithAntigravity:
    def _run(self, monkeypatch, tmp_path, *, history: Path, antigravity: str) -> set[str]:
        monkeypatch.setenv("PROMPTVAULT_HISTORY", str(history))
        monkeypatch.setenv("PROMPTVAULT_OUTPUT", str(tmp_path / "output"))
        monkeypatch.setenv("PROMPTVAULT_PROJECTS", str(tmp_path / "projects"))
        monkeypatch.setenv("PROMPTVAULT_ANTIGRAVITY", antigravity)
        main(quiet=True)
        conn = sqlite3.connect(str(tmp_path / "output" / "prompts.db"))
        return {r[0] for r in conn.execute("SELECT DISTINCT source FROM conversations")}

    def test_merges_with_claude(self, tmp_path, monkeypatch, tmp_history, tmp_antigravity):
        sources = self._run(
            monkeypatch, tmp_path, history=tmp_history, antigravity=str(tmp_antigravity)
        )
        assert sources == {"claude-code", "antigravity"}

    def test_conversation_title_comes_from_antigravity(
        self, tmp_path, monkeypatch, tmp_antigravity
    ):
        self._run(
            monkeypatch, tmp_path, history=tmp_path / "nope.jsonl", antigravity=str(tmp_antigravity)
        )
        conn = sqlite3.connect(str(tmp_path / "output" / "prompts.db"))
        row = conn.execute(
            "SELECT display_name FROM conversations WHERE session_id = 'ag-sess-1111'"
        ).fetchone()
        assert row == ("GPU pipeline review",)

    def test_antigravity_only_builds(self, tmp_path, monkeypatch, tmp_antigravity):
        sources = self._run(
            monkeypatch, tmp_path, history=tmp_path / "nope.jsonl", antigravity=str(tmp_antigravity)
        )
        assert sources == {"antigravity"}

    def test_reads_every_root_in_the_path_list(self, tmp_path, monkeypatch, tmp_antigravity):
        cli_root = tmp_path / "antigravity-cli"
        (cli_root / "conversations").mkdir(parents=True)
        _write_conversation(cli_root, "ag-cli-1", [(14, _user_step(BASE_S, text="cli prompt"))])
        roots = os.pathsep.join([str(tmp_antigravity), str(cli_root)])
        self._run(monkeypatch, tmp_path, history=tmp_path / "nope.jsonl", antigravity=roots)
        conn = sqlite3.connect(str(tmp_path / "output" / "prompts.db"))
        ids = {r[0] for r in conn.execute("SELECT session_id FROM conversations")}
        assert {"ag-sess-1111", "ag-cli-1"} <= ids


@pytest.fixture
def mixed_db(tmp_history: Path, tmp_antigravity: Path, tmp_path: Path) -> Path:
    """A prompts.db built from a Claude history and an Antigravity root."""
    sessions = parse_history(tmp_history)
    sessions.update(parse_antigravity_sessions(tmp_antigravity))
    db_path = tmp_path / "mixed.db"
    build_database(sessions, {sid: f"fake/{sid}.md" for sid in sessions}, db_path)
    return db_path


class TestAntigravityInSearch:
    def test_badge_is_distinct(self):
        badges = {_source_badge(s) for s in ("claude-code", "codex", "antigravity")}
        assert len(badges) == 3
        assert "ag" in _source_badge("antigravity")

    def test_filter_antigravity_only(self, mixed_db: Path):
        lines = _build_conversation_lines(sqlite3.connect(str(mixed_db)), source="antigravity")
        assert lines
        assert all(_source_badge("antigravity") in line for line in lines)

    def test_source_flag_accepts_antigravity(self):
        args = build_parser().parse_args(["_fzf-lines", "--source", "antigravity"])
        assert args.source == "antigravity"

    def test_ctrl_s_cycles_through_antigravity(self, mixed_db: Path):
        bindings = _build_transform_bindings("pv", mixed_db)
        script = next(b for b in bindings if b.startswith("ctrl-s"))
        assert "--source antigravity" in script
        assert "[ag]" in script

    def test_newer_antigravity_conversation_triggers_sync(self, tmp_path, monkeypatch):
        root = tmp_path / "antigravity"
        (root / "conversations").mkdir(parents=True)
        (root / "conversations" / "c.db-wal").write_bytes(b"")
        db = tmp_path / "prompts.db"
        db.write_text("")
        old = time.time() - 100
        os.utime(db, (old, old))
        monkeypatch.setenv("PROMPTVAULT_HISTORY", str(tmp_path / "nope.jsonl"))
        monkeypatch.setenv("PROMPTVAULT_ANTIGRAVITY", str(root))
        fake_module = MagicMock()
        monkeypatch.setitem(sys.modules, "promptvault.sync", fake_module)

        _auto_sync_if_stale(db)

        fake_module.main.assert_called_once_with(quiet=True)
