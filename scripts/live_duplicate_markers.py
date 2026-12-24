# Purpose: Seed a session with unique markers and count how often each one is shown.
# Invariants: A marker is unique inside one run.
# Outbound module/file tree:
# scripts/live_duplicate_markers.py
# ├── external: dataclasses [runtime]
# ├── external: json [runtime]
# ├── external: pathlib [runtime]
# ├── external: time [runtime]
# └── external: uuid [runtime]
"""Seed a session with unique markers and count how often each one is shown."""

from __future__ import annotations

import json
import time
import uuid
from dataclasses import dataclass
from pathlib import Path

# ──────────────────────────────────────────────────────────────────────────────
# session seeding
# ──────────────────────────────────────────────────────────────────────────────

@dataclass
class SeededSession:
    session_id: str
    markers: dict[str, int]   # marker -> expected occurrence count in truth


def now_iso() -> str:
    return time.strftime("%Y-%m-%dT%H:%M:%S.000000000Z", time.gmtime())


def make_stored_message(role: str, blocks: list[dict],
                        display_role: str | None = None) -> dict:
    msg = {
        "id": f"message_{uuid.uuid4().hex}",
        "role": role,
        "content": blocks,
        "timestamp": now_iso(),
    }
    if display_role:
        msg["display_role"] = display_role
    return msg


def seed_session(home: Path, working_dir: str, turns: int = 3) -> SeededSession:
    """Write a session transcript with assistant commentary + tool calls.

    Every assistant text, tool_use input, and tool_result carries a unique
    MARK_xxxx token so duplication can be counted unambiguously.
    """
    sessions_dir = home / "sessions"
    sessions_dir.mkdir(parents=True, exist_ok=True)

    session_id = f"session_repro_{int(time.time()*1000)}_{uuid.uuid4().hex[:16]}"
    markers: dict[str, int] = {}

    def mark(tag: str) -> str:
        token = f"MARK_{tag}"
        markers[token] = 1
        return token

    messages: list[dict] = []
    # opening user turn
    messages.append(make_stored_message("user", [
        {"type": "text", "text": f"{mark('USER_OPEN')} please run the repro tasks"}
    ]))

    for i in range(turns):
        a_text = mark(f"ASSIST_{i:02d}")
        t_in = mark(f"TOOLIN_{i:02d}")
        t_out = mark(f"TOOLOUT_{i:02d}")
        tool_id = f"toolu_{uuid.uuid4().hex[:20]}"
        # assistant commentary + a tool call (mirrors the issue's pattern)
        messages.append(make_stored_message("assistant", [
            {"type": "text", "text": f"{a_text} I'll inspect step {i}."},
            {"type": "tool_use", "id": tool_id, "name": "bash",
             "input": {"command": f"echo {t_in}", "intent": f"repro step {i}"}},
        ]))
        # tool result comes back on the user turn
        messages.append(make_stored_message("user", [
            {"type": "tool_result", "tool_use_id": tool_id,
             "content": f"{t_out} step {i} ok"},
        ]))

    # final assistant summary
    messages.append(make_stored_message("assistant", [
        {"type": "text", "text": f"{mark('ASSIST_FINAL')} all steps complete"}
    ]))

    session = {
        "id": session_id,
        "parent_id": None,
        "title": "repro-314",
        "created_at": now_iso(),
        "updated_at": now_iso(),
        "messages": messages,
        "provider_key": "openai",
        "model": "gpt-5.5",
        "reasoning_effort": "low",
        "is_canary": False,
        "testing_build": None,
        "working_dir": working_dir,
        "short_name": "repro",
        "status": "Active",
        "last_pid": None,
        "last_active_at": now_iso(),
        "is_debug": True,
        "saved": False,
        "env_snapshots": [],
    }

    path = sessions_dir / f"{session_id}.json"
    path.write_text(json.dumps(session, indent=2))
    return SeededSession(session_id=session_id, markers=markers)


# ──────────────────────────────────────────────────────────────────────────────
# detection
# ──────────────────────────────────────────────────────────────────────────────

def count_markers_in_display(history_json: str, markers: dict[str, int]) -> dict[str, int]:
    """Count how many display_messages contain each marker."""
    counts = {m: 0 for m in markers}
    try:
        msgs = json.loads(history_json)
    except json.JSONDecodeError:
        return counts
    for m in msgs:
        blob = json.dumps(m)
        for marker in markers:
            if marker in blob:
                counts[marker] += 1
    return counts


def count_markers_in_text(text: str, markers: dict[str, int]) -> dict[str, int]:
    return {m: text.count(m) for m in markers}


@dataclass
class StageResult:
    stage: str
    client: str
    display_count: int
    duplicates: dict[str, int]   # marker -> count, only where count > 1
    error: str | None = None


def diff_stage(stage: str, client_name: str, history_json: str,
               markers: dict[str, int]) -> StageResult:
    try:
        msgs = json.loads(history_json)
        n = len(msgs)
    except json.JSONDecodeError:
        return StageResult(stage, client_name, 0, {}, error="non-JSON history")
    counts = count_markers_in_display(history_json, markers)
    dups = {m: c for m, c in counts.items() if c > markers[m]}
    return StageResult(stage, client_name, n, dups)
