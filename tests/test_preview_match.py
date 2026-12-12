"""Tests for search preview match jumping, ANSI-aware highlighting, and open-at-match."""

from __future__ import annotations

import re
import sqlite3
from pathlib import Path

import pytest

from promptvault.search import (
    HIGHLIGHT_END,
    HIGHLIGHT_START,
    _build_editor_cmd,
    _build_prompt_lines,
    _dispatch_hidden_command,
    _highlight_ansi_line,
    _locate_match,
    _parse_markdown_preview,
    _render_preview,
    _run_fzf,
    build_parser,
)

ANSI_RE = re.compile(r"\x1b\[[0-9;]*m")


def _strip_ansi(text: str) -> str:
    return ANSI_RE.sub("", text)


def _sample_conversation_md(tmp_path: Path) -> Path:
    """Create a realistic vault markdown file with 4 prompts, including one long prompt."""
    long_filler = "\n".join(f"filler line {i} about unrelated stuff" for i in range(1, 15))
    content = (
        "---\n"
        "session_id: sess-preview-1\n"
        "project: /Users/dev/logfire-project\n"
        "started: 2026-01-10T10:00:00\n"
        "ended: 2026-01-10T10:30:00\n"
        "prompt_count: 4\n"
        "source: claude-code\n"
        "tags:\n"
        "  - claude-code\n"
        "  - promptvault\n"
        "---\n"
        "\n"
        "# Setup initial project\n"
        "\n"
        "**Project:** `/Users/dev/logfire-project`\n"
        "**Duration:** 2026-01-10 10:00 - 10:30 (30 min)\n"
        "**Prompts:** 4\n"
        "\n"
        "---\n"
        "\n"
        "## Prompt 1 — 10:00:00\n"
        "\n"
        "Check auth middleware setup\n"
        "\n"
        "## Prompt 2 — 10:10:00\n"
        "\n"
        "Run /best-pr review and debug the flaky worker\n"
        "\n"
        "## Prompt 3 — 10:20:00\n"
        "\n"
        f"{long_filler}\n"
        "Configure logfire authentication exporter here\n"
        "trailing context line\n"
        "\n"
        "## Prompt 4 — 10:30:00\n"
        "\n"
        "Refresh the auth token before calling the API\n"
    )
    md_file = tmp_path / "2026-01-10__sess-pre__setup.md"
    md_file.write_text(content, encoding="utf-8")
    return md_file


class TestParseMarkdownPreview:
    def test_extracts_header_and_strips_frontmatter(self, tmp_path: Path):
        md_file = _sample_conversation_md(tmp_path)
        title, meta, body_lines, body_start_line = _parse_markdown_preview(
            md_file.read_text(encoding="utf-8")
        )
        assert title == "# Setup initial project"
        assert "**Project:**" in meta
        assert "**Duration:**" in meta
        assert "**Prompts:** 4" in meta
        assert body_lines[0].startswith("## Prompt 1")
        assert not any("session_id:" in line for line in body_lines)
        # Verify raw file line mapping matches the actual line in the file
        raw_lines = md_file.read_text(encoding="utf-8").splitlines()
        assert raw_lines[body_start_line - 1] == body_lines[0]


class TestLocateMatch:
    def test_single_keyword_ignores_frontmatter_and_jumps_to_prompt(self, tmp_path: Path):
        md_file = _sample_conversation_md(tmp_path)
        raw_lines = md_file.read_text(encoding="utf-8").splitlines()
        _, _, body_lines, body_start_line = _parse_markdown_preview("\n".join(raw_lines))

        # "logfire" appears in frontmatter project path AND in Prompt 3 body
        match = _locate_match(body_lines, body_start_line, "logfire")
        assert match.matched_prompts == [3]
        assert "logfire" in raw_lines[match.file_line - 1].lower()
        # Because the match is 15 lines below "## Prompt 3", preview scroll should sit
        # 2 lines above the matched line so the match is immediately visible.
        preview_body_idx = match.preview_scroll_line - 4
        assert "filler line 13" in body_lines[preview_body_idx]

    def test_multi_word_prefers_prompt_matching_all_tokens(self, tmp_path: Path):
        md_file = _sample_conversation_md(tmp_path)
        raw_lines = md_file.read_text(encoding="utf-8").splitlines()
        _, _, body_lines, body_start_line = _parse_markdown_preview("\n".join(raw_lines))

        # Prompt 1 has only "auth"; Prompt 4 has BOTH "auth" and "token"
        match = _locate_match(body_lines, body_start_line, "auth token")
        assert match.best_prompt == 4
        assert match.matched_prompts == [1, 4]
        assert "auth token" in raw_lines[match.file_line - 1].lower()
        # Match is right below "## Prompt 4", so preview scroll lands on the heading
        preview_body_idx = match.preview_scroll_line - 4
        assert body_lines[preview_body_idx].startswith("## Prompt 4")

    def test_hyphenated_and_slash_query(self, tmp_path: Path):
        md_file = _sample_conversation_md(tmp_path)
        raw_lines = md_file.read_text(encoding="utf-8").splitlines()
        _, _, body_lines, body_start_line = _parse_markdown_preview("\n".join(raw_lines))

        match = _locate_match(body_lines, body_start_line, "/best-pr")
        assert match.best_prompt == 2
        assert "best-pr" in raw_lines[match.file_line - 1].lower()

    def test_prefix_query_matches_word_start(self, tmp_path: Path):
        md_file = _sample_conversation_md(tmp_path)
        raw_lines = md_file.read_text(encoding="utf-8").splitlines()
        _, _, body_lines, body_start_line = _parse_markdown_preview("\n".join(raw_lines))

        match = _locate_match(body_lines, body_start_line, "authenti")
        assert match.best_prompt == 3
        assert "authentication" in raw_lines[match.file_line - 1].lower()

    def test_synonym_fallback_when_exact_word_absent(self, tmp_path: Path):
        md_file = _sample_conversation_md(tmp_path)
        raw_lines = md_file.read_text(encoding="utf-8").splitlines()
        _, _, body_lines, body_start_line = _parse_markdown_preview("\n".join(raw_lines))

        # "fix" is not in file, but synonym "debug" is in Prompt 2
        match = _locate_match(body_lines, body_start_line, "fix")
        assert match.best_prompt == 2
        assert "debug" in raw_lines[match.file_line - 1].lower()

    def test_prompt_seq_targets_exact_prompt_even_without_query(self, tmp_path: Path):
        md_file = _sample_conversation_md(tmp_path)
        raw_lines = md_file.read_text(encoding="utf-8").splitlines()
        _, _, body_lines, body_start_line = _parse_markdown_preview("\n".join(raw_lines))

        match = _locate_match(body_lines, body_start_line, "", prompt_seq=2)
        assert match.best_prompt == 2
        preview_body_idx = match.preview_scroll_line - 4
        assert body_lines[preview_body_idx].startswith("## Prompt 2")
        assert raw_lines[match.file_line - 1].startswith("## Prompt 2")


class TestHighlightAnsiLine:
    def test_highlights_plain_text(self):
        pat = re.compile(r"logfire", re.IGNORECASE)
        out = _highlight_ansi_line("Configure Logfire exporter", pat)
        assert f"{HIGHLIGHT_START}Logfire{HIGHLIGHT_END}" in out
        assert _strip_ansi(out) == "Configure Logfire exporter"

    def test_never_matches_inside_ansi_escape_codes(self):
        # "38" appears inside \x1b[38;2;255;255;255m — must NOT be highlighted!
        styled = "\x1b[38;2;255;255;255mhello world\x1b[0m"
        pat = re.compile(r"38")
        out = _highlight_ansi_line(styled, pat)
        assert out == styled

    def test_preserves_surrounding_bat_colors_after_highlight(self):
        color = "\x1b[38;2;166;227;161m"
        styled = f"{color}before target after\x1b[0m"
        pat = re.compile(r"target")
        out = _highlight_ansi_line(styled, pat)
        assert f"{HIGHLIGHT_START}target{HIGHLIGHT_END}{color} after" in out
        assert _strip_ansi(out) == "before target after"

    def test_highlights_match_spanning_ansi_segments(self):
        styled = "\x1b[31mbest\x1b[0m-\x1b[32mpr\x1b[0m done"
        pat = re.compile(r"best-pr")
        out = _highlight_ansi_line(styled, pat)
        assert f"{HIGHLIGHT_START}best-pr{HIGHLIGHT_END}" in out
        assert _strip_ansi(out) == "best-pr done"


class TestRenderPreview:
    def test_missing_file_returns_not_found(self, tmp_path: Path):
        text, scroll_line = _render_preview(tmp_path / "missing.md", query="foo")
        assert "File not found" in text
        assert scroll_line == 1

    def test_highlights_query_even_with_bat_and_shows_match_summary(
        self, tmp_path: Path, monkeypatch: pytest.MonkeyPatch
    ):
        md_file = _sample_conversation_md(tmp_path)
        text, scroll_line = _render_preview(md_file, query="auth token")
        lines = text.splitlines()
        # 3 pinned header lines
        assert lines[0] == "# Setup initial project"
        assert "2 matches" in _strip_ansi(lines[1])
        assert "#1" in _strip_ansi(lines[1]) and "#4" in _strip_ansi(lines[1])
        assert lines[2] == "---"
        # No YAML frontmatter leaked
        assert not any("session_id:" in _strip_ansi(ln) for ln in lines)
        # Highlighted token present in body
        assert f"{HIGHLIGHT_START}auth{HIGHLIGHT_END}" in text
        assert f"{HIGHLIGHT_START}token{HIGHLIGHT_END}" in text
        # Scroll line points to Prompt 4
        assert "## Prompt 4" in _strip_ansi(lines[scroll_line - 1])

    def test_fallback_without_bat_still_highlights_and_scrolls(
        self, tmp_path: Path, monkeypatch: pytest.MonkeyPatch
    ):
        monkeypatch.setattr("promptvault.search.shutil.which", lambda name: None)
        md_file = _sample_conversation_md(tmp_path)
        text, scroll_line = _render_preview(md_file, query="logfire")
        assert f"{HIGHLIGHT_START}logfire{HIGHLIGHT_END}" in text
        lines = text.splitlines()
        assert scroll_line > 4
        assert "filler line 13" in _strip_ansi(lines[scroll_line - 1])

    def test_inline_scroll_slices_body_for_legacy_fzf(
        self, tmp_path: Path, monkeypatch: pytest.MonkeyPatch
    ):
        monkeypatch.setattr("promptvault.search.shutil.which", lambda name: None)
        md_file = _sample_conversation_md(tmp_path)
        text, _ = _render_preview(md_file, query="auth token", inline_scroll=True)
        lines = [_strip_ansi(ln) for ln in text.splitlines()]
        # Header stays pinned in first 3 lines; body starts directly at Prompt 4
        assert lines[0] == "# Setup initial project"
        assert lines[2] == "---"
        assert lines[3].startswith("## Prompt 4")


class TestBuildEditorCmd:
    def test_less_with_query_jumps_and_highlights(self, tmp_path: Path):
        md_file = _sample_conversation_md(tmp_path)
        cmd = _build_editor_cmd("less", md_file, query="auth token")
        assert cmd[0] == "less"
        assert "-I" in cmd
        assert "-j" in cmd
        assert str(md_file) == cmd[-1]
        plus_arg = next(a for a in cmd if a.startswith("+/"))
        assert "auth" in plus_arg and "token" in plus_arg
        assert plus_arg.endswith("g")

    def test_less_without_query_stays_plain(self, tmp_path: Path):
        md_file = _sample_conversation_md(tmp_path)
        cmd = _build_editor_cmd("less", md_file, query="")
        assert cmd == ["less", str(md_file)]

    def test_vim_and_nvim_jump_to_line_and_highlight(self, tmp_path: Path):
        md_file = _sample_conversation_md(tmp_path)
        for ed in ("vim", "nvim"):
            cmd = _build_editor_cmd(ed, md_file, query="logfire")
            assert cmd[0] == ed
            assert any(a.startswith("+") and a[1:].isdigit() for a in cmd)
            assert "-c" in cmd
            assert any("hlsearch" in a and "logfire" in a for a in cmd)
            assert cmd[-1] == str(md_file)

    def test_nano_and_code_jump_to_line(self, tmp_path: Path):
        md_file = _sample_conversation_md(tmp_path)
        nano_cmd = _build_editor_cmd("nano", md_file, query="logfire")
        assert nano_cmd[0] == "nano"
        assert nano_cmd[1].startswith("+") and nano_cmd[1][1:].isdigit()
        assert nano_cmd[-1] == str(md_file)

        code_cmd = _build_editor_cmd("code --wait", md_file, query="logfire")
        assert code_cmd[:3] == ["code", "--wait", "-g"]
        assert re.fullmatch(rf"{re.escape(str(md_file))}:\d+", code_cmd[3])

    def test_unknown_editor_falls_back_safely(self, tmp_path: Path):
        md_file = _sample_conversation_md(tmp_path)
        cmd = _build_editor_cmd("my-viewer", md_file, query="logfire")
        assert cmd == ["my-viewer", str(md_file)]


class TestPromptLinesAndHiddenPreviewCommands:
    def test_prompt_lines_include_seq_as_fourth_field(self, tmp_path: Path):
        db_path = tmp_path / "prompts.db"
        conn = sqlite3.connect(str(db_path))
        conn.execute(
            "CREATE TABLE conversations (session_id TEXT PRIMARY KEY, name TEXT, "
            "display_name TEXT, project TEXT, start_ts INT, end_ts INT, prompt_count INT, "
            "md_path TEXT, source TEXT)"
        )
        conn.execute(
            "CREATE TABLE prompts (id INTEGER PRIMARY KEY, session_id TEXT, "
            "prompt_text TEXT, timestamp INT, project TEXT, seq INT)"
        )
        conn.execute(
            "CREATE VIRTUAL TABLE prompts_fts USING fts5(prompt_text, content=prompts, content_rowid=id)"
        )
        conn.execute(
            "INSERT INTO conversations VALUES ('s1', 'c1', 'Conv 1', '/p', 1000, 2000, 2, 'a.md', 'claude-code')"
        )
        conn.execute("INSERT INTO prompts VALUES (1, 's1', 'first prompt', 1000, '/p', 1)")
        conn.execute("INSERT INTO prompts VALUES (2, 's1', 'second logfire prompt', 2000, '/p', 2)")
        conn.execute("INSERT INTO prompts_fts(prompts_fts) VALUES('rebuild')")
        conn.commit()

        lines_all = _build_prompt_lines(conn)
        assert any(ln.split("\t")[3] == "2" for ln in lines_all)

        lines_q = _build_prompt_lines(conn, "logfire")
        assert len(lines_q) == 1
        fields = lines_q[0].split("\t")
        assert fields[0] == "a.md"
        assert fields[2] == "s1"
        assert fields[3] == "2"
        conn.close()

    def test_hidden_preview_and_offset_commands_handle_leading_dash_query(
        self, tmp_path: Path, capsys: pytest.CaptureFixture[str]
    ):
        md_file = _sample_conversation_md(tmp_path)
        parser = build_parser()

        args_offset = parser.parse_args(
            [
                "_fzf-preview-offset",
                f"--vault={tmp_path}",
                f"--file={md_file.name}",
                "--query=-logfire",
                "--seq=",
            ]
        )
        assert _dispatch_hidden_command(args_offset, tmp_path / "prompts.db")
        out_offset = capsys.readouterr().out.strip()
        assert int(out_offset) > 4

        args_preview = parser.parse_args(
            [
                "_fzf-preview",
                f"--vault={tmp_path}",
                f"--file={md_file.name}",
                "--query=logfire",
                "--seq=",
            ]
        )
        assert _dispatch_hidden_command(args_preview, tmp_path / "prompts.db")
        out_preview = capsys.readouterr().out
        assert f"{HIGHLIGHT_START}logfire{HIGHLIGHT_END}" in out_preview

    def test_run_fzf_wires_preview_scroll_transform_and_open_binding(
        self, tmp_path: Path, monkeypatch: pytest.MonkeyPatch
    ):
        captured: list[str] = []

        def fake_run(cmd, **kwargs):
            captured.extend(cmd)

        monkeypatch.setattr("promptvault.search.subprocess.run", fake_run)
        monkeypatch.setattr("promptvault.search._fzf_version", lambda: (0, 70, 0))
        monkeypatch.setenv("EDITOR", "less")

        db_path = tmp_path / "prompts.db"
        conn = sqlite3.connect(str(db_path))
        conn.execute(
            "CREATE TABLE conversations (session_id TEXT PRIMARY KEY, name TEXT, "
            "display_name TEXT, project TEXT, start_ts INT, end_ts INT, prompt_count INT, "
            "md_path TEXT, source TEXT)"
        )
        conn.commit()
        conn.close()

        _run_fzf(["a.md\tvisible\ts1"], tmp_path, db_path=db_path)
        bind_args = [captured[i + 1] for i, v in enumerate(captured) if v == "--bind"]
        preview_arg = captured[captured.index("--preview") + 1]

        assert "_fzf-preview" in preview_arg
        assert any("focus,result:transform:" in b and "_fzf-preview-offset" in b for b in bind_args)
        assert any("FZF_PREVIEW_LINES" in b for b in bind_args)
        assert any("enter:execute(" in b and "_fzf-open" in b for b in bind_args)
        assert any("ctrl-o:become(" in b and "_fzf-open" in b for b in bind_args)
