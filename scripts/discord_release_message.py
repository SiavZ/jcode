# Purpose: Build the Discord message of a preview, self-dev or stable release.
# Invariants: Building a message sends nothing.
# Outbound module/file tree:
# scripts/discord_release_message.py
# ├── external: git [runtime]
# ├── external: html [runtime]
# ├── external: re [runtime]
# ├── external: subprocess [runtime]
# └── scripts/discord_release_text.py
"""Build the Discord message for a preview, self-dev or stable release."""

from __future__ import annotations

import html
import re
import subprocess

from discord_release_text import (
    clean_selfdev_bullet, COMMIT_LINE, DISCORD_LIMIT, ESCAPED_MARKDOWN, is_visual_change,
    MORE_COMMITS_BULLET, RAW_URL, release_notes_for_discord, truncate_stable_message,
    truncate_utf16, utf16_len,
)


def preview_commit_lines(notes: str) -> list[str]:
    """Return `- subject` bullets from the generated `## Commits` section."""
    section = re.search(r"^## Commits[^\S\n]*\n(.*?)(?=^## |\Z)", notes,
                        flags=re.MULTILINE | re.DOTALL)
    if not section:
        return []
    lines = []
    for raw in section.group(1).splitlines():
        match = COMMIT_LINE.match(raw.strip())
        if match:
            # Unescape GitHub markdown escapes from preview_notes.py while keeping
            # any stray URL wrapped so the release link stays the only active one.
            subject = ESCAPED_MARKDOWN.sub(r"\1", html.unescape(match.group(1)))
            subject = RAW_URL.sub(r"<\g<0>>", subject)
            lines.append(f"- {subject}")
    return lines


def resolve_selfdev_version(*, sha: str, name: str) -> str | None:
    if match := re.search(r"\bv\d+\.\d+\.\d+(?:-[0-9A-Za-z.-]+)?\b", name):
        return match.group(0)
    try:
        raw = subprocess.check_output(
            ["git", "show", f"{sha}:Cargo.toml"],
            stderr=subprocess.DEVNULL,
            text=True,
        )
    except (OSError, subprocess.CalledProcessError):
        return None
    in_package = False
    for line in raw.splitlines():
        trimmed = line.strip()
        if trimmed.startswith("["):
            in_package = trimmed == "[package]"
            continue
        if in_package and (ver := re.match(r'^version\s*=\s*"([^"]+)"', trimmed)):
            return f"v{ver.group(1)}-dev"
    return None


def format_message(*, tag: str, name: str, body: str, url: str) -> str:
    if match := re.fullmatch(r"selfdev-linux-([0-9a-f]{40})", tag):
        version = resolve_selfdev_version(sha=match[1], name=name)
        heading = (
            f"## jcode {version} · Linux prerelease"
            if version
            else "## jcode · Linux prerelease"
        )
        header = [heading, f"Linux x86_64 · Build `{match[1][:9]}`"]
        links = f"[Download & release notes](<{url}>)"
        comparison = re.search(
            r"^\[View all ([0-9]+) commits?\]\(https://github\.com/1jehuang/jcode/compare/([0-9a-f]{40})\.\.\.([0-9a-f]{40})\)$",
            body,
            re.M,
        )
        total_commits: int | None = None
        if comparison and comparison[3] == match[1]:
            total_commits = int(comparison[1])
            label = "1 commit" if total_commits == 1 else f"All {comparison[1]} commits"
            links += f" · [{label}](<https://github.com/1jehuang/jcode/compare/{comparison[2]}...{match[1]}>)"

        def extract_bullets(heading: str) -> list[str]:
            section = re.search(
                rf"^## {re.escape(heading)}[ \t]*\n(.*?)(?=^#|^<!--|\Z)",
                body,
                re.M | re.S,
            )
            if not section:
                return []
            extracted: list[str] = []
            for raw in re.findall(r"^[-*] (\S[^\n]*)", section[1], re.M):
                cleaned = clean_selfdev_bullet(raw)
                if cleaned and not MORE_COMMITS_BULLET.match(cleaned):
                    extracted.append(cleaned)
            return extracted

        highlights = extract_bullets("Highlights")
        bundled_raw = extract_bullets("Bundled changes")
        seen_highlights = {item.casefold() for item in highlights}
        bundled = [item for item in bundled_raw if item.casefold() not in seen_highlights]
        deduped_count = len(bundled_raw) - len(bundled)

        install_hint = "Switch & live-update: `curl -fsSL https://jcode.sh/install | bash -s -- --prerelease`"
        footer = ["", install_hint, links]
        lines = list(header)
        footer_units = utf16_len("\n".join(footer)) + 1

        def remaining_units() -> int:
            return DISCORD_LIMIT - utf16_len("\n".join(lines)) - footer_units

        def append_highlight_section(title: str, items: list[str]) -> None:
            if not items:
                return
            section_overhead = utf16_len(f"\n\n{title}")
            if remaining_units() <= section_overhead + 16:
                return
            lines.extend(["", title])
            omitted = 0
            for idx, item in enumerate(items):
                text = truncate_utf16(item, 360)
                bullet = f"- {text}"
                more_left = len(items) - idx - 1
                reserve = (
                    utf16_len(f"\n- … and {more_left} more")
                    if more_left > 0
                    else 0
                )
                if utf16_len(bullet) + 1 + reserve > remaining_units():
                    if idx == 0:
                        avail = remaining_units() - 3 - reserve
                        if avail > 10:
                            lines.append("- " + truncate_utf16(text, avail))
                            continue
                    omitted = len(items) - idx
                    break
                lines.append(bullet)
            if omitted > 0:
                more_line = f"- … and {omitted} more"
                if utf16_len(more_line) + 1 <= remaining_units():
                    lines.append(more_line)

        if highlights:
            visual_highlights = [item for item in highlights if is_visual_change(item)]
            other_highlights = [item for item in highlights if not is_visual_change(item)]
            if visual_highlights and other_highlights:
                append_highlight_section("**Visual & UI**", visual_highlights)
                append_highlight_section("**What changed**", other_highlights)
            elif visual_highlights:
                append_highlight_section("**Visual & UI**", visual_highlights)
            else:
                append_highlight_section("**What changed**", other_highlights)

        if bundled:
            heading = (
                f"**Bundled commits ({total_commits})**"
                if total_commits is not None and total_commits > 1
                else "**Bundled commits**"
            )
            section_overhead = utf16_len(f"\n\n{heading}")
            if remaining_units() > section_overhead + 30:
                section_lines = ["", heading]
                added = 0
                for idx, item in enumerate(bundled):
                    text = truncate_utf16(item, 160)
                    bullet = f"- {text}"
                    remaining_in_list = len(bundled) - (idx + 1)
                    if total_commits is not None:
                        unshown_after = max(
                            remaining_in_list,
                            total_commits - (idx + 1) - deduped_count,
                        )
                    else:
                        unshown_after = remaining_in_list
                    noun = "commit" if unshown_after == 1 else "commits"
                    reserve = (
                        utf16_len(f"\n- … and {unshown_after} more {noun}")
                        if unshown_after > 0
                        else 0
                    )
                    candidate_units = (
                        utf16_len("\n".join(lines + section_lines + [bullet]))
                        + footer_units
                        + reserve
                    )
                    if candidate_units > DISCORD_LIMIT:
                        break
                    section_lines.append(bullet)
                    added += 1
                if added > 0:
                    lines.extend(section_lines)
                    if total_commits is not None:
                        unshown = max(
                            len(bundled) - added,
                            total_commits - added - deduped_count,
                        )
                    else:
                        unshown = len(bundled) - added
                    if unshown > 0:
                        noun = "commit" if unshown == 1 else "commits"
                        more_line = f"- … and {unshown} more {noun}"
                        if utf16_len(more_line) + 1 <= remaining_units():
                            lines.append(more_line)

        lines.extend(footer)
        return "\n".join(lines)
    if re.fullmatch(r"v1\.0\.0-preview\.[1-9][0-9]*", tag):
        # An arbitrary URL cannot both fit Discord and remain intact. Fall back
        # to the project's downloads page instead of emitting a broken link.
        download_url = url if len(url) <= 256 else "https://github.com/1jehuang/jcode/releases"
        # Minimal format: one header line with the single release link, then
        # the bare commit titles. No setup prose, no per-commit links.
        header = f"**jcode {tag[:120]}** (preview) {download_url}\n"
        commits = preview_commit_lines(release_notes_for_discord(body))
        if not commits:
            return header.rstrip()
        lines: list[str] = []
        used = utf16_len(header)
        for index, line in enumerate(commits):
            more = f"… {len(commits) - index} more"
            # Always reserve room for the overflow line unless this is the last.
            reserve = 0 if index == len(commits) - 1 else utf16_len(more) + 1
            if used + utf16_len(line) + 1 + reserve > DISCORD_LIMIT:
                lines.append(more)
                break
            lines.append(line)
            used += utf16_len(line) + 1
        return header + "\n".join(lines)
    title = f"## {tag}" + (f" — {name}" if name and name != tag else "")
    notes = release_notes_for_discord(body)
    message = title if not notes else f"{title}\n{notes}"
    return truncate_stable_message(message, url)


def format_override(sections: list[str], url: str) -> str:
    """The legacy `messages` array describes sections, not separate posts."""
    text = ""
    for section in sections:
        section = section.strip()
        continuation = re.match(r"(#{1,6} .+) \(continued\)\n", section, re.I)
        if continuation and continuation[1] in text.splitlines():
            text += "\n" + section[continuation.end():].lstrip()
        else:
            text += ("\n\n" if text else "") + section
    return truncate_stable_message(text, url)
