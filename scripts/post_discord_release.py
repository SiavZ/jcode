#!/usr/bin/env python3
# Purpose: Announce a preview, self-dev or stable release once in Discord.
# Invariants: One release is announced at most once.
# Outbound module/file tree:
# scripts/post_discord_release.py
# ├── external: argparse [runtime]
# ├── external: git [runtime]
# ├── external: hashlib [runtime]
# ├── external: json [runtime]
# ├── external: os [runtime]
# ├── external: pathlib [runtime]
# ├── external: re [runtime]
# ├── external: subprocess [runtime]
# ├── external: sys [runtime]
# ├── external: typing [runtime]
# ├── external: urllib [runtime]
# ├── scripts/discord_gallery.py
# ├── scripts/discord_gallery_message.py
# ├── scripts/discord_release_attachments.py
# ├── scripts/discord_release_delivery.py
# ├── scripts/discord_release_message.py
# └── scripts/discord_release_text.py
"""Post one GitHub release announcement to a Discord webhook.

The release workflow publishes releases with GitHub's built-in GITHUB_TOKEN.
GitHub deliberately suppresses most follow-up events created by that token, so
the publisher explicitly dispatches the same workflow used for external release
events and manual backfills.

Optional changelog/discord/<tag>.json files contain ordered sections of a
single announcement. Never send a continuation, even for older manifests.
An unresolved `pending` checkpoint requires manual reconciliation: confirm
whether Discord received the message, then replace its state with
`sent:<message-id>` if delivered, or remove that checkpoint only after
confirming no message was delivered.
Never simply rerun or delete a pending checkpoint after an uncertain delivery.
The workflow's per-tag concurrency group must serialize runs of this script.
"""

from __future__ import annotations

import argparse
import hashlib
from pathlib import Path
import json
import os
import re
import subprocess
import sys
import urllib.error
import urllib.parse
import urllib.request
from typing import Any

sys.path.insert(0, str(Path(__file__).resolve().parent))
from discord_gallery import release_embeds
import discord_gallery_message as gallery
from discord_release_text import (  # noqa: E402
    already_announced, announcement_marker, DISCORD_LIMIT, SOURCE_REPOSITORY, STABLE_TAG,
    utf16_len,
)
from discord_release_message import format_message, format_override  # noqa: E402
from discord_release_delivery import post_to_discord  # noqa: E402
from discord_release_attachments import discover_selfdev_attachments  # noqa: E402
from discord_release_text import clean_selfdev_bullet  # noqa: E402,F401
from discord_release_delivery import build_discord_multipart, discord_files  # noqa: E402,F401


def github_request(
    url: str,
    *,
    token: str,
    method: str = "GET",
    payload: dict[str, Any] | None = None,
) -> dict[str, Any] | list[dict[str, Any]]:
    data = None if payload is None else json.dumps(payload).encode("utf-8")
    request = urllib.request.Request(
        url,
        data=data,
        method=method,
        headers={
            "Accept": "application/vnd.github+json",
            "Authorization": f"Bearer {token}",
            "Content-Type": "application/json",
            "User-Agent": "jcode-release-bot/2.0",
            "X-GitHub-Api-Version": "2022-11-28",
        },
    )
    with urllib.request.urlopen(request, timeout=30) as response:
        return json.load(response)


def fetch_release(*, repository: str, tag: str, token: str) -> dict[str, Any]:
    quoted_tag = urllib.parse.quote(tag, safe="")
    release = github_request(
        f"https://api.github.com/repos/{repository}/releases/tags/{quoted_tag}",
        token=token,
    )
    if not isinstance(release, dict):
        raise ValueError("Expected a single GitHub release")
    return release


def is_public_stable(release: dict[str, Any], repository: str, tag: str) -> bool:
    return (repository == SOURCE_REPOSITORY and STABLE_TAG.fullmatch(tag) is not None
            and type(release.get("id")) is int and release["id"] > 0
            and release.get("tag_name") == tag and release.get("draft") is False
            and release.get("prerelease") is False and bool(release.get("published_at"))
            and release.get("html_url") == f"https://github.com/{repository}/releases/tag/{tag}")


ANNOUNCEMENT_DIR = Path(__file__).resolve().parent.parent / "changelog" / "discord"


def is_git_stale_announcement(discord_path: Path, changelog_path: Path) -> bool:
    """Return True if changelog_path was updated after discord_path in git."""
    repo_dir = changelog_path.parent
    try:
        discord_dirty = subprocess.run(
            ["git", "-C", str(repo_dir), "status", "--porcelain", "--", str(discord_path)],
            capture_output=True,
            text=True,
            check=False,
        )
        changelog_dirty = subprocess.run(
            ["git", "-C", str(repo_dir), "status", "--porcelain", "--", str(changelog_path)],
            capture_output=True,
            text=True,
            check=False,
        )
        if discord_dirty.returncode == 0 and discord_dirty.stdout.strip():
            return False
        if changelog_dirty.returncode == 0 and changelog_dirty.stdout.strip():
            return True
        discord_rev = subprocess.run(
            ["git", "-C", str(repo_dir), "log", "-1", "--format=%H", "--", str(discord_path)],
            capture_output=True,
            text=True,
            check=False,
        )
        changelog_rev = subprocess.run(
            ["git", "-C", str(repo_dir), "log", "-1", "--format=%H", "--", str(changelog_path)],
            capture_output=True,
            text=True,
            check=False,
        )
    except OSError:
        return False
    if discord_rev.returncode != 0 or changelog_rev.returncode != 0:
        return False
    d_sha = discord_rev.stdout.strip()
    c_sha = changelog_rev.stdout.strip()
    if not (re.fullmatch(r"[0-9a-f]{40}", d_sha) and re.fullmatch(r"[0-9a-f]{40}", c_sha)):
        return False
    if d_sha == c_sha:
        return False
    ancestor = subprocess.run(
        ["git", "-C", str(repo_dir), "merge-base", "--is-ancestor", d_sha, c_sha],
        capture_output=True,
        check=False,
    )
    return ancestor.returncode == 0


def _resolve_attachment_paths(raw_list: Any) -> list[Path]:
    if raw_list is None:
        return []
    if not isinstance(raw_list, list):
        raise ValueError("attachments must be an array of relative file paths")
    base = ANNOUNCEMENT_DIR.resolve()
    resolved: list[Path] = []
    for item in raw_list:
        if not isinstance(item, str) or not item.strip():
            raise ValueError("each attachment must be a nonempty relative path string")
        candidate = (base / item).resolve()
        try:
            candidate.relative_to(base)
        except ValueError as error:
            raise ValueError(f"attachment {item!r} escapes {ANNOUNCEMENT_DIR}") from error
        if not candidate.is_file():
            raise ValueError(f"attachment {item!r} does not exist")
        resolved.append(candidate)
    return resolved


def load_announcement_parts(tag: str) -> list[tuple[str, list[Path]]] | None:
    # Tags must never escape the checked-in announcement directory.
    if not re.fullmatch(r"[A-Za-z0-9][A-Za-z0-9._-]*", tag):
        return None
    path = ANNOUNCEMENT_DIR / f"{tag}.json"
    if not path.exists():
        return None
    expected_changelog_sha: str | None = None
    top_attachments: list[Path] = []
    parts: list[tuple[str, list[Path]]] = []
    try:
        parsed = json.loads(path.read_text(encoding="utf-8"))
        if isinstance(parsed, dict):
            messages = parsed.get("messages")
            sha_value = parsed.get("changelog_sha256")
            if sha_value is not None:
                if not isinstance(sha_value, str) or not re.fullmatch(r"[0-9a-f]{64}", sha_value):
                    raise ValueError("changelog_sha256 must be a 64-char lowercase hex sha256")
                expected_changelog_sha = sha_value
            top_attachments = _resolve_attachment_paths(parsed.get("attachments"))
        else:
            messages = parsed
        if not isinstance(messages, list) or not messages:
            raise ValueError("expected a nonempty array of content strings")
        for index, entry in enumerate(messages):
            if isinstance(entry, str):
                content = entry
                entry_attachments: list[Path] = []
            elif isinstance(entry, dict):
                content = entry.get("content")
                entry_attachments = _resolve_attachment_paths(entry.get("attachments"))
            else:
                raise ValueError(f"message {index + 1} must be a string or object")
            if not isinstance(content, str) or not content.strip():
                raise ValueError(f"message {index + 1} must be a nonempty string")
            # The wire limit applies once to the combined, formatted post. Authors
            # need not divide a full changelog into 2,000-unit chunks anymore.
            combined_attachments = (top_attachments if index == 0 else []) + entry_attachments
            parts.append((content, combined_attachments))
    except (OSError, ValueError, UnicodeError) as error:
        raise RuntimeError(f"Invalid Discord announcement {path}: {error}") from error

    changelog_path = ANNOUNCEMENT_DIR.parent / f"{tag}.json"
    if changelog_path.exists():
        if expected_changelog_sha is not None:
            actual_sha = hashlib.sha256(changelog_path.read_bytes()).hexdigest()
            if actual_sha != expected_changelog_sha:
                print(
                    f"::warning::Ignoring stale Discord announcement {path}: "
                    f"changelog_sha256 does not match {changelog_path}; "
                    "falling back to GitHub release notes.",
                    file=sys.stderr,
                )
                return None
        elif is_git_stale_announcement(path, changelog_path):
            print(
                f"::warning::Ignoring stale Discord announcement {path}: "
                f"{changelog_path} was updated in a newer commit; "
                "falling back to GitHub release notes.",
                file=sys.stderr,
            )
            return None
    return parts


def load_announcement(tag: str) -> list[str] | None:
    parts = load_announcement_parts(tag)
    return None if parts is None else [content for content, _ in parts]


def multipart_marker(tag: str, digest: str, index: int, state: str) -> str:
    return f"<!-- jcode-discord-part:{tag}:{digest}:{index}:{state} -->"


def delivery_records(body: str, tag: str) -> list[tuple[str, str, str]]:
    # Existing releases can contain one checkpoint per part of an older post.
    return re.findall(r"<!-- jcode-discord-part:" + re.escape(tag)
                      + r":([^:]+):(\d+):([^ ]+) -->", body)


def announce_once(
    *,
    repository: str,
    release: dict[str, Any],
    tag: str,
    token: str,
    webhook_url: str,
    content: str,
    attachments: list[Path],
) -> str | None:
    if not content.strip() or utf16_len(content) > DISCORD_LIMIT:
        raise ValueError("Invalid Discord announcement length")
    # Keep the single-part digest and marker format compatible with existing
    # receipts. A partial legacy delivery must never restart as a new post.
    digest = gallery.content_digest(content)
    body = release.get("body") or ""
    records = delivery_records(body, tag)
    marker = announcement_marker(tag)

    def persist(updated: str) -> None:
        github_request(
            f"https://api.github.com/repos/{repository}/releases/{release['id']}",
            token=token, method="PATCH", payload={"body": updated},
        )

    if records:
        if len(records) != 1 or records[0][:2] != (digest, "1"):
            raise RuntimeError("Announcement content changed or legacy delivery incomplete. Reconcile manually")
        if not re.fullmatch(r"sent:\S+", records[0][2]):
            raise RuntimeError("Unresolved Discord pending delivery. Reconcile manually before retrying")
        # A confirmed receipt is enough to repair a missing final marker.
        persist(f"{body.rstrip()}\n\n{marker}\n")
        return None

    stable = is_public_stable(release, repository, tag)
    if repository == SOURCE_REPOSITORY and STABLE_TAG.fullmatch(tag):
        gallery.validated_webhook(webhook_url)
        if not stable and release.get("prerelease") is not True:
            raise RuntimeError("Stable release identity or publication metadata mismatch")
        if gallery.RECEIPT in body:
            raise RuntimeError("Orphaned Discord gallery receipt. Reconcile manually")
    embeds = release_embeds("jcode", tag) if stable else []
    pending = multipart_marker(tag, digest, 1, "pending")
    persist(f"{body.rstrip()}\n\n{pending}\n")
    message_id = None
    try:
        message = post_to_discord(
            webhook_url=webhook_url, content=content, attachments=attachments or None, embeds=embeds,
        )
        if stable and not re.fullmatch(gallery.SNOWFLAKE, str(message["id"])):
            raise RuntimeError("Invalid Discord receipt ID")
        message_id = str(message["id"])
        print(f"Posted {tag} to Discord as message {message_id}")
        # Preserve edits made during delivery. Record the ID and final marker
        # in the same write, leaving the pending barrier on uncertain delivery.
        latest = fetch_release(repository=repository, tag=tag, token=token)
        body = latest.get("body") or ""
        if latest["id"] != release["id"] or pending not in body:
            raise RuntimeError("Pending checkpoint disappeared during delivery")
        receipt = multipart_marker(tag, digest, 1, f"sent:{message_id}")
        body = body.replace(pending, receipt)
        if marker not in body:
            body = f"{body.rstrip()}\n\n{marker}\n"
        # Only a new confirmed stable delivery opts in, even when the reviewed
        # images aren't online yet. Never upgrade historical or repaired markers.
        if stable and is_public_stable(latest, repository, tag) and gallery.RECEIPT not in body:
            body = body.rstrip() + "\n" + gallery.receipt("jcode", tag, message_id, content)
        persist(body)
    except Exception as error:
        # Transport exceptions can contain the webhook token.
        detail = (f"Discord delivery or receipt uncertain for {tag} ({type(error).__name__}). "
                  "Reconcile the pending checkpoint with Discord before retrying.")
        if message_id is None:
            raise RuntimeError(detail) from None
        print(f"::warning::{detail}", file=sys.stderr)
    return message_id


def parse_args() -> argparse.Namespace:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--tag", default=os.environ.get("GITHUB_REF_NAME"))
    parser.add_argument("--repository", default=os.environ.get("GITHUB_REPOSITORY"))
    return parser.parse_args()


def required(value: str | None, description: str) -> str:
    if value:
        return value
    raise SystemExit(f"Missing {description}")


def announce_release(
    *, repository: str, tag: str, token: str, webhook_url: str
) -> str | None:
    release = fetch_release(repository=repository, tag=tag, token=token)
    if release.get("draft"):
        raise RuntimeError(f"Refusing to announce draft release {tag}")
    if (re.fullmatch(r"v1\.0\.0-preview\.[1-9][0-9]*", tag)
            and release.get("prerelease") is not True):
        raise RuntimeError(f"Refusing preview announcement for non-prerelease {tag}")

    body = release.get("body") or ""
    if already_announced(body, tag):
        print(f"Discord announcement for {tag} is already recorded; skipping")
        return None

    parts = load_announcement_parts(tag)
    if parts is not None:
        content = format_override([text for text, _ in parts], release["html_url"])
        attachments = [path for _, files in parts for path in files]
    else:
        content = format_message(
            tag=tag, name=release.get("name") or tag, body=body, url=release["html_url"],
        )
        attachments = discover_selfdev_attachments(tag=tag, body=body)

    return announce_once(
        repository=repository, release=release, tag=tag, token=token,
        webhook_url=webhook_url, content=content, attachments=attachments,
    )


def main() -> int:
    args = parse_args()
    tag = required(args.tag, "release tag (--tag or GITHUB_REF_NAME)")
    repository = required(
        args.repository, "GitHub repository (--repository or GITHUB_REPOSITORY)"
    )
    token = required(
        os.environ.get("GH_TOKEN") or os.environ.get("GITHUB_TOKEN"), "GH_TOKEN"
    )
    webhook_url = required(
        os.environ.get("DISCORD_RELEASE_WEBHOOK"), "DISCORD_RELEASE_WEBHOOK"
    )

    try:
        announce_release(
            repository=repository,
            tag=tag,
            token=token,
            webhook_url=webhook_url,
        )
        return 0
    except urllib.error.HTTPError as error:
        detail = error.read().decode("utf-8", errors="replace")
        print(f"HTTP {error.code} while announcing {tag}: {detail}", file=sys.stderr)
        return 1
    except (RuntimeError, ValueError, urllib.error.URLError) as error:
        print(f"Could not announce {tag}: {error}", file=sys.stderr)
        return 1


if __name__ == "__main__":
    raise SystemExit(main())
