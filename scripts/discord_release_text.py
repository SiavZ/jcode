# Purpose: Hold the limits, markers and text rules of Discord release announcements.
# Invariants: It only holds rules and sends nothing.
# Outbound module/file tree:
# scripts/discord_release_text.py
# ├── external: html [runtime]
# └── external: re [runtime]
"""Shared limits, markers and text rules for Discord release announcements."""

from __future__ import annotations

import html
import re

DISCORD_LIMIT = 2_000
SOURCE_REPOSITORY = "1jehuang/jcode"
STABLE_TAG = re.compile(r"v[0-9]+\.[0-9]+\.[0-9]+")
MARKER_PREFIX = "jcode-discord-announced"
PLATFORM_BLOCK = re.compile(
    r"\n?<!-- jcode-platform-availability:start -->.*?"
    r"<!-- jcode-platform-availability:end -->\n?",
    flags=re.DOTALL,
)
DISCORD_COMMENT_MARKER = re.compile(r"\n?<!-- jcode-discord-[^>]*-->\n?")


def announcement_marker(tag: str) -> str:
    return f"<!-- {MARKER_PREFIX}:{tag} -->"


def already_announced(body: str, tag: str) -> bool:
    return announcement_marker(tag) in body


def release_notes_for_discord(body: str) -> str:
    body = PLATFORM_BLOCK.sub("\n", body)
    body = DISCORD_COMMENT_MARKER.sub("\n", body)
    # Suppress Discord link preview cards on bare Full changelog compare links.
    body = re.sub(
        r"^(\*\*Full changelog\*\*:\s+)(https?://[^\s<>]+)$",
        r"\1<\2>",
        body,
        flags=re.MULTILINE,
    )
    return re.sub(r"\n{3,}", "\n\n", body).strip()


COMMIT_LINE = re.compile(r"^- \[[0-9a-f]{4,40}\]\([^)]*\) (.+)$")
ESCAPED_MARKDOWN = re.compile(r"\\([\\`*_{}\[\]()<>#~|+=.-])")
RAW_URL = re.compile(r"(?<!<)https?://[^\s<>()]+")
MORE_COMMITS_BULLET = re.compile(r"^…\s+and\s+\d+\s+more\s+commits?\b", re.I)
VISUAL_CHANGE_RE = re.compile(
    r"\b("
    r"tui|ui|ux|visual|design|layout|theme|palette|color|render(?:ing|er|ed)?|"
    r"banner|header|footer|sidebar|widget|status\s+bar|picker|modal|overlay|"
    r"card|markdown|mermaid|spacing|align(?:ment)?|wrap(?:ping)?|truncat(?:e|ion)|"
    r"animation|spinner|onboarding|progress\s+card|scroll(?:bar|ing)?|diff\s+view|"
    r"pane|border|font|icon|glyph|screenshot"
    r")\b",
    re.I,
)


def is_visual_change(bullet: str) -> bool:
    return bool(VISUAL_CHANGE_RE.search(bullet))


def utf16_len(text: str) -> int:
    return len(text.encode("utf-16-le")) // 2


def truncate_utf16(text: str, max_units: int, suffix: str = "…") -> str:
    if utf16_len(text) <= max_units:
        return text
    budget = max(0, max_units - utf16_len(suffix))
    out: list[str] = []
    used = 0
    for ch in text:
        width = utf16_len(ch)
        if used + width > budget:
            break
        out.append(ch)
        used += width
    prefix = "".join(out)
    if " " in prefix:
        last_space = prefix.rfind(" ")
        if utf16_len(prefix[:last_space]) >= budget // 2:
            prefix = prefix[:last_space]
    if prefix.count("`") % 2 == 1:
        last_tick = prefix.rfind("`")
        if last_tick > 0:
            prefix = prefix[:last_tick]
    prefix = prefix.rstrip(" ,;:([{-")
    if not prefix:
        prefix = "".join(out).rstrip()
    return prefix + suffix


def clean_selfdev_bullet(raw: str) -> str:
    text = html.unescape(raw.strip())
    text = ESCAPED_MARKDOWN.sub(r"\1", text)
    text = text.replace("@", "＠")
    text = RAW_URL.sub(r"<\g<0>>", text)
    text = " ".join(text.split())
    # Older GitHub releases may contain bullets truncated mid-backtick span;
    # strip a dangling unclosed backtick before the ellipsis so Discord markdown stays valid.
    if text.endswith("…") and text.count("`") % 2 == 1:
        last_tick = text.rfind("`")
        if last_tick > 0:
            text = text[:last_tick].rstrip(" ,;:([{-") + "…"
    return text


def truncate_stable_message(message: str, url: str) -> str:
    if utf16_len(message) <= DISCORD_LIMIT:
        return message
    suffix = f"\n… (full notes: <{url}>)"
    budget = DISCORD_LIMIT - utf16_len(suffix)
    if budget < 1:
        raise ValueError("Release URL is too long for a Discord announcement")
    # Prefer complete bullets. Do not end the digest with an empty section.
    lines: list[str] = []
    remaining = budget
    for line in message.splitlines():
        cost = utf16_len(line) + (1 if lines else 0)
        if cost > remaining:
            break
        lines.append(line)
        remaining -= cost
    while lines and (not lines[-1].strip() or re.match(r"^#{1,6}\s", lines[-1])):
        lines.pop()
    # Even an unusually long first paragraph should have a useful preview.
    prefix = "\n".join(lines).rstrip() or truncate_utf16(message, budget, suffix="")
    return prefix + suffix
