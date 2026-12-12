"""CLI search over the promptvault SQLite database."""

from __future__ import annotations

import argparse
import os
import re
import shlex
import shutil
import sqlite3
import subprocess
import sys
import time
from dataclasses import dataclass
from datetime import datetime, timedelta, timezone
from pathlib import Path

from promptvault import __version__
from promptvault.sync import antigravity_roots, codex_paths

DEFAULT_DB_PATH = Path.home() / ".claude" / "prompt-library" / "prompts.db"
DEFAULT_VAULT_DIR = Path.home() / ".claude" / "prompt-library" / "vault"

# Exclude bare slash commands ("/help", "/plugins") while keeping "/skill <args>" prompts.
_SQL_NOT_BARE_SLASH = (
    "NOT (TRIM(p.prompt_text) GLOB '/[a-z]*' "
    "AND TRIM(p.prompt_text) NOT LIKE '% %' "
    "AND TRIM(p.prompt_text) NOT LIKE '%' || char(10) || '%')"
)

# Synonym map for FTS query expansion — broadens recall for common intent words
SYNONYMS: dict[str, list[str]] = {
    "test": ["test", "pytest", "unittest", "testing"],
    "fix": ["fix", "bug", "patch", "repair", "debug"],
    "add": ["add", "create", "implement", "new", "feature"],
    "refactor": ["refactor", "restructure", "reorganize", "clean"],
    "deploy": ["deploy", "release", "ship", "publish"],
}

# ANSI colors for result lines (in-band formatting, interpreted by fzf --ansi)
BOLD = "\033[1m"
DIM = "\033[2m"
CYAN = "\033[36m"
GREEN = "\033[32m"
YELLOW = "\033[33m"
RESET = "\033[0m"
# 24-bit Catppuccin Mocha-inspired accent for project column
LAVENDER = "\033[38;2;180;190;254m"
# 24-bit green for bookmarked star (matches fzf marker color)
GREEN_24 = "\033[38;2;166;227;161m"
# 24-bit agent-source badges: Mauve = Claude Code, Peach = Codex, Blue = Antigravity
MAUVE = "\033[38;2;203;166;247m"
PEACH = "\033[38;2;250;179;135m"
BLUE = "\033[38;2;137;180;250m"
# High-contrast match highlight: bold dark text on Catppuccin Peach background
HIGHLIGHT_START = "\033[1;30;48;2;250;179;135m"
HIGHLIGHT_END = RESET

_ANSI_SGR_RE = re.compile(r"\x1b\[[0-9;]*m")
_PROMPT_HEADING_RE = re.compile(r"^## Prompt (\d+)\b")
_PREVIEW_WINDOW_BASE = "down:40%:wrap:~3"


def _source_badge(source: str) -> str:
    """Compact colored agent badge (cc = Claude Code, cx = Codex, ag = Antigravity)."""
    if source == "codex":
        return f"{PEACH}cx{RESET}"
    if source == "antigravity":
        return f"{BLUE}ag{RESET}"
    return f"{MAUVE}cc{RESET}"


# ---------------------------------------------------------------------------
# Tags database — separate from prompts.db to survive sync rebuilds
# ---------------------------------------------------------------------------


def _get_tags_db(db_path: Path) -> sqlite3.Connection:
    """Open (or create) tags.db alongside the given prompts.db path."""
    tags_path = db_path.parent / "tags.db"
    conn = sqlite3.connect(str(tags_path))
    conn.execute(
        """CREATE TABLE IF NOT EXISTS tags (
            session_id TEXT NOT NULL,
            tag TEXT NOT NULL,
            created_ts INTEGER NOT NULL,
            PRIMARY KEY (session_id, tag)
        )"""
    )
    conn.execute("CREATE INDEX IF NOT EXISTS idx_tags_tag ON tags(tag)")
    conn.commit()
    return conn


def _tag_session(conn: sqlite3.Connection, session_id: str, tag: str) -> None:
    """Add a tag to a session. Idempotent — ignores duplicates."""
    conn.execute(
        "INSERT OR IGNORE INTO tags (session_id, tag, created_ts) VALUES (?, ?, ?)",
        (session_id, tag, int(time.time())),
    )
    conn.commit()


def _toggle_tag(conn: sqlite3.Connection, session_id: str, tag: str) -> None:
    """Toggle a tag: add if absent, remove if present."""
    exists = conn.execute(
        "SELECT 1 FROM tags WHERE session_id = ? AND tag = ?",
        (session_id, tag),
    ).fetchone()
    if exists:
        _untag_session(conn, session_id, tag)
    else:
        _tag_session(conn, session_id, tag)


def _untag_session(conn: sqlite3.Connection, session_id: str, tag: str) -> None:
    """Remove a tag from a session. No-op if tag doesn't exist."""
    conn.execute(
        "DELETE FROM tags WHERE session_id = ? AND tag = ?",
        (session_id, tag),
    )
    conn.commit()


def _get_tagged_sessions(conn: sqlite3.Connection, tag: str) -> list[str]:
    """Return session IDs that have the given tag."""
    rows = conn.execute(
        "SELECT session_id FROM tags WHERE tag = ? ORDER BY created_ts DESC",
        (tag,),
    ).fetchall()
    return [r[0] for r in rows]


def _auto_sync_if_stale(db_path: Path):
    """Run sync if any source (Claude, Codex or Antigravity history) is newer than the DB."""
    history_path = Path(
        os.environ.get("PROMPTVAULT_HISTORY", str(Path.home() / ".claude" / "history.jsonl"))
    )
    codex_dir, codex_home = codex_paths()
    source_mtime = 0.0
    if history_path.exists():
        source_mtime = max(source_mtime, history_path.stat().st_mtime)
    if codex_dir.exists():
        source_mtime = max(
            source_mtime,
            max((p.stat().st_mtime for p in codex_dir.glob("**/rollout-*.jsonl")), default=0.0),
        )
    if codex_home is not None and codex_home.is_dir():
        codex_files = (
            list(codex_home.glob("thread_history_*.sqlite*"))
            + list(codex_home.glob("state_*.sqlite*"))
            + ([codex_home / "history.jsonl"] if (codex_home / "history.jsonl").is_file() else [])
        )
        source_mtime = max(
            source_mtime,
            max((p.stat().st_mtime for p in codex_files), default=0.0),
        )
    for root in antigravity_roots():
        # New steps land in the -wal file first, so it counts as a source change too.
        source_mtime = max(
            source_mtime,
            max((p.stat().st_mtime for p in root.glob("conversations/*.db*")), default=0.0),
        )
    if source_mtime == 0.0:
        return
    needs_sync = not db_path.exists() or source_mtime > db_path.stat().st_mtime
    if needs_sync:
        from promptvault.sync import main as sync_main

        print(f"{DIM}Syncing...{RESET}", file=sys.stderr, end=" ", flush=True)
        sync_main(quiet=True)
        print(f"{DIM}done.{RESET}", file=sys.stderr)


def get_db(db_path: Path) -> sqlite3.Connection:
    _auto_sync_if_stale(db_path)
    if not db_path.exists():
        print(f"Error: database not found at {db_path}", file=sys.stderr)
        print("Run 'promptvault-sync' first to build the database.", file=sys.stderr)
        sys.exit(1)
    return sqlite3.connect(str(db_path))


def ts_to_str(ts_ms: int) -> str:
    return datetime.fromtimestamp(ts_ms / 1000, tz=timezone.utc).strftime("%Y-%m-%d %H:%M")


def ts_to_short(ts_ms: int) -> str:
    return datetime.fromtimestamp(ts_ms / 1000, tz=timezone.utc).strftime("%m-%d %H:%M")


def clean_prompt_text(text: str) -> str:
    """Clean prompt text for display: collapse whitespace, strip markers."""
    text = re.sub(r"\[Pasted text #\d+[^\]]*\]", "", text)
    # Count images before removing
    image_count = len(re.findall(r"\[Image #\d+[^\]]*\]", text))
    text = re.sub(r"\[Image #\d+[^\]]*\]", "", text)
    text = re.sub(r"\s+", " ", text).strip()
    # If only images remain, show a label
    if not text and image_count:
        return f"(image{'s' if image_count > 1 else ''})"
    return text


def truncate(text: str, max_len: int = 120) -> str:
    text = clean_prompt_text(text)
    if not text:
        return "(empty)"
    return text[:max_len] + "..." if len(text) > max_len else text


# ---------------------------------------------------------------------------
# fzf interactive mode
# ---------------------------------------------------------------------------


def has_fzf() -> bool:
    return shutil.which("fzf") is not None


def _clipboard_cmd() -> str | None:
    """Detect the system clipboard copy command.

    Priority: pbcopy (macOS) > wl-copy (Wayland) > xclip (X11) > xsel (X11 fallback).
    Returns None if no clipboard tool is found.
    """
    if shutil.which("pbcopy"):
        return "pbcopy"
    if os.environ.get("WAYLAND_DISPLAY") and shutil.which("wl-copy"):
        return "wl-copy"
    if shutil.which("xclip"):
        return "xclip -selection clipboard"
    if shutil.which("xsel"):
        return "xsel --clipboard --input"
    return None


def _fzf_version() -> tuple[int, ...]:
    """Parse fzf version. Returns (0, 0, 0) on failure."""
    try:
        out = subprocess.run(["fzf", "--version"], capture_output=True, text=True).stdout
        match = re.match(r"(\d+)\.(\d+)\.(\d+)", out.strip())
        return tuple(int(x) for x in match.groups()) if match else (0, 0, 0)
    except FileNotFoundError:
        return (0, 0, 0)


def _short_title(text: str, max_words: int = 4) -> str:
    """Shorten a title to max_words, capped at 35 chars."""
    text = clean_prompt_text(text)
    words = text.split()[:max_words]
    title = " ".join(words)
    if len(title) > 35:
        title = title[:33] + ".."
    return title


def _short_project(project: str) -> str:
    """Shorten project path to a readable name. Home dir → ~."""
    if not project:
        return "~"
    name = Path(project).name
    home_name = Path.home().name
    if name == home_name:
        return "~"
    max_len = 20
    if len(name) > max_len:
        return name[: max_len - 1] + "…"
    return name


def _date_range_to_epoch_ms(preset: str) -> int:
    """Convert a date range preset to a start-of-period epoch timestamp in ms.

    Presets: 'today' (start of today), 'week' (7 days ago), 'month' (30 days ago).
    """
    now = datetime.now(tz=timezone.utc)
    if preset == "today":
        start = now.replace(hour=0, minute=0, second=0, microsecond=0)
    elif preset == "week":
        start = (now - timedelta(days=7)).replace(hour=0, minute=0, second=0, microsecond=0)
    elif preset == "month":
        start = (now - timedelta(days=30)).replace(hour=0, minute=0, second=0, microsecond=0)
    else:
        return 0
    return int(start.timestamp() * 1000)


def _build_conversation_lines(
    conn: sqlite3.Connection,
    query: str | None = None,
    project: str | None = None,
    date_range: str | None = None,
    tag: str | None = None,
    source: str | None = None,
    db_path: Path | None = None,
) -> list[str]:
    """Build conversation lines for fzf. Format: 'md_path\\tdate  Np  project  title\\tsession_id'.

    Optional filters:
    - project: partial match on conversation project path
    - date_range: 'today', 'week', or 'month' preset
    - tag: filter to sessions with this tag (requires db_path for tags.db)
    - source: exact match on agent source ('claude-code', 'codex' or 'antigravity')
    """
    if query:
        # Find conversations that contain matching prompts
        session_ids = _fts_session_ids(conn, query)
        if not session_ids:
            return []
        placeholders = ",".join("?" * len(session_ids))
        where = f"session_id IN ({placeholders})"
        params: list = list(session_ids)
    else:
        where = "prompt_count > 0"
        params = []

    # Apply optional filters
    if project:
        where += " AND project LIKE ?"
        params.append(f"%{project}%")
    if date_range:
        ts_ms = _date_range_to_epoch_ms(date_range)
        where += " AND start_ts >= ?"
        params.append(ts_ms)
    if tag and db_path:
        tagged_ids = _get_tagged_sessions(_get_tags_db(db_path), tag)
        if not tagged_ids:
            return []
        tag_placeholders = ",".join("?" * len(tagged_ids))
        where += f" AND session_id IN ({tag_placeholders})"
        params.extend(tagged_ids)
    if source:
        where += " AND source = ?"
        params.append(source)

    rows = conn.execute(
        f"""
        SELECT session_id, COALESCE(display_name, name), project, start_ts, end_ts,
               prompt_count, md_path, source
        FROM conversations
        WHERE {where}
        ORDER BY start_ts DESC
        """,
        params,
    ).fetchall()

    # Load favorites to show ★ marker
    fav_ids: set[str] = set()
    if db_path:
        try:
            fav_ids = set(_get_tagged_sessions(_get_tags_db(db_path), "bookmarked"))
        except Exception:
            pass

    lines = []
    for sid, display_name, project, start_ts, _end_ts, prompt_count, md_path, source in rows:
        proj = _short_project(project)
        date_str = ts_to_short(start_ts)
        title = _short_title(display_name)
        badge = _source_badge(source)
        # Color the star green when bookmarked; keep padding space when not
        star_colored = f"{GREEN_24}★{RESET} " if sid in fav_ids else "  "
        proj_colored = f"{LAVENDER}{proj:16s}{RESET}"
        # Field 1: md_path (hidden), Field 2: visible display, Field 3: session_id (hidden, for tags)
        line = (
            f"{md_path}\t"
            f"{star_colored}{DIM}{date_str}  {prompt_count:2d}p{RESET}  {badge}  "
            f"{proj_colored}  {title}"
            f"\t{sid}"
        )
        lines.append(line)
    return lines


def _fts_search_prompt_rows(conn: sqlite3.Connection, query: str, limit: int = 500) -> list:
    """FTS5 search returning prompt rows including session_id and seq for prompt-mode fzf."""
    sql = """
        SELECT p.prompt_text, p.timestamp, p.project, COALESCE(c.display_name, c.name), c.md_path,
               c.source, bm25(prompts_fts) AS rank, p.session_id, p.seq
        FROM prompts_fts
        JOIN prompts p ON prompts_fts.rowid = p.id
        JOIN conversations c ON p.session_id = c.session_id
        WHERE prompts_fts MATCH ?
        ORDER BY rank
        LIMIT ?
    """
    fts_query = _fts_prepare_query(query)
    try:
        rows = conn.execute(sql, (fts_query, limit)).fetchall()
        if not rows:
            words = _fts_tokenize(query)
            if len(words) > 1:
                or_query = " OR ".join(w + "*" for w in words)
                rows = conn.execute(sql, (or_query, limit)).fetchall()
        return rows
    except sqlite3.OperationalError:
        return []


def _build_prompt_lines(conn: sqlite3.Connection, query: str | None = None) -> list[str]:
    """Build individual prompt lines for fzf.

    Format: 'md_path\\tMM-DD HH:MM  badge  project  prompt\\tsession_id\\tseq'.
    If query is provided, uses FTS search for BM25-ranked results.
    Otherwise returns recent prompts (excluding slash commands and image-only entries).
    """
    if query and query.strip():
        rows = _fts_search_prompt_rows(conn, query, limit=500)
    else:
        rows = conn.execute(
            f"""
            SELECT p.prompt_text, p.timestamp, p.project,
                   COALESCE(c.display_name, c.name), c.md_path, c.source, 0 as rank,
                   p.session_id, p.seq
            FROM prompts p
            JOIN conversations c ON p.session_id = c.session_id
            WHERE {_SQL_NOT_BARE_SLASH}
              AND p.prompt_text NOT GLOB '[[]Image #[0-9]*[]]'
              AND LENGTH(TRIM(p.prompt_text)) > 0
            ORDER BY p.timestamp DESC
            LIMIT 500
            """,
        ).fetchall()

    lines = []
    for prompt_text, ts, project, _conv_name, md_path, source, _rank, sid, seq in rows:
        proj = _short_project(project)
        date_str = ts_to_short(ts)
        prompt_short = truncate(prompt_text, max_len=80)
        badge = _source_badge(source)
        proj_colored = f"{LAVENDER}{proj:16s}{RESET}"
        line = (
            f"{md_path}\t{DIM}{date_str}{RESET}  {badge}  {proj_colored}  {prompt_short}"
            f"\t{sid}\t{seq}"
        )
        lines.append(line)
    return lines


_FTS_STRIP_RE = re.compile(r'["+*()^~:/]')


def _fts_tokenize(query: str) -> list[str]:
    """Split query into clean FTS5 tokens.

    Hyphens act as word separators (e.g. "best-practices" → ["best", "practices"]).
    Other FTS5 special characters are stripped entirely.
    """
    # Replace hyphens with spaces first (word separator), then strip remaining specials
    normalized = query.replace("-", " ")
    cleaned = _FTS_STRIP_RE.sub("", normalized)
    return cleaned.split()


def _fts_prepare_query(query: str) -> str:
    """Prepare query for FTS5: expand synonyms and add prefix wildcard.

    Words matching SYNONYMS keys are expanded to OR groups for broader recall.
    The last word gets a prefix wildcard for typeahead matching.
    FTS5 special characters are sanitized to prevent syntax errors.
    """
    words = _fts_tokenize(query)
    if not words:
        return ""
    parts: list[str] = []
    for i, word in enumerate(words):
        lower = word.lower()
        is_last = i == len(words) - 1
        if lower in SYNONYMS:
            syns = SYNONYMS[lower]
            if is_last:
                expanded = " OR ".join(s + "*" for s in syns)
            else:
                expanded = " OR ".join(syns)
            parts.append(f"({expanded})")
        else:
            parts.append(word + "*" if is_last else word)
    return " ".join(parts)


def _fts_session_ids(conn: sqlite3.Connection, query: str) -> list[str]:
    """Get unique session IDs matching the FTS query."""
    sql = """
        SELECT DISTINCT p.session_id
        FROM prompts_fts
        JOIN prompts p ON prompts_fts.rowid = p.id
        WHERE prompts_fts MATCH ?
        LIMIT 500
    """
    fts_query = _fts_prepare_query(query)
    try:
        ids = [r[0] for r in conn.execute(sql, (fts_query,)).fetchall()]
        if not ids:
            words = _fts_tokenize(query)
            if len(words) > 1:
                or_query = " OR ".join(w + "*" for w in words)
                ids = [r[0] for r in conn.execute(sql, (or_query,)).fetchall()]
        return ids
    except sqlite3.OperationalError:
        return []


@dataclass(frozen=True)
class MatchInfo:
    """Location and highlight metadata for a search query inside a conversation file."""

    preview_scroll_line: int
    file_line: int
    best_prompt: int | None
    matched_prompts: list[int]
    highlight_re: re.Pattern[str] | None
    search_terms: list[str]


def _pv_bin() -> str:
    """Resolve the promptvault executable used by fzf subcommands."""
    return shutil.which("promptvault") or f"{sys.executable} -m promptvault.search"


def _parse_markdown_preview(text: str) -> tuple[str, str, list[str], int]:
    """Extract (title, metadata_line, body_lines, body_start_line) from vault markdown.

    Strips YAML frontmatter and top header lines so preview body starts at the first
    '## Prompt' heading while preserving the 1-based raw file line offset.
    """
    raw_lines = text.splitlines()
    in_frontmatter = bool(raw_lines and raw_lines[0].strip() == "---")
    title = ""
    meta_parts: list[str] = []
    body_start_idx: int | None = None
    last_header_sep_idx: int | None = None

    for idx, line in enumerate(raw_lines):
        if in_frontmatter:
            if idx > 0 and line.strip() == "---":
                in_frontmatter = False
            continue
        if line.startswith("## Prompt "):
            body_start_idx = idx
            break
        if not title and line.startswith("# "):
            title = line
        elif len(meta_parts) < 3 and re.match(r"^\*\*(Project|Duration|Prompts):?\*\*", line):
            meta_parts.append(line)
        elif line.strip() == "---":
            last_header_sep_idx = idx

    if body_start_idx is None:
        if last_header_sep_idx is not None:
            body_start_idx = last_header_sep_idx + 1
            while body_start_idx < len(raw_lines) and not raw_lines[body_start_idx].strip():
                body_start_idx += 1
        else:
            body_start_idx = 0

    return title, " ".join(meta_parts), raw_lines[body_start_idx:], body_start_idx + 1


def _token_regex_str(word: str, *, prefix: bool) -> str:
    """Match an FTS5 unicode61 token boundary (alphanumeric only, excluding underscore)."""
    escaped = re.escape(word)
    return rf"(?<![^\W_]){escaped}" if prefix else rf"(?<![^\W_]){escaped}(?![^\W_])"


def _build_match_patterns(
    query: str, text: str
) -> tuple[list[re.Pattern[str]], re.Pattern[str] | None, list[str]]:
    """Build per-token scoring regexes, a combined highlight regex, and matched literal terms."""
    tokens = _fts_tokenize(query)
    if not tokens:
        return [], None, []

    group_patterns: list[re.Pattern[str]] = []
    highlight_parts: list[str] = []
    search_terms: list[str] = []

    # Preserve hyphenated phrases (e.g. "best-pr" from "/best-pr") as continuous highlights.
    for raw_part in _FTS_STRIP_RE.sub("", query).split():
        if "-" in raw_part:
            phrase_re = re.compile(_token_regex_str(raw_part, prefix=True), re.IGNORECASE)
            if phrase_re.search(text):
                highlight_parts.append(phrase_re.pattern)

    for i, tok in enumerate(tokens):
        is_last = i == len(tokens) - 1
        exact_re = re.compile(_token_regex_str(tok, prefix=is_last), re.IGNORECASE)
        if exact_re.search(text):
            group_patterns.append(exact_re)
            highlight_parts.append(exact_re.pattern)
            search_terms.append(tok)
            continue

        # Fall back to SYNONYMS only when the user's exact token does not appear in this file.
        lower = tok.lower()
        matched_syns = [
            syn
            for syn in SYNONYMS.get(lower, [])
            if re.search(_token_regex_str(syn, prefix=is_last), text, re.IGNORECASE)
        ]
        if matched_syns:
            syn_pat = "|".join(_token_regex_str(s, prefix=is_last) for s in matched_syns)
            group_patterns.append(re.compile(f"(?:{syn_pat})", re.IGNORECASE))
            highlight_parts.append(f"(?:{syn_pat})")
            search_terms.extend(matched_syns)
            continue

        # Last-resort substring match so non-boundary hits still highlight.
        sub_re = re.compile(re.escape(tok), re.IGNORECASE)
        if sub_re.search(text):
            group_patterns.append(sub_re)
            highlight_parts.append(sub_re.pattern)
            search_terms.append(tok)

    if not highlight_parts:
        return [], None, []

    deduped_terms = list(dict.fromkeys(search_terms))
    combined = re.compile("|".join(highlight_parts), re.IGNORECASE)
    return group_patterns, combined, deduped_terms


def _split_prompt_sections(body_lines: list[str]) -> list[tuple[int | None, int, int]]:
    """Split preview body lines into (prompt_num, start_idx, end_idx) ranges."""
    starts: list[tuple[int, int]] = []
    for idx, line in enumerate(body_lines):
        m = _PROMPT_HEADING_RE.match(line)
        if m:
            starts.append((int(m.group(1)), idx))
    if not starts:
        return [(None, 0, len(body_lines))] if body_lines else []

    sections: list[tuple[int | None, int, int]] = []
    for i, (num, start_idx) in enumerate(starts):
        end_idx = starts[i + 1][1] if i + 1 < len(starts) else len(body_lines)
        sections.append((num, start_idx, end_idx))
    return sections


def _best_line_in_section(
    body_lines: list[str],
    start_idx: int,
    end_idx: int,
    patterns: list[re.Pattern[str]],
    *,
    has_heading: bool,
) -> int | None:
    """Return the 0-based body index of the line matching the most distinct patterns."""
    content_start = start_idx + 1 if has_heading else start_idx
    best_idx: int | None = None
    best_score = 0
    for idx in range(content_start, end_idx):
        line = body_lines[idx]
        score = sum(1 for p in patterns if p.search(line))
        if score > best_score:
            best_score = score
            best_idx = idx
    return best_idx


def _locate_match(
    body_lines: list[str],
    body_start_line: int,
    query: str,
    prompt_seq: int | None = None,
) -> MatchInfo:
    """Find the best matching prompt/line for scrolling preview and opening in editor."""
    sections = _split_prompt_sections(body_lines)
    patterns, highlight_re, search_terms = _build_match_patterns(query, "\n".join(body_lines))

    matched_prompts: list[int] = []
    best_section: tuple[int | None, int, int] | None = None
    best_section_score = 0

    if patterns:
        for num, start_idx, end_idx in sections:
            content_start = start_idx + 1 if num is not None else start_idx
            section_text = "\n".join(body_lines[content_start:end_idx])
            score = sum(1 for p in patterns if p.search(section_text))
            if score > 0:
                if num is not None:
                    matched_prompts.append(num)
                if score > best_section_score:
                    best_section_score = score
                    best_section = (num, start_idx, end_idx)

    # Prompt mode (ctrl-t): lock target section to the selected prompt seq.
    target_section = best_section
    if prompt_seq is not None:
        for sec in sections:
            if sec[0] == prompt_seq:
                target_section = sec
                break

    if target_section is None:
        return MatchInfo(1, 1, None, matched_prompts, highlight_re, search_terms)

    num, start_idx, end_idx = target_section
    best_line_idx = (
        _best_line_in_section(body_lines, start_idx, end_idx, patterns, has_heading=num is not None)
        if patterns
        else None
    )
    match_idx = best_line_idx if best_line_idx is not None else start_idx

    # Show the "## Prompt N" heading when the match sits close to it; otherwise 2 lines above.
    scroll_body_idx = start_idx if match_idx - start_idx <= 5 else max(start_idx, match_idx - 2)
    preview_scroll_line = 4 + scroll_body_idx  # 3 pinned header lines sit above body_lines
    file_line = body_start_line + match_idx
    return MatchInfo(
        preview_scroll_line, file_line, num, matched_prompts, highlight_re, search_terms
    )


def _highlight_ansi_line(line: str, pattern: re.Pattern[str]) -> str:
    """Highlight regex matches in an ANSI-styled line without corrupting escape sequences."""
    plain = _ANSI_SGR_RE.sub("", line)
    matches = [(m.start(), m.end()) for m in pattern.finditer(plain) if m.end() > m.start()]
    if not matches:
        return line

    out: list[str] = []
    match_idx = 0
    in_match = False
    vis_pos = 0
    active_sgr = ""

    for token in re.finditer(r"\x1b\[[0-9;]*m|[^\x1b]+|\x1b", line):
        chunk = token.group(0)
        if chunk.startswith("\x1b[") and chunk.endswith("m"):
            active_sgr = "" if chunk in ("\x1b[0m", "\x1b[m") else chunk
            if not in_match:
                out.append(chunk)
            continue

        idx = 0
        chunk_len = len(chunk)
        while idx < chunk_len:
            if match_idx >= len(matches):
                out.append(chunk[idx:])
                vis_pos += chunk_len - idx
                break
            m_start, m_end = matches[match_idx]
            if not in_match:
                if vis_pos + (chunk_len - idx) <= m_start:
                    out.append(chunk[idx:])
                    vis_pos += chunk_len - idx
                    break
                take = m_start - vis_pos
                if take > 0:
                    out.append(chunk[idx : idx + take])
                    idx += take
                    vis_pos += take
                out.append(HIGHLIGHT_START)
                in_match = True
            else:
                remaining = m_end - vis_pos
                take = min(remaining, chunk_len - idx)
                out.append(chunk[idx : idx + take])
                idx += take
                vis_pos += take
                if vis_pos == m_end:
                    out.append(HIGHLIGHT_END)
                    if active_sgr:
                        out.append(active_sgr)
                    in_match = False
                    match_idx += 1
    if in_match:
        out.append(HIGHLIGHT_END)
    return "".join(out)


def _format_match_badge(matched_prompts: list[int]) -> str:
    """Format compact match summary prepended to preview metadata header."""
    if not matched_prompts:
        return ""
    shown = ", ".join(f"#{n}" for n in matched_prompts[:5])
    extra = f" +{len(matched_prompts) - 5}" if len(matched_prompts) > 5 else ""
    label = "match" if len(matched_prompts) == 1 else "matches"
    return f"{PEACH}{BOLD}{len(matched_prompts)} {label} ({shown}{extra}){RESET}"


def _render_preview_body(body_lines: list[str]) -> list[str]:
    """Syntax-highlight preview body with bat when available, preserving 1:1 line count."""
    if not body_lines:
        return []
    if shutil.which("bat"):
        try:
            proc = subprocess.run(
                [
                    "bat",
                    "--paging=never",
                    "--wrap=never",
                    "--style=plain",
                    "--color=always",
                    "--language=markdown",
                ],
                input="\n".join(body_lines) + "\n",
                capture_output=True,
                text=True,
                check=False,
            )
            if proc.returncode == 0:
                rendered = proc.stdout.splitlines()
                if len(rendered) == len(body_lines):
                    return rendered
        except OSError:
            pass
    return [
        f"{PEACH}{BOLD}{ln}{RESET}" if _PROMPT_HEADING_RE.match(ln) else ln for ln in body_lines
    ]


def _render_preview(
    file_path: Path,
    query: str = "",
    prompt_seq: int | None = None,
    *,
    inline_scroll: bool = False,
) -> tuple[str, int]:
    """Render conversation preview with highlighted query matches and compute scroll line."""
    if not file_path.is_file():
        return "File not found\n", 1

    text = file_path.read_text(encoding="utf-8", errors="replace")
    title, meta, body_lines, body_start_line = _parse_markdown_preview(text)
    match = _locate_match(body_lines, body_start_line, query, prompt_seq=prompt_seq)

    rendered_body = _render_preview_body(body_lines)
    if match.highlight_re is not None:
        rendered_body = [_highlight_ansi_line(ln, match.highlight_re) for ln in rendered_body]

    if inline_scroll and match.preview_scroll_line > 4:
        rendered_body = rendered_body[match.preview_scroll_line - 4 :]

    badge = _format_match_badge(match.matched_prompts)
    meta_line = f"{badge} · {meta}" if badge and meta else (badge or meta)
    output = "\n".join([title, meta_line, "---", *rendered_body]) + "\n"
    return output, match.preview_scroll_line


def _preview_scroll_offset(file_path: Path, query: str = "", prompt_seq: int | None = None) -> int:
    """Compute only the 1-based preview scroll line without invoking bat."""
    if not file_path.is_file():
        return 1
    text = file_path.read_text(encoding="utf-8", errors="replace")
    _, _, body_lines, body_start_line = _parse_markdown_preview(text)
    return _locate_match(
        body_lines, body_start_line, query, prompt_seq=prompt_seq
    ).preview_scroll_line


def _escape_ere(term: str) -> str:
    """Escape a literal term for POSIX extended regex (less / vim \\v)."""
    return re.sub(r"([.^$*+?()\[\]{}\\|/])", r"\\\1", term)


def _build_editor_cmd(
    editor: str, file_path: Path, query: str = "", prompt_seq: int | None = None
) -> list[str]:
    """Build an editor/pager argv that jumps to the matched line and highlights query terms."""
    parts = shlex.split(editor) if editor.strip() else ["less"]
    prog = Path(parts[0]).name
    if not file_path.is_file() or (not query.strip() and prompt_seq is None):
        return [*parts, str(file_path)]

    text = file_path.read_text(encoding="utf-8", errors="replace")
    _, _, body_lines, body_start_line = _parse_markdown_preview(text)
    match = _locate_match(body_lines, body_start_line, query, prompt_seq=prompt_seq)
    if match.file_line <= 1 and not match.search_terms:
        return [*parts, str(file_path)]

    ere = "|".join(_escape_ere(t) for t in match.search_terms)
    if prog == "less":
        if ere:
            return [*parts, "-I", "-j", "4", f"+/({ere})\n{match.file_line}g", str(file_path)]
        return [*parts, "-j", "4", f"+{match.file_line}g", str(file_path)]
    if prog in {"vim", "nvim", "vi"}:
        if ere:
            vim_pat = ere.replace("'", "''")
            return [
                *parts,
                f"+{match.file_line}",
                "-c",
                f"set hlsearch ic | let @/='\\v({vim_pat})'",
                str(file_path),
            ]
        return [*parts, f"+{match.file_line}", str(file_path)]
    if prog in {"nano", "emacs", "micro"}:
        return [*parts, f"+{match.file_line}", str(file_path)]
    if prog in {"code", "cursor", "subl"}:
        return [*parts, "-g", f"{file_path}:{match.file_line}"]
    return [*parts, str(file_path)]


def _fzf_preview_script(
    vault_dir: Path, *, pv_bin: str | None = None, inline_scroll: bool = False
) -> str:
    """Command for fzf --preview. Renders pinned header + highlighted conversation."""
    bin_cmd = pv_bin or _pv_bin()
    quoted_vault = shlex.quote(str(vault_dir))
    flag = " --inline-scroll" if inline_scroll else ""
    return (
        f"{bin_cmd} _fzf-preview --vault={quoted_vault} "
        f"--file={{1}} --query={{q}} --seq={{4}}{flag}"
    )


def _fzf_scroll_transform_script(vault_dir: Path, pv_bin: str) -> str:
    """fzf transform script that auto-scrolls the preview window to the matched line."""
    quoted_vault = shlex.quote(str(vault_dir))
    offset_cmd = (
        f"{pv_bin} _fzf-preview-offset --vault={quoted_vault} "
        f"--file={{1}} --query={{q}} --seq={{4}}"
    )
    return (
        'if [ "${FZF_PREVIEW_LINES:-0}" -gt 0 ]; then '
        "q={q}; seq={4}; "
        'if [ -n "$q" ] || [ -n "$seq" ]; then '
        f"line=$({offset_cmd} 2>/dev/null); line=${{line:-1}}; "
        f'echo "change-preview-window({_PREVIEW_WINDOW_BASE}:+$line)"; '
        "else "
        f'echo "change-preview-window({_PREVIEW_WINDOW_BASE}:+1)"; '
        "fi; "
        "fi"
    )


def _fzf_open_cmd(vault_dir: Path, editor: str, pv_bin: str) -> str:
    """Command for fzf enter/ctrl-o bindings that opens the file at the matched line."""
    return (
        f"{pv_bin} _fzf-open --editor={shlex.quote(editor)} "
        f"--vault={shlex.quote(str(vault_dir))} --file={{1}} --query={{q}} --seq={{4}}"
    )


def cmd_fzf_action(args: argparse.Namespace, db_path: Path) -> None:
    """Hidden subcommand: handle copy/export actions from fzf.

    Called by fzf's execute-silent (copy) or execute (export) bindings.
    Reads selected items from a file, performs the action based on mode and view.
    """
    vault_dir = Path(os.environ.get("PROMPTVAULT_VAULT", str(DEFAULT_VAULT_DIR)))
    action = args.action  # "copy" or "export"
    view = args.view  # "conv" or "prompt"
    items_file = args.items_file  # path to temp file with selected fzf lines

    if not Path(items_file).exists():
        return

    lines = Path(items_file).read_text().strip().splitlines()
    if not lines:
        return

    if view == "conv":
        # Collect full conversation content
        parts = []
        for line in lines:
            md_path = line.split("\t")[0]
            full_path = vault_dir / md_path
            if full_path.exists():
                parts.append(full_path.read_text())
        content = "\n---\n\n".join(parts)
    else:
        # Collect just the prompt text (field 2 from each line)
        prompt_lines = []
        for line in lines:
            fields = line.split("\t")
            if len(fields) >= 2:
                prompt_lines.append(fields[1].strip())
        content = "\n\n".join(prompt_lines)

    if not content:
        return

    if action == "copy":
        clip = _clipboard_cmd()
        if clip is None:
            print("No clipboard tool found", file=sys.stderr)
            return
        subprocess.run(clip.split(), input=content, text=True)
    elif action == "export":
        _export_with_save_dialog(content, len(lines))


def _export_with_save_dialog(content: str, item_count: int) -> None:
    """Export content with a native save dialog (macOS) or fallback to ~/Desktop."""
    default_name = "promptvault-export.md"

    # macOS: native save dialog via osascript
    if sys.platform == "darwin":
        script = (
            f"set f to POSIX path of (choose file name with prompt "
            f'"Export {item_count} conversation(s)" default name "{default_name}" '
            f"default location (path to desktop folder))"
        )
        try:
            result = subprocess.run(
                ["osascript", "-e", script],
                capture_output=True,
                text=True,
                timeout=60,
            )
            if result.returncode == 0 and result.stdout.strip():
                save_path = Path(result.stdout.strip())
                save_path.write_text(content)
                # Reveal in Finder
                subprocess.run(["open", "-R", str(save_path)])
                return
            # User cancelled the dialog
            return
        except (FileNotFoundError, subprocess.TimeoutExpired):
            pass  # Fall through to fallback

    # Linux: try zenity
    if shutil.which("zenity"):
        try:
            result = subprocess.run(
                [
                    "zenity",
                    "--file-selection",
                    "--save",
                    "--filename",
                    default_name,
                    "--title",
                    f"Export {item_count} conversation(s)",
                ],
                capture_output=True,
                text=True,
                timeout=60,
            )
            if result.returncode == 0 and result.stdout.strip():
                Path(result.stdout.strip()).write_text(content)
                return
            return
        except (FileNotFoundError, subprocess.TimeoutExpired):
            pass

    # Fallback: save to Desktop
    fallback_path = Path.home() / "Desktop" / default_name
    fallback_path.write_text(content)
    if sys.platform == "darwin":
        subprocess.run(["open", "-R", str(fallback_path)])


def _build_transform_bindings(pv_bin: str, db_path: Path) -> list[str]:
    """Build fzf --bind args for ctrl-t (mode), ctrl-p (project), ctrl-d (date) transforms."""
    bindings: list[str] = []

    # ctrl-t: toggle between conversation and prompt views
    # Both modes output md_path as field 1, so the same preview script works for both
    conv_reload = f"{pv_bin} --db {db_path} _fzf-lines {{q}}"
    prompt_reload = f"{pv_bin} --db {db_path} _fzf-prompt-lines {{q}}"
    ctrl_t_script = (
        f'p="$FZF_PROMPT"; '
        f'if echo "$p" | grep -q "^prompt"; then '
        f'echo "change-prompt(conv> )+reload({conv_reload} 2>/dev/null || true)'
        f'+change-header(Conversations)"; '
        f"else "
        f'echo "change-prompt(prompt> )+reload({prompt_reload} 2>/dev/null || true)'
        f'+change-header(Prompts)"; '
        f"fi"
    )
    bindings.extend(["--bind", f"ctrl-t:transform:{ctrl_t_script}"])

    # ctrl-p: cycle through project filters
    with sqlite3.connect(str(db_path)) as proj_conn:
        projects = [
            r[0]
            for r in proj_conn.execute(
                "SELECT DISTINCT project FROM conversations "
                "WHERE prompt_count > 0 AND project != '' ORDER BY project"
            ).fetchall()
        ]
    if projects:
        proj_names = [_short_project(p) for p in projects]
        parts = []
        reload_first = (
            f"{pv_bin} --db {db_path} _fzf-lines --project {projects[0].split('/')[-1]} {{q}}"
        )
        # Use grep for robust prompt state detection
        parts.append(
            f'p="$FZF_PROMPT"; '
            f'if ! echo "$p" | grep -q "\\["; then '
            f'echo "change-prompt(conv [{proj_names[0]}]> )'
            f"+reload({reload_first} 2>/dev/null || true)"
            f'+change-header({proj_names[0]})"; '
        )
        for i, (proj_path, pname) in enumerate(zip(projects, proj_names)):
            if i < len(projects) - 1:
                next_path = projects[i + 1]
                next_name = proj_names[i + 1]
                reload_next = (
                    f"{pv_bin} --db {db_path} _fzf-lines --project {next_path.split('/')[-1]} {{q}}"
                )
                parts.append(
                    f'elif echo "$p" | grep -q "{pname}"; then '
                    f'echo "change-prompt(conv [{next_name}]> )'
                    f"+reload({reload_next} 2>/dev/null || true)"
                    f'+change-header({next_name})"; '
                )
        reload_all = f"{pv_bin} --db {db_path} _fzf-lines {{q}}"
        parts.append(
            f"else "
            f'echo "change-prompt(conv> )'
            f"+reload({reload_all} 2>/dev/null || true)"
            f'+change-header(All)"; '
        )
        parts.append("fi")
        bindings.extend(["--bind", f"ctrl-p:transform:{''.join(parts)}"])

    # ctrl-d: cycle through date range presets (all → today → week → month → all)
    # Use grep for robust prompt state detection (avoids bash regex escaping issues)
    reload_base = f"{pv_bin} --db {db_path} _fzf-lines"
    ctrl_d_script = (
        f'p="$FZF_PROMPT"; '
        f'if echo "$p" | grep -q today; then '
        f'echo "change-prompt(conv [week]> )+reload({reload_base} --date-range week {{q}} 2>/dev/null || true)'
        f'+change-header(This week)"; '
        f'elif echo "$p" | grep -q week; then '
        f'echo "change-prompt(conv [month]> )+reload({reload_base} --date-range month {{q}} 2>/dev/null || true)'
        f'+change-header(This month)"; '
        f'elif echo "$p" | grep -q month; then '
        f'echo "change-prompt(conv> )+reload({reload_base} {{q}} 2>/dev/null || true)'
        f'+change-header(All)"; '
        f"else "
        f'echo "change-prompt(conv [today]> )+reload({reload_base} --date-range today {{q}} 2>/dev/null || true)'
        f'+change-header(Today)"; '
        f"fi"
    )
    bindings.extend(["--bind", f"ctrl-d:transform:{ctrl_d_script}"])

    # ctrl-g: toggle favorites filter (all → favorites → all)
    reload_fav = f"{pv_bin} --db {db_path} _fzf-lines --tag bookmarked {{q}}"
    reload_all_g = f"{pv_bin} --db {db_path} _fzf-lines {{q}}"
    ctrl_g_script = (
        f'p="$FZF_PROMPT"; '
        f'if echo "$p" | grep -q "★"; then '
        f'echo "change-prompt(conv> )+reload({reload_all_g} 2>/dev/null || true)'
        f'+change-header(All conversations)"; '
        f"else "
        f'echo "change-prompt(conv [★]> )+reload({reload_fav} 2>/dev/null || true)'
        f'+change-header(★ Favorites only)"; '
        f"fi"
    )
    bindings.extend(["--bind", f"ctrl-g:transform:{ctrl_g_script}"])

    # ctrl-s: cycle agent source filter (all → Claude Code → Codex → Antigravity → all)
    reload_all_s = f"{pv_bin} --db {db_path} _fzf-lines {{q}}"
    reload_claude = f"{pv_bin} --db {db_path} _fzf-lines --source claude-code {{q}}"
    reload_codex = f"{pv_bin} --db {db_path} _fzf-lines --source codex {{q}}"
    reload_ag = f"{pv_bin} --db {db_path} _fzf-lines --source antigravity {{q}}"
    ctrl_s_script = (
        f'p="$FZF_PROMPT"; '
        f'if echo "$p" | grep -q "cc]"; then '
        f'echo "change-prompt(conv [cx]> )+reload({reload_codex} 2>/dev/null || true)'
        f'+change-header(Codex only)"; '
        f'elif echo "$p" | grep -q "cx]"; then '
        f'echo "change-prompt(conv [ag]> )+reload({reload_ag} 2>/dev/null || true)'
        f'+change-header(Antigravity only)"; '
        f'elif echo "$p" | grep -q "ag]"; then '
        f'echo "change-prompt(conv> )+reload({reload_all_s} 2>/dev/null || true)'
        f'+change-header(All sources)"; '
        f"else "
        f'echo "change-prompt(conv [cc]> )+reload({reload_claude} 2>/dev/null || true)'
        f'+change-header(Claude Code only)"; '
        f"fi"
    )
    bindings.extend(["--bind", f"ctrl-s:transform:{ctrl_s_script}"])

    return bindings


def _build_version_gated_flags(
    fzf_ver: tuple[int, ...], vault_dir: Path, conv_count: int = 0, pv_bin: str | None = None
) -> list[str]:
    """Build fzf flags that require specific fzf versions."""
    flags: list[str] = []
    if fzf_ver >= (0, 33, 0):
        flags.append("--scheme=history")
    if fzf_ver >= (0, 38, 0):
        editor = os.environ.get("EDITOR", "less")
        open_cmd = _fzf_open_cmd(vault_dir, editor, pv_bin or _pv_bin())
        flags.extend(["--bind", f"ctrl-o:become({open_cmd})"])
    if fzf_ver >= (0, 53, 0):
        flags.append("--highlight-line")
    if fzf_ver >= (0, 54, 0):
        flags.append("--ghost=Type to search prompts...")
    # --style=full adds per-section borders that eat too much width on small terminals;
    # instead use individual section borders for precise control (0.58+)
    if fzf_ver >= (0, 58, 0):
        count_label = f" {conv_count} conversations " if conv_count else " PromptVault "
        flags.extend(
            [
                "--input-border=rounded",
                f"--input-label={count_label}",
                "--preview-border=line",
                "--preview-label= Preview ",
            ]
        )
    if fzf_ver >= (0, 60, 0):
        flags.extend(["--bind", "ctrl-x:exclude"])
    # Note: toggle-raw is incompatible with --disabled mode (all items are "matching")
    return flags


def _build_footer(fzf_ver: tuple[int, ...], db_path: Path | None) -> str:
    """Build version-gated footer string. Returns empty string if fzf < 0.53.

    Two lines, both fit within 66 chars (80-col terminal minus fzf chrome).
    Mid-dots (·) group related keybindings visually.
    """
    if fzf_ver < (0, 53, 0):
        return ""
    # Line 1: actions — 66 chars max
    if fzf_ver >= (0, 60, 0):
        line1 = "^o open · ^y copy · ^e export · ^x excl · ^/ prev · esc"
    else:
        line1 = "^o open · ^y copy · ^e export · ^/ prev · esc"
    # Line 2: filters (requires db + transform bindings from 0.45+)
    if db_path and fzf_ver >= (0, 45, 0):
        line2 = "^t mode · ^p proj · ^d date · ^s src · ^b ★fav · ^g show★"
        return line2 + "\n" + line1
    return line1


def _run_fzf(
    lines: list[str],
    vault_dir: Path,
    db_path: Path | None = None,
    query: str | None = None,
    header: str = "",
    prompt: str = "promptvault> ",
):
    """Run fzf with conversation lines and preview."""
    fzf_ver = _fzf_version()

    # Resolve output dir for search history persistence
    output_dir = Path(
        os.environ.get("PROMPTVAULT_OUTPUT", str(Path.home() / ".claude" / "prompt-library"))
    )

    # Default header: show conversation count as stats
    if not header:
        header = f"{len(lines)} conversations"

    pv_bin = _pv_bin()
    use_native_scroll = fzf_ver >= (0, 45, 0)

    fzf_cmd = [
        "fzf",
        "--ansi",
        "--delimiter=\t",
        "--with-nth=2",  # display only the visible part (after tab)
        "--multi",
        "--preview",
        _fzf_preview_script(vault_dir, pv_bin=pv_bin, inline_scroll=not use_native_scroll),
        f"--preview-window={_PREVIEW_WINDOW_BASE}",  # bottom to keep footer full-width
        f"--header={header}",
        f"--prompt={prompt}",
        "--no-sort",  # keep our ordering (by date)
        "--no-mouse",  # disable fzf mouse to allow text selection in preview
        "--height=90%",
        "--layout=reverse",
        # Section borders (--input-border, --preview-border) replace the outer border on 0.58+;
        # keep --border=rounded as fallback for older fzf
        "--border=none" if fzf_ver >= (0, 58, 0) else "--border=rounded",
    ]

    # Build color string — Catppuccin Mocha-inspired 24-bit palette on 0.62+,
    # 256-color fallback for older fzf
    if fzf_ver >= (0, 62, 0):
        fzf_cmd.append(
            "--color=bg:-1,fg:#cdd6f4,fg+:#cdd6f4,bg+:#45475a,"
            "hl:#cba6f7,hl+:#fab387:bold,info:#6c7086,"
            "prompt:#b4befe,pointer:#b4befe,marker:#a6e3a1,"
            "header:#a6adc8:italic,border:#585b70,separator:#585b70,"
            "gutter:-1,scrollbar:#585b70,preview-border:#585b70,"
            "label:#a6adc8,preview-label:#a6adc8,query:#cdd6f4,"
            "alt-bg:#313244"
        )
    else:
        fzf_cmd.append("--color=header:italic:dim,prompt:cyan,pointer:cyan,marker:green")

    # Copy and export via hidden subcommand
    # View detection: conv view exports full conversations, prompt view exports prompt text
    # The subcommand reads {+f} (temp file with selected fzf lines)
    action_db = db_path or DEFAULT_DB_PATH
    action_base = f"{pv_bin} --db {action_db} _fzf-action"

    if _clipboard_cmd() is not None:
        fzf_cmd.extend(
            [
                "--bind",
                f"ctrl-y:execute-silent({action_base} --action copy --view conv --items-file {{+f}})+bell",
            ]
        )

    fzf_cmd.extend(
        [
            "--bind",
            f"ctrl-e:execute({action_base} --action export --view conv --items-file {{+f}})",
        ]
    )

    editor = os.environ.get("EDITOR", "less")
    open_cmd = _fzf_open_cmd(vault_dir, editor, pv_bin)
    scroll_script = _fzf_scroll_transform_script(vault_dir, pv_bin)
    toggle_preview_bind = (
        f"ctrl-/:toggle-preview+transform:{scroll_script}"
        if use_native_scroll
        else "ctrl-/:toggle-preview"
    )
    fzf_cmd.extend(
        [
            "--bind",
            toggle_preview_bind,
            "--bind",
            "tab:toggle,btab:toggle",  # toggle without auto-advance
            "--bind",
            "shift-up:preview-up,shift-down:preview-down",
            # enter opens editor at the matched line via execute() and returns to fzf afterward
            "--bind",
            f"enter:execute({open_cmd})",
            "--history",
            str(output_dir / ".search_history"),
        ]
    )
    if use_native_scroll:
        fzf_cmd.extend(["--bind", f"focus,result:transform:{scroll_script}"])

    fzf_cmd.extend(
        _build_version_gated_flags(fzf_ver, vault_dir, conv_count=len(lines), pv_bin=pv_bin)
    )
    footer = _build_footer(fzf_ver, db_path)
    if footer:
        fzf_cmd.append(f"--footer={footer}")
    if os.environ.get("TMUX") and fzf_ver >= (0, 38, 0):
        fzf_cmd.extend(["--tmux", "center,80%,60%"])

    # If db_path provided, use FTS search on keystroke instead of fzf's built-in filter
    if db_path:
        reload_cmd = f"{pv_bin} --db {db_path} _fzf-lines {{q}}"
        fzf_cmd.extend(
            [
                "--disabled",  # disable built-in filtering
                "--bind",
                f"change:reload({reload_cmd} 2>/dev/null || true)",
            ]
        )

        # Transform-based features require fzf >= 0.45.0 and a DB for reload
        if fzf_ver >= (0, 45, 0):
            for i, arg in enumerate(fzf_cmd):
                if arg.startswith("--prompt="):
                    fzf_cmd[i] = "--prompt=conv> "
                    break

            fzf_cmd.extend(_build_transform_bindings(pv_bin, db_path))

            # ctrl-b: toggle favorite then reload respecting current filter
            tag_cmd = (
                f"{pv_bin} --db {db_path} _fzf-tag --toggle --session-id {{3}} --tag bookmarked"
            )
            reload_all = f"{pv_bin} --db {db_path} _fzf-lines {{q}}"
            reload_fav = f"{pv_bin} --db {db_path} _fzf-lines --tag bookmarked {{q}}"
            # Use transform to pick the right reload based on current mode
            ctrl_b_script = (
                f'p="$FZF_PROMPT"; '
                f'if echo "$p" | grep -q "★"; then '
                f'echo "reload({reload_fav} 2>/dev/null || true)"; '
                f"else "
                f'echo "reload({reload_all} 2>/dev/null || true)"; '
                f"fi"
            )
            fzf_cmd.extend(
                [
                    "--bind",
                    f"ctrl-b:execute-silent({tag_cmd})+transform:{ctrl_b_script}",
                ]
            )

    if query:
        fzf_cmd.extend(["--query", query])

    try:
        subprocess.run(
            fzf_cmd,
            input="\n".join(lines),
            capture_output=True,
            text=True,
        )
        # editor is launched by fzf's execute() binding; Esc exits
    except FileNotFoundError:
        print("fzf not found. Install it: brew install fzf", file=sys.stderr)
        sys.exit(1)


def cmd_search_interactive(
    conn: sqlite3.Connection, query: str | None, vault_dir: Path, db_path: Path | None = None
):
    """Interactive fzf-powered search with conversations."""
    lines = _build_conversation_lines(conn, query)
    if not lines:
        if query:
            print(f"No conversations found for '{query}'")
        else:
            print("No conversations found.")
        return

    _run_fzf(lines, vault_dir, db_path=db_path, query=query)


# ---------------------------------------------------------------------------
# Non-interactive (plain text) mode
# ---------------------------------------------------------------------------


def _fts_search(conn: sqlite3.Connection, query: str, limit: int = 200) -> list:
    """FTS5 search with OR fallback."""
    sql = """
        SELECT p.prompt_text, p.timestamp, p.project, COALESCE(c.display_name, c.name), c.md_path,
               c.source, bm25(prompts_fts) AS rank
        FROM prompts_fts
        JOIN prompts p ON prompts_fts.rowid = p.id
        JOIN conversations c ON p.session_id = c.session_id
        WHERE prompts_fts MATCH ?
        ORDER BY rank
        LIMIT ?
    """
    fts_query = _fts_prepare_query(query)
    try:
        rows = conn.execute(sql, (fts_query, limit)).fetchall()
        # Fallback to OR if no results with AND
        if not rows:
            words = _fts_tokenize(query)
            if len(words) > 1:
                or_query = " OR ".join(w + "*" for w in words)
                rows = conn.execute(sql, (or_query, limit)).fetchall()
        return rows
    except sqlite3.OperationalError:
        return []


def cmd_search_plain(conn: sqlite3.Connection, query: str, limit: int = 20):
    """Plain text search output (non-interactive)."""
    rows = _fts_search(conn, query, limit)

    if not rows:
        print(f"No results for '{query}'")
        return

    print(f"\n{BOLD}Found {len(rows)} result(s) for '{query}':{RESET}\n")
    for prompt_text, ts, project, conv_name, _md_path, source, _rank in rows:
        project_short = _short_project(project)
        short_name = conv_name[:50] + "..." if len(conv_name) > 50 else conv_name
        print(
            f"  {CYAN}{ts_to_str(ts)}{RESET}  {_source_badge(source)}  {BOLD}{truncate(prompt_text)}{RESET}"
        )
        print(f"  {DIM}{short_name} · {project_short}{RESET}")
        print()


def cmd_search(args: argparse.Namespace, db_path: Path):
    """Search — interactive by default, plain with --no-fzf."""
    conn = get_db(db_path)
    query = args.query if hasattr(args, "query") and args.query else None
    vault_dir = Path(os.environ.get("PROMPTVAULT_VAULT", str(DEFAULT_VAULT_DIR)))
    no_fzf = getattr(args, "no_fzf", False)

    if no_fzf or not sys.stdout.isatty() or not has_fzf():
        if query:
            cmd_search_plain(conn, query, args.limit or 20)
        else:
            print("Provide a search query or install fzf for interactive mode.")
    else:
        cmd_search_interactive(conn, query, vault_dir, db_path)


# ---------------------------------------------------------------------------
# Other commands
# ---------------------------------------------------------------------------


def cmd_recent(args: argparse.Namespace, db_path: Path):
    """Show most recent conversations — interactive with fzf, plain otherwise."""
    conn = get_db(db_path)
    limit = args.count or 20
    vault_dir = Path(os.environ.get("PROMPTVAULT_VAULT", str(DEFAULT_VAULT_DIR)))
    no_fzf = getattr(args, "no_fzf", False)

    if not no_fzf and sys.stdout.isatty() and has_fzf():
        rows = conn.execute(
            """
            SELECT session_id, COALESCE(display_name, name), project, start_ts, end_ts,
                   prompt_count, md_path, source
            FROM conversations WHERE prompt_count > 0 ORDER BY start_ts DESC LIMIT ?
            """,
            (limit,),
        ).fetchall()
        lines = []
        for _sid, display_name, project, start_ts, _end_ts, prompt_count, md_path, source in rows:
            proj = _short_project(project)
            date_str = ts_to_short(start_ts)
            title = _short_title(display_name)
            badge = _source_badge(source)
            lines.append(
                f"{md_path}\t{date_str}  {prompt_count:2d}p  {badge}  {proj:16s}  {title}"
                f"\t{display_name}"
            )
        if not lines:
            print("No conversations found.")
            return
        _run_fzf(
            lines,
            vault_dir,
            header="Recent conversations · ↑↓ navigate · enter open",
            prompt="recent> ",
        )
    else:
        rows = conn.execute(
            f"""
            SELECT p.prompt_text, p.timestamp, p.project, COALESCE(c.display_name, c.name), c.md_path
            FROM prompts p
            JOIN conversations c ON p.session_id = c.session_id
            WHERE {_SQL_NOT_BARE_SLASH}
              AND p.prompt_text NOT GLOB '[[]Image #[0-9]*[]]'
              AND LENGTH(TRIM(p.prompt_text)) > 0
            ORDER BY p.timestamp DESC
            LIMIT ?
            """,
            (limit,),
        ).fetchall()

        print(f"\n{BOLD}Last {len(rows)} prompts:{RESET}\n")
        for prompt_text, ts, project, conv_name, _md_path in rows:
            project_short = _short_project(project)
            short_name = conv_name[:50] + "..." if len(conv_name) > 50 else conv_name
            print(f"  {CYAN}{ts_to_str(ts)}{RESET}  {BOLD}{truncate(prompt_text)}{RESET}")
            print(f"  {DIM}{short_name} · {project_short}{RESET}")
            print()


def cmd_list(args: argparse.Namespace, db_path: Path):
    """List conversations — interactive with fzf, plain otherwise."""
    conn = get_db(db_path)
    vault_dir = Path(os.environ.get("PROMPTVAULT_VAULT", str(DEFAULT_VAULT_DIR)))
    no_fzf = getattr(args, "no_fzf", False)

    sql = "SELECT session_id, COALESCE(display_name, name), project, start_ts, end_ts, prompt_count, md_path, source FROM conversations"
    params: list = []
    conditions: list[str] = ["prompt_count > 0"]

    if args.date:
        try:
            dt = datetime.strptime(args.date, "%Y-%m-%d")
        except ValueError:
            print(f"Invalid date format: {args.date}. Use YYYY-MM-DD.", file=sys.stderr)
            sys.exit(1)
        start_of_day = int(dt.replace(tzinfo=timezone.utc).timestamp() * 1000)
        end_of_day = start_of_day + 86400000
        conditions.append("start_ts >= ? AND start_ts < ?")
        params.extend([start_of_day, end_of_day])

    if args.project:
        conditions.append("project LIKE ?")
        params.append(f"%{args.project}%")

    sql += " WHERE " + " AND ".join(conditions)
    sql += " ORDER BY start_ts DESC"

    if args.limit:
        sql += " LIMIT ?"
        params.append(args.limit)

    rows = conn.execute(sql, params).fetchall()

    if not rows:
        print("No conversations found.")
        return

    if not no_fzf and sys.stdout.isatty() and has_fzf():
        lines = []
        for _sid, display_name, project, start_ts, _end_ts, prompt_count, md_path, source in rows:
            proj = _short_project(project)
            date_str = ts_to_short(start_ts)
            title = _short_title(display_name)
            badge = _source_badge(source)
            lines.append(
                f"{md_path}\t{date_str}  {prompt_count:2d}p  {badge}  {proj:16s}  {title}"
                f"\t{display_name}"
            )
        _run_fzf(
            lines, vault_dir, header="Conversations · ↑↓ navigate · enter open", prompt="list> "
        )
    else:
        print(f"\n{BOLD}{len(rows)} conversation(s):{RESET}\n")
        for _sid, display_name, project, start_ts, end_ts, prompt_count, md_path, _source in rows:
            project_short = _short_project(project)
            start = ts_to_str(start_ts)
            end_time = datetime.fromtimestamp(end_ts / 1000, tz=timezone.utc).strftime("%H:%M")
            print(
                f"  {CYAN}{start}–{end_time}{RESET}  "
                f"{BOLD}{display_name}{RESET}  "
                f"{GREEN}{prompt_count}p{RESET}  "
                f"{DIM}{project_short}{RESET}"
            )
            print()


def _build_stats_lines(conn: sqlite3.Connection) -> list[str]:
    """Build project summary lines for interactive stats drill-down.

    Format: 'project_name\\tN convs | M prompts | date_range'
    """
    rows = conn.execute(
        """
        SELECT project, COUNT(*) as conv_cnt,
               SUM(prompt_count) as prompt_cnt,
               MIN(start_ts) as first_ts, MAX(end_ts) as last_ts
        FROM conversations
        WHERE prompt_count > 0
        GROUP BY project
        ORDER BY conv_cnt DESC
        """
    ).fetchall()
    lines: list[str] = []
    for project, conv_cnt, prompt_cnt, first_ts, last_ts in rows:
        proj = _short_project(project)
        date_range = f"{ts_to_short(first_ts)} — {ts_to_short(last_ts)}" if first_ts else ""
        line = f"{proj}\t{conv_cnt} convs | {prompt_cnt} prompts | {date_range}"
        lines.append(line)
    return lines


def cmd_stats(args: argparse.Namespace, db_path: Path):
    """Show vault statistics. Interactive fzf drill-down when available, static fallback."""
    conn = get_db(db_path)
    vault_dir = Path(os.environ.get("PROMPTVAULT_VAULT", str(DEFAULT_VAULT_DIR)))
    no_fzf = getattr(args, "no_fzf", False)

    # Interactive stats: fzf-based project drill-down
    if not no_fzf and has_fzf() and sys.stdout.isatty():
        lines = _build_stats_lines(conn)
        if lines:
            _run_fzf(
                lines,
                vault_dir,
                header="Projects · select to browse conversations",
                prompt="stats> ",
            )
            return

    conv_count = conn.execute(
        "SELECT COUNT(*) FROM conversations WHERE prompt_count > 0"
    ).fetchone()[0]
    prompt_count = conn.execute("SELECT SUM(prompt_count) FROM conversations").fetchone()[0] or 0
    project_count = conn.execute(
        "SELECT COUNT(DISTINCT project) FROM conversations WHERE prompt_count > 0"
    ).fetchone()[0]

    first_ts = conn.execute("SELECT MIN(start_ts) FROM conversations").fetchone()[0]
    last_ts = conn.execute("SELECT MAX(end_ts) FROM conversations").fetchone()[0]

    top_projects = conn.execute(
        """
        SELECT project, COUNT(*) as cnt
        FROM conversations
        GROUP BY project
        ORDER BY cnt DESC
        LIMIT 5
        """
    ).fetchall()

    print(f"\n{BOLD}Prompt Vault{RESET} {DIM}v{__version__}{RESET}\n")
    print(f"  Conversations:  {CYAN}{conv_count}{RESET}")
    print(f"  Prompts:        {CYAN}{prompt_count}{RESET}")
    print(f"  Projects:       {CYAN}{project_count}{RESET}")
    if first_ts and last_ts:
        print(f"  Date range:     {CYAN}{ts_to_str(first_ts)} — {ts_to_str(last_ts)}{RESET}")

    if top_projects:
        print(f"\n  {BOLD}Top projects:{RESET}")
        max_cnt = top_projects[0][1] if top_projects else 1
        max_bar = 30
        for project, cnt in top_projects:
            project_short = _short_project(project)
            bar_len = max(1, int(cnt / max_cnt * max_bar))
            bar = YELLOW + "█" * bar_len + RESET
            print(f"    {project_short:22s} {bar} {cnt}")

    print()


def cmd_export(args: argparse.Namespace, db_path: Path) -> None:
    """Batch export prompts matching a query in json, csv, or md format."""
    import csv
    import io
    import json

    conn = get_db(db_path)
    rows = _fts_search(conn, args.query, limit=1000)

    if not rows:
        if args.format == "json":
            output = "[]"
        else:
            output = f"No results for '{args.query}'"
        if args.output:
            Path(args.output).write_text(output)
        else:
            print(output)
        return

    if args.format == "json":
        data = []
        for prompt_text, ts, project, conv_name, md_path, _source, _rank in rows:
            data.append(
                {
                    "prompt": prompt_text,
                    "timestamp": ts,
                    "project": project,
                    "conversation": conv_name,
                    "md_path": md_path,
                }
            )
        output = json.dumps(data, indent=2, ensure_ascii=False)
    elif args.format == "csv":
        buf = io.StringIO()
        writer = csv.writer(buf)
        writer.writerow(["prompt", "timestamp", "project", "conversation", "md_path"])
        for prompt_text, ts, project, conv_name, md_path, _source, _rank in rows:
            writer.writerow([prompt_text, ts, project, conv_name, md_path])
        output = buf.getvalue()
    else:
        # Markdown format
        parts = []
        for prompt_text, ts, project, conv_name, _md_path, _source, _rank in rows:
            parts.append(
                f"## {ts_to_str(ts)} — {conv_name}\n\n**Project:** {project}\n\n{prompt_text}\n"
            )
        output = "\n---\n\n".join(parts)

    if args.output:
        Path(args.output).write_text(output)
    else:
        print(output)


def _cmd_shell_init(shell: str) -> None:
    """Print eval-able shell widget snippet for the given shell."""
    shell_dir = Path(__file__).parent / "shell"
    widget_file = shell_dir / f"pv-widget.{shell}"
    if widget_file.exists():
        print(widget_file.read_text())
    else:
        print(f"# Shell widget not found: {widget_file}", file=sys.stderr)
        sys.exit(1)


# ---------------------------------------------------------------------------
# CLI parser
# ---------------------------------------------------------------------------


def build_parser() -> argparse.ArgumentParser:
    parser = argparse.ArgumentParser(
        prog="promptvault",
        description="Search your Claude Code, Codex, and Antigravity prompt history",
    )
    parser.add_argument(
        "--db",
        type=Path,
        default=None,
        help="Path to prompts.db (default: ~/.claude/prompt-library/prompts.db)",
    )
    parser.add_argument(
        "--no-fzf",
        action="store_true",
        help="Disable interactive fzf mode (plain text output)",
    )

    subparsers = parser.add_subparsers(dest="command")

    # search
    search_p = subparsers.add_parser("search", help="Full-text search prompts (interactive)")
    search_p.add_argument("query", nargs="?", default=None, help="Search query (optional with fzf)")
    search_p.add_argument("-n", "--limit", type=int, default=20, help="Max results (plain mode)")
    search_p.add_argument("--no-fzf", action="store_true", help="Disable interactive fzf mode")

    # recent
    recent_p = subparsers.add_parser("recent", help="Show recent prompts")
    recent_p.add_argument("count", nargs="?", type=int, default=10, help="Number of prompts")
    recent_p.add_argument("--no-fzf", action="store_true", help="Disable fzf")

    # list
    list_p = subparsers.add_parser("list", help="List conversations")
    list_p.add_argument("--date", help="Filter by date (YYYY-MM-DD)")
    list_p.add_argument("--project", help="Filter by project name (partial match)")
    list_p.add_argument("-n", "--limit", type=int, help="Max results")
    list_p.add_argument("--no-fzf", action="store_true", help="Disable fzf")

    # stats
    subparsers.add_parser("stats", help="Show vault statistics")

    # hidden: used by fzf reload
    fzf_p = subparsers.add_parser("_fzf-lines")
    fzf_p.add_argument("--project", default=None, help="Filter by project name")
    fzf_p.add_argument(
        "--date-range",
        default=None,
        choices=["today", "week", "month"],
        help="Filter by date preset",
    )
    fzf_p.add_argument("--tag", default=None, help="Filter by tag")
    fzf_p.add_argument(
        "--source",
        default=None,
        choices=["claude-code", "codex", "antigravity"],
        help="Filter by agent source",
    )
    fzf_p.add_argument("query", nargs="?", default=None)

    # hidden: used by fzf reload in prompt mode
    fzf_prompt_p = subparsers.add_parser("_fzf-prompt-lines")
    fzf_prompt_p.add_argument("query", nargs="?", default=None)

    # hidden: used by fzf copy/export actions
    fzf_action_p = subparsers.add_parser("_fzf-action")
    fzf_action_p.add_argument("--action", required=True, choices=["copy", "export"])
    fzf_action_p.add_argument("--view", required=True, choices=["conv", "prompt"])
    fzf_action_p.add_argument("--items-file", required=True)

    # hidden: used by fzf ctrl-b to toggle tags
    fzf_tag_p = subparsers.add_parser("_fzf-tag")
    fzf_tag_p.add_argument("--session-id", required=True)
    fzf_tag_p.add_argument("--tag", required=True)
    fzf_tag_p.add_argument("--remove", action="store_true", help="Remove tag instead of adding")
    fzf_tag_p.add_argument(
        "--toggle", action="store_true", help="Toggle tag (add if absent, remove if present)"
    )

    # hidden: list distinct tags
    subparsers.add_parser("_fzf-tags")

    # hidden: render highlighted preview for fzf
    fzf_preview_p = subparsers.add_parser("_fzf-preview")
    fzf_preview_p.add_argument("--vault", required=True)
    fzf_preview_p.add_argument("--file", default="")
    fzf_preview_p.add_argument("--query", default="")
    fzf_preview_p.add_argument("--seq", default="")
    fzf_preview_p.add_argument("--inline-scroll", action="store_true")

    # hidden: compute 1-based preview scroll offset for fzf focus/result transform
    fzf_offset_p = subparsers.add_parser("_fzf-preview-offset")
    fzf_offset_p.add_argument("--vault", required=True)
    fzf_offset_p.add_argument("--file", default="")
    fzf_offset_p.add_argument("--query", default="")
    fzf_offset_p.add_argument("--seq", default="")

    # hidden: open conversation file in editor/pager jumped to matched line
    fzf_open_p = subparsers.add_parser("_fzf-open")
    fzf_open_p.add_argument("--editor", default="less")
    fzf_open_p.add_argument("--vault", required=True)
    fzf_open_p.add_argument("--file", default="")
    fzf_open_p.add_argument("--query", default="")
    fzf_open_p.add_argument("--seq", default="")

    # hidden: widget lines for shell integration (recent prompts, text only)
    subparsers.add_parser("_fzf-widget-lines")

    # shell-init: print eval-able shell widget snippet
    shell_init_p = subparsers.add_parser("shell-init", help="Print shell widget snippet")
    shell_init_p.add_argument("shell", choices=["zsh", "bash"], help="Target shell")

    # export: batch export prompts
    export_p = subparsers.add_parser("export", help="Export prompts (json/csv/md)")
    export_p.add_argument("--query", required=True, help="Search query")
    export_p.add_argument(
        "--format", default="md", choices=["json", "csv", "md"], help="Output format"
    )
    export_p.add_argument("--output", help="Output file (default: stdout)")

    return parser


def _dispatch_hidden_command(args: argparse.Namespace, db_path: Path) -> bool:
    """Handle hidden subcommands (fzf reload, tags, shell). Returns True if handled."""
    cmd = args.command

    if cmd == "_fzf-lines":
        conn = sqlite3.connect(str(db_path))
        q = args.query if args.query and args.query.strip() else None
        lines = _build_conversation_lines(
            conn,
            q,
            project=getattr(args, "project", None),
            date_range=getattr(args, "date_range", None),
            tag=getattr(args, "tag", None),
            source=getattr(args, "source", None),
            db_path=db_path,
        )
        sys.stdout.write("\n".join(lines) + "\n" if lines else "")
        return True

    if cmd == "_fzf-prompt-lines":
        conn = sqlite3.connect(str(db_path))
        q = args.query if args.query and args.query.strip() else None
        sys.stdout.write("\n".join(_build_prompt_lines(conn, q)) + "\n")
        return True

    if cmd == "_fzf-action":
        cmd_fzf_action(args, db_path)
        return True

    if cmd == "_fzf-tag":
        tags_conn = _get_tags_db(db_path)
        if args.remove:
            _untag_session(tags_conn, args.session_id, args.tag)
        elif getattr(args, "toggle", False):
            _toggle_tag(tags_conn, args.session_id, args.tag)
        else:
            _tag_session(tags_conn, args.session_id, args.tag)
        tags_conn.close()
        return True

    if cmd == "_fzf-tags":
        tags_conn = _get_tags_db(db_path)
        for (tag,) in tags_conn.execute("SELECT DISTINCT tag FROM tags ORDER BY tag").fetchall():
            print(tag)
        tags_conn.close()
        return True

    if cmd == "_fzf-preview":
        seq = int(args.seq) if args.seq and args.seq.strip().isdigit() else None
        file_path = Path(args.vault) / args.file if args.file else Path(args.vault)
        rendered, _ = _render_preview(
            file_path, args.query or "", prompt_seq=seq, inline_scroll=args.inline_scroll
        )
        sys.stdout.write(rendered)
        return True

    if cmd == "_fzf-preview-offset":
        seq = int(args.seq) if args.seq and args.seq.strip().isdigit() else None
        file_path = Path(args.vault) / args.file if args.file else Path(args.vault)
        offset = _preview_scroll_offset(file_path, args.query or "", prompt_seq=seq)
        sys.stdout.write(f"{offset}\n")
        return True

    if cmd == "_fzf-open":
        if not args.file:
            return True
        seq = int(args.seq) if args.seq and args.seq.strip().isdigit() else None
        file_path = Path(args.vault) / args.file
        editor_cmd = _build_editor_cmd(args.editor, file_path, args.query or "", prompt_seq=seq)
        os.execvp(editor_cmd[0], editor_cmd)

    if cmd == "_fzf-widget-lines":
        conn = sqlite3.connect(str(db_path))
        rows = conn.execute(
            f"""
            SELECT p.prompt_text, p.timestamp
            FROM prompts p
            WHERE {_SQL_NOT_BARE_SLASH}
              AND p.prompt_text NOT GLOB '[[]Image #[0-9]*[]]'
              AND LENGTH(TRIM(p.prompt_text)) > 0
            ORDER BY p.timestamp DESC
            LIMIT 200
            """,
        ).fetchall()
        for prompt_text, ts in rows:
            text = clean_prompt_text(prompt_text)
            if text:
                sys.stdout.write(f"{ts_to_short(ts)}\t{text}\n")
        return True

    if cmd == "shell-init":
        _cmd_shell_init(args.shell)
        return True

    return False


def main():
    parser = build_parser()
    args = parser.parse_args()

    db_path = args.db or Path(os.environ.get("PROMPTVAULT_DB", str(DEFAULT_DB_PATH)))

    # Propagate global --no-fzf to subcommand
    if getattr(args, "no_fzf", False):
        pass  # already set

    # Hidden: fast line output for fzf reload (skip auto-sync for speed)
    # Hidden subcommands: fast-path for fzf reload, tags, shell widget (skip auto-sync)
    if _dispatch_hidden_command(args, db_path):
        return

    commands = {
        "search": cmd_search,
        "recent": cmd_recent,
        "list": cmd_list,
        "stats": cmd_stats,
        "export": cmd_export,
    }

    if args.command in commands:
        commands[args.command](args, db_path)
    else:
        # No subcommand → launch interactive browse or show recent
        if has_fzf() and sys.stdout.isatty() and not getattr(args, "no_fzf", False):
            conn = get_db(db_path)
            vault_dir = Path(os.environ.get("PROMPTVAULT_VAULT", str(DEFAULT_VAULT_DIR)))
            cmd_search_interactive(conn, None, vault_dir, db_path)
        else:
            # Fallback: show recent conversations in plain mode
            args.count = 15
            args.no_fzf = True
            cmd_recent(args, db_path)


if __name__ == "__main__":
    main()
