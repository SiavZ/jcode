# Purpose: Send one announcement with its attachments to a Discord webhook.
# Invariants: Announcement text cannot mention people and a reply without a message id is an error.
# Outbound module/file tree:
# scripts/discord_release_delivery.py
# ├── external: io [runtime]
# ├── external: json [runtime]
# ├── external: mimetypes [runtime]
# ├── external: pathlib [runtime]
# ├── external: re [runtime]
# ├── external: typing [runtime]
# ├── external: urllib [runtime]
# ├── external: uuid [runtime]
# └── external: zipfile [runtime]
"""Send one announcement, with its attachments, to a Discord webhook."""

from __future__ import annotations

import io
import mimetypes
from pathlib import Path
import json
import re
import urllib.parse
import urllib.request
import uuid
import zipfile
from typing import Any

DISCORD_FILE_LIMIT = 10


def discord_webhook_url(webhook_url: str) -> str:
    parts = urllib.parse.urlsplit(webhook_url)
    query = urllib.parse.parse_qsl(parts.query, keep_blank_values=True)
    query = [(key, value) for key, value in query if key != "wait"]
    query.append(("wait", "true"))
    return urllib.parse.urlunsplit(
        (
            parts.scheme,
            parts.netloc,
            parts.path,
            urllib.parse.urlencode(query),
            parts.fragment,
        )
    )


def discord_files(attachments: list[Path]) -> list[tuple[str, bytes]]:
    """Keep previews in order and bundle overflow rather than sending another post."""
    attachments = list(dict.fromkeys(attachments))
    if len(attachments) <= DISCORD_FILE_LIMIT:
        return [(path.name, path.read_bytes()) for path in attachments]
    previews = attachments[:DISCORD_FILE_LIMIT - 1]
    extra = io.BytesIO()
    with zipfile.ZipFile(extra, "w") as archive:
        for index, path in enumerate(attachments[len(previews):], len(previews) + 1):
            name = path.name.replace("\\", "_")
            archive.writestr(f"{index:02d}-{name}", path.read_bytes())
    return [(path.name, path.read_bytes()) for path in previews] + [
        ("more-comparisons.zip", extra.getvalue())
    ]


def build_discord_multipart(
    *, payload: dict[str, Any], attachments: list[Path]
) -> tuple[bytes, str]:
    boundary = f"----jcode-discord-{uuid.uuid4().hex}"
    chunks: list[bytes] = []
    payload_bytes = json.dumps(payload).encode("utf-8")
    chunks.extend([
        f"--{boundary}\r\n".encode("ascii"),
        b'Content-Disposition: form-data; name="payload_json"\r\n',
        b"Content-Type: application/json\r\n\r\n",
        payload_bytes,
        b"\r\n",
    ])
    for index, (filename, data) in enumerate(discord_files(attachments)):
        mime_type = mimetypes.guess_type(filename)[0] or "application/octet-stream"
        filename = re.sub(r'["\r\n\\]', "_", filename)
        chunks.extend([
            f"--{boundary}\r\n".encode("ascii"),
            (
                f'Content-Disposition: form-data; name="files[{index}]"; '
                f'filename="{filename}"\r\n'
            ).encode("utf-8"),
            f"Content-Type: {mime_type}\r\n\r\n".encode("ascii"),
            data,
            b"\r\n",
        ])
    chunks.append(f"--{boundary}--\r\n".encode("ascii"))
    return b"".join(chunks), f"multipart/form-data; boundary={boundary}"


def post_to_discord(
    *, webhook_url: str, content: str, attachments: list[Path] | None = None,
    embeds: list[dict[str, Any]] | None = None,
) -> dict[str, Any]:
    payload = {
        "content": content,
        # Release notes are generated from commit subjects. Never let
        # them turn @everyone or user-looking text into real mentions.
        "allowed_mentions": {"parse": []},
    }
    if embeds:
        payload["embeds"] = embeds
    if attachments:
        data, content_type = build_discord_multipart(
            payload=payload, attachments=attachments
        )
    else:
        data = json.dumps(payload).encode("utf-8")
        content_type = "application/json"
    request = urllib.request.Request(
        discord_webhook_url(webhook_url),
        data=data,
        headers={
            "Content-Type": content_type,
            "User-Agent": "jcode-release-bot/2.0",
        },
    )
    with urllib.request.urlopen(request, timeout=30) as response:
        result = json.load(response)
    if not result.get("id"):
        raise RuntimeError("Discord accepted the webhook but returned no message id")
    return result
