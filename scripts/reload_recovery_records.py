# Purpose: Hold what is known about one reload recovery intent and its verdict.
# Invariants: A verdict is derived only from the recorded events.
# Outbound module/file tree:
# scripts/reload_recovery_records.py
# ├── external: dataclasses [runtime]
# └── external: typing [runtime]
"""What is known about one reload recovery intent, and the verdict on it."""

from __future__ import annotations

import dataclasses
from typing import Any


@dataclasses.dataclass
class Event:
    kind: str
    line: int
    text: str
    file: str
    reload_id: str | None = None
    session_id: str | None = None
    role: str | None = None
    detail: str | None = None

    def compact(self) -> dict[str, Any]:
        return {
            "kind": self.kind,
            "line": self.line,
            "file": self.file,
            "reload_id": self.reload_id,
            "session_id": self.session_id,
            "role": self.role,
            "detail": self.detail,
            "text": self.text.strip(),
        }


@dataclasses.dataclass
class IntentRecord:
    reload_id: str
    session_id: str
    role: str | None = None
    persisted: Event | None = None
    claimed: Event | None = None
    attached: list[Event] = dataclasses.field(default_factory=list)
    delivered: list[Event] = dataclasses.field(default_factory=list)
    delivery_mismatch: list[Event] = dataclasses.field(default_factory=list)
    non_pending: list[Event] = dataclasses.field(default_factory=list)
    history_snapshot: list[Event] = dataclasses.field(default_factory=list)
    history_queued: list[Event] = dataclasses.field(default_factory=list)
    tui_flows: list[Event] = dataclasses.field(default_factory=list)
    send_history: list[Event] = dataclasses.field(default_factory=list)
    member_running: list[Event] = dataclasses.field(default_factory=list)
    durable_status: str | None = None
    durable_delivered_at: str | None = None
    transcript_markers: dict[str, int] = dataclasses.field(default_factory=dict)

    def has_client_queue_evidence(self) -> bool:
        return bool(self.history_queued) or any(
            event.detail
            and (
                "queued" in event.detail.lower()
                or "outcome=resumed" in event.detail.lower()
            )
            for event in self.tui_flows
        )

    def has_server_acceptance_evidence(self) -> bool:
        return bool(self.delivered) or any(
            event.detail
            and (
                "accepted_by=client_message_accepted" in event.detail
                or "accepted_by=server_startup_headless" in event.detail
            )
            for event in self.tui_flows
        )

    def verdict(self) -> str:
        if self.has_client_queue_evidence():
            return "ok-client-queued"
        if self.has_server_acceptance_evidence():
            return "ok-server-accepted"
        if self.durable_status == "pending" or self.durable_status == "Pending":
            return "pending"
        if self.claimed or (self.durable_status or "").lower() == "delivered":
            return "suspect-delivered-without-acceptance-log"
        if self.attached:
            return "attached-not-accepted"
        if self.persisted:
            return "persisted-not-attached"
        return "observed-without-persist-log"

    def compact(self, show_lines: bool = False) -> dict[str, Any]:
        data: dict[str, Any] = {
            "reload_id": self.reload_id,
            "session_id": self.session_id,
            "role": self.role,
            "durable_status": self.durable_status,
            "durable_delivered_at": self.durable_delivered_at,
            "persisted": bool(self.persisted),
            "claimed": bool(self.claimed),
            "attached_count": len(self.attached),
            "delivered_count": len(self.delivered),
            "delivery_mismatch_count": len(self.delivery_mismatch),
            "non_pending_count": len(self.non_pending),
            "history_snapshot_count": len(self.history_snapshot),
            "history_queued_count": len(self.history_queued),
            "tui_flow_count": len(self.tui_flows),
            "send_history_count": len(self.send_history),
            "member_running_after_reload_count": len(self.member_running),
            "transcript_markers": self.transcript_markers,
            "verdict": self.verdict(),
        }
        if show_lines:
            data["events"] = [
                *(event.compact() for event in [self.persisted, self.claimed] if event),
                *(event.compact() for event in self.attached),
                *(event.compact() for event in self.delivered),
                *(event.compact() for event in self.delivery_mismatch),
                *(event.compact() for event in self.non_pending),
                *(event.compact() for event in self.history_snapshot),
                *(event.compact() for event in self.history_queued),
                *(event.compact() for event in self.tui_flows),
                *(event.compact() for event in self.send_history),
                *(event.compact() for event in self.member_running),
            ]
        return data


def add_event(records: dict[tuple[str, str], IntentRecord], event: Event) -> None:
    if not event.reload_id or not event.session_id:
        return
    key = (event.reload_id, event.session_id)
    record = records.setdefault(
        key,
        IntentRecord(
            reload_id=event.reload_id,
            session_id=event.session_id,
            role=event.role,
        ),
    )
    if event.role and not record.role:
        record.role = event.role
    if event.kind == "persisted":
        record.persisted = event
    elif event.kind == "claimed":
        record.claimed = event
    elif event.kind == "attached":
        record.attached.append(event)
    elif event.kind == "delivered":
        record.delivered.append(event)
    elif event.kind == "delivery_mismatch":
        record.delivery_mismatch.append(event)
    elif event.kind == "non_pending":
        record.non_pending.append(event)
    elif event.kind == "history_snapshot":
        record.history_snapshot.append(event)
    elif event.kind == "history_queued":
        record.history_queued.append(event)
    elif event.kind == "tui_flow":
        record.tui_flows.append(event)
    elif event.kind == "send_history":
        record.send_history.append(event)
    elif event.kind == "member_running":
        record.member_running.append(event)
