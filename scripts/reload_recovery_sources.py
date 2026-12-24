# Purpose: Collect reload recovery evidence from logs, traces, records and transcripts.
# Invariants: The evidence files are only read.
# Outbound module/file tree:
# scripts/reload_recovery_sources.py
# ├── external: collections [runtime]
# ├── external: json [runtime]
# ├── external: pathlib [runtime]
# ├── external: re [runtime]
# └── scripts/reload_recovery_records.py
"""Collect reload recovery evidence from logs, traces, durable records and transcripts."""

from __future__ import annotations

import json
import pathlib
import re
from collections import defaultdict

from reload_recovery_records import add_event, Event, IntentRecord

PERSISTED_RE = re.compile(
    r"reload recovery store: persisted intent reload_id=(reload_[^ ]+) session=([^ ]+) role=([^ ]+)"
)
CLAIMED_RE = re.compile(
    r"reload recovery store: claimed intent reload_id=(reload_[^ ]+) session=([^ ]+) role=([^ ]+)"
)
ATTACHED_RE = re.compile(
    r"reload recovery store: attached pending intent reload_id=(reload_[^ ]+) session=([^ ]+) role=([^ ]+)"
)
DELIVERED_RE = re.compile(
    r"reload recovery store: delivered intent reload_id=(reload_[^ ]+) session=([^ ]+) role=([^ ]+) accepted_by=([^ ]+)"
)
NON_PENDING_RE = re.compile(
    r"reload recovery store: skipping non-pending intent session=([^ ]+) reload_id=(reload_[^ ]+) status=([^ ]+)"
)
HISTORY_QUEUE_RE = re.compile(
    r"History payload requested reload recovery continuation: session=([^ ]+) was_interrupted=([^ ]+)"
)
TUI_FLOW_RE = re.compile(
    r"reload recovery flow=([^ ]+) session_id=([^ ]+) outcome=([^ ]+) detail=(.*)"
)
HISTORY_SNAPSHOT_RE = re.compile(
    r"history_reload_recovery_snapshot: (?:using|attaching) server-owned recovery intent for session=([^ ]+)"
)
SEND_HISTORY_RE = re.compile(r"\[TIMING\] send_history write: session=([^, ]+)")
HIDDEN_SEND_RE = re.compile(r"Sending hidden continuation reminder \((\d+) chars\)")
MESSAGE_RUNNING_RE = re.compile(
    r"new_status=running old_status=[^ ]+ phase=member_status_updated .*session_id=([^ ]+)"
)
RELOAD_ID_RE = re.compile(r"reload_\d+_\d+")


def log_files(log_dir: pathlib.Path, max_log_files: int) -> list[pathlib.Path]:
    files = sorted(log_dir.glob("jcode-*.log"), key=lambda p: p.stat().st_mtime, reverse=True)
    return list(reversed(files[:max_log_files]))


def parse_logs(files: list[pathlib.Path]) -> tuple[dict[tuple[str, str], IntentRecord], list[Event]]:
    records: dict[tuple[str, str], IntentRecord] = {}
    session_latest_reload: dict[str, str] = {}
    global_hidden_sends: list[Event] = []

    for path in files:
        try:
            handle = path.open(errors="ignore")
        except OSError:
            continue
        with handle:
            for line_no, line in enumerate(handle, 1):
                text = line.rstrip("\n")

                if match := PERSISTED_RE.search(text):
                    reload_id, session_id, role = match.groups()
                    session_latest_reload[session_id] = reload_id
                    add_event(
                        records,
                        Event(
                            "persisted",
                            line_no,
                            text,
                            path.name,
                            reload_id,
                            session_id,
                            role,
                        ),
                    )
                    continue

                if match := CLAIMED_RE.search(text):
                    reload_id, session_id, role = match.groups()
                    session_latest_reload[session_id] = reload_id
                    add_event(
                        records,
                        Event("claimed", line_no, text, path.name, reload_id, session_id, role),
                    )
                    continue

                if match := ATTACHED_RE.search(text):
                    reload_id, session_id, role = match.groups()
                    session_latest_reload[session_id] = reload_id
                    add_event(
                        records,
                        Event("attached", line_no, text, path.name, reload_id, session_id, role),
                    )
                    continue

                if match := DELIVERED_RE.search(text):
                    reload_id, session_id, role, accepted_by = match.groups()
                    session_latest_reload[session_id] = reload_id
                    add_event(
                        records,
                        Event(
                            "delivered",
                            line_no,
                            text,
                            path.name,
                            reload_id,
                            session_id,
                            role,
                            detail=f"accepted_by={accepted_by}",
                        ),
                    )
                    continue

                if match := NON_PENDING_RE.search(text):
                    session_id, reload_id, status = match.groups()
                    session_latest_reload[session_id] = reload_id
                    add_event(
                        records,
                        Event(
                            "non_pending",
                            line_no,
                            text,
                            path.name,
                            reload_id,
                            session_id,
                            detail=status,
                        ),
                    )
                    continue

                if match := HISTORY_QUEUE_RE.search(text):
                    session_id, was_interrupted = match.groups()
                    reload_id = session_latest_reload.get(session_id)
                    if reload_id:
                        add_event(
                            records,
                            Event(
                                "history_queued",
                                line_no,
                                text,
                                path.name,
                                reload_id,
                                session_id,
                                detail=f"was_interrupted={was_interrupted}",
                            ),
                        )
                    continue

                if match := TUI_FLOW_RE.search(text):
                    flow, session_id, outcome, detail = match.groups()
                    reload_id = session_latest_reload.get(session_id)
                    if reload_id:
                        add_event(
                            records,
                            Event(
                                "tui_flow",
                                line_no,
                                text,
                                path.name,
                                reload_id,
                                session_id,
                                detail=f"flow={flow} outcome={outcome} detail={detail}",
                            ),
                        )
                    continue

                if match := HISTORY_SNAPSHOT_RE.search(text):
                    session_id = match.group(1)
                    reload_id = session_latest_reload.get(session_id)
                    if reload_id:
                        add_event(
                            records,
                            Event(
                                "history_snapshot",
                                line_no,
                                text,
                                path.name,
                                reload_id,
                                session_id,
                            ),
                        )
                    continue

                if match := SEND_HISTORY_RE.search(text):
                    session_id = match.group(1)
                    reload_id = session_latest_reload.get(session_id)
                    if reload_id:
                        add_event(
                            records,
                            Event("send_history", line_no, text, path.name, reload_id, session_id),
                        )
                    continue

                if match := MESSAGE_RUNNING_RE.search(text):
                    session_id = match.group(1)
                    reload_id = session_latest_reload.get(session_id)
                    if reload_id:
                        add_event(
                            records,
                            Event("member_running", line_no, text, path.name, reload_id, session_id),
                        )
                    continue

                if match := HIDDEN_SEND_RE.search(text):
                    global_hidden_sends.append(
                        Event(
                            "hidden_send",
                            line_no,
                            text,
                            path.name,
                            detail=f"chars={match.group(1)}",
                        )
                    )

    return records, global_hidden_sends


def parse_trace_files(records: dict[tuple[str, str], IntentRecord], trace_dir: pathlib.Path) -> None:
    """Merge structured ~/.jcode/reload-traces/*.jsonl lifecycle events."""
    phase_to_kind = {
        "intent_attached_to_history": "attached",
        "intent_delivered": "delivered",
        "intent_delivery_mismatch": "delivery_mismatch",
    }
    for path in sorted(trace_dir.glob("*.jsonl")):
        try:
            handle = path.open(errors="ignore")
        except OSError:
            continue
        with handle:
            for line_no, line in enumerate(handle, 1):
                text = line.rstrip("\n")
                try:
                    data = json.loads(text)
                except json.JSONDecodeError:
                    continue
                phase = data.get("phase")
                kind = phase_to_kind.get(phase)
                if not kind:
                    continue
                reload_id = data.get("reload_id") or path.stem
                session_id = data.get("session_id")
                if not reload_id or not session_id:
                    continue
                detail_parts = []
                if accepted_by := data.get("accepted_by"):
                    detail_parts.append(f"accepted_by={accepted_by}")
                if status := data.get("status"):
                    detail_parts.append(f"status={status}")
                if phase:
                    detail_parts.append(f"phase={phase}")
                add_event(
                    records,
                    Event(
                        kind,
                        line_no,
                        text,
                        path.name,
                        reload_id,
                        session_id,
                        data.get("role"),
                        detail=" ".join(detail_parts) or None,
                    ),
                )


def merge_durable_records(records: dict[tuple[str, str], IntentRecord], recovery_dir: pathlib.Path) -> None:
    for path in sorted(recovery_dir.glob("*.json")):
        try:
            data = json.loads(path.read_text())
        except Exception:
            continue
        reload_id = data.get("reload_id")
        session_id = data.get("session_id")
        if not reload_id or not session_id:
            continue
        key = (reload_id, session_id)
        record = records.setdefault(
            key,
            IntentRecord(
                reload_id=reload_id,
                session_id=session_id,
                role=data.get("role"),
            ),
        )
        record.role = record.role or data.get("role")
        record.durable_status = data.get("status")
        record.durable_delivered_at = data.get("delivered_at")


def add_transcript_markers(records: list[IntentRecord], sessions_dir: pathlib.Path) -> None:
    markers = [
        "Reload succeeded",
        "interrupted by a server reload",
        "Continue immediately from where you left off",
        "Reload complete",
    ]
    session_to_records: dict[str, list[IntentRecord]] = defaultdict(list)
    for record in records:
        session_to_records[record.session_id].append(record)

    for session_id, session_records in session_to_records.items():
        path = sessions_dir / f"{session_id}.json"
        if not path.exists():
            continue
        try:
            text = path.read_text(errors="ignore")
        except OSError:
            continue
        counts = {marker: text.count(marker) for marker in markers}
        for record in session_records:
            record.transcript_markers = counts
