#!/usr/bin/env python3
# Purpose: Report whether each reload recovery intent was delivered.
# Invariants: Read-only; the text and JSON output stay stable.
# Outbound module/file tree:
# scripts/reload_recovery_audit.py
# ├── external: argparse [runtime]
# ├── external: json [runtime]
# ├── external: os [runtime]
# ├── external: pathlib [runtime]
# ├── external: sys [runtime]
# ├── scripts/reload_recovery_records.py
# └── scripts/reload_recovery_sources.py
"""
Audit self-dev reload recovery handoffs.

This is a read-only diagnostic helper for bugs where `selfdev reload` restarts the
server but not every interrupted session continues. It correlates three sources:

  1. ~/.jcode/reload-recovery/*.json durable recovery intent records
  2. ~/.jcode/logs/jcode-*.log recovery lifecycle messages
  3. ~/.jcode/sessions/<session>.json coarse transcript markers

The important invariant this helps check is:

  A recovery intent should not become effectively terminal unless the client
  queued/dispatched the continuation or the server accepted the continuation.

Older builds could mark the server-side intent "Delivered" while merely building
a History payload, before the TUI processed that payload. Current builds keep the
intent pending until the replacement server accepts the exact hidden
continuation. This script flags old-style claimed/delivered records that have no
client queue or server acceptance evidence.

Examples:

  scripts/reload_recovery_audit.py
  scripts/reload_recovery_audit.py --reload-id reload_1779786108758_15766248331403251908
  scripts/reload_recovery_audit.py --max-log-files 5 --show-lines
  scripts/reload_recovery_audit.py --json
"""

from __future__ import annotations

import argparse
import json
import os
import pathlib
import sys

from reload_recovery_records import Event, IntentRecord
from reload_recovery_sources import (
    add_transcript_markers, log_files, merge_durable_records, parse_logs, parse_trace_files,
)


def jcode_home() -> pathlib.Path:
    return pathlib.Path(os.environ.get("JCODE_HOME", pathlib.Path.home() / ".jcode"))


def normalize_reload_id(value: str | None) -> str | None:
    if not value:
        return None
    return value if value.startswith("reload_") else f"reload_{value}"


def short_session(session_id: str) -> str:
    if len(session_id) <= 34:
        return session_id
    return session_id[:31] + "..."


def render_table(records: list[IntentRecord], hidden_sends: list[Event], show_lines: bool) -> str:
    if not records:
        return "No reload recovery records found for the selected filters."

    rows = []
    for record in records:
        client = "yes" if record.has_client_queue_evidence() else "no"
        accepted = "yes" if record.has_server_acceptance_evidence() else "no"
        claimed = "yes" if record.claimed else "no"
        persisted = "yes" if record.persisted else "no"
        transcript = sum(record.transcript_markers.values()) if record.transcript_markers else 0
        rows.append(
            [
                record.reload_id,
                short_session(record.session_id),
                record.role or "?",
                record.durable_status or "?",
                persisted,
                claimed,
                str(len(record.attached)),
                accepted,
                client,
                str(record.send_history and len(record.send_history) or 0),
                str(record.member_running and len(record.member_running) or 0),
                str(transcript),
                record.verdict(),
            ]
        )

    headers = [
        "reload_id",
        "session",
        "role",
        "store",
        "persist",
        "old_claim",
        "attach",
        "accepted",
        "client_queue",
        "hist_write",
        "ran_after",
        "markers",
        "verdict",
    ]
    widths = [len(h) for h in headers]
    for row in rows:
        for idx, value in enumerate(row):
            widths[idx] = max(widths[idx], len(value))

    def fmt(row: list[str]) -> str:
        return "  ".join(value.ljust(widths[idx]) for idx, value in enumerate(row))

    out = [fmt(headers), fmt(["-" * width for width in widths])]
    out.extend(fmt(row) for row in rows)
    suspects = [record for record in records if record.verdict().startswith("suspect")]
    out.append("")
    out.append(f"Global hidden continuation send log lines scanned: {len(hidden_sends)}")
    out.append(f"Suspect delivered-without-acceptance records: {len(suspects)}")

    if suspects:
        out.append("")
        out.append("Suspects:")
        for record in suspects:
            claim = f"{record.claimed.file}:{record.claimed.line}" if record.claimed else "durable-only"
            out.append(
                f"  - {record.session_id} ({record.role}) {record.reload_id} terminal={claim}"
            )

    if show_lines:
        out.append("")
        out.append("Event lines:")
        for record in records:
            out.append(f"\n[{record.reload_id} {record.session_id}]")
            for event in record.compact(show_lines=True).get("events", []):
                out.append(f"  {event['file']}:{event['line']} {event['kind']}: {event['text']}")

    return "\n".join(out)


def main() -> int:
    parser = argparse.ArgumentParser(description="Audit self-dev reload recovery handoffs")
    parser.add_argument("--home", type=pathlib.Path, default=jcode_home(), help="JCODE_HOME path")
    parser.add_argument("--reload-id", type=str, help="Only show one reload id")
    parser.add_argument("--session", type=str, help="Only show one session id")
    parser.add_argument("--max-log-files", type=int, default=3, help="Newest jcode logs to scan")
    parser.add_argument("--show-lines", action="store_true", help="Show matching source log lines")
    parser.add_argument("--json", action="store_true", help="Emit JSON")
    args = parser.parse_args()

    home = args.home
    records, hidden_sends = parse_logs(log_files(home / "logs", args.max_log_files))
    parse_trace_files(records, home / "reload-traces")
    merge_durable_records(records, home / "reload-recovery")

    reload_filter = normalize_reload_id(args.reload_id)
    selected = list(records.values())
    if reload_filter:
        selected = [record for record in selected if record.reload_id == reload_filter]
    if args.session:
        selected = [record for record in selected if record.session_id == args.session]

    selected.sort(key=lambda record: (record.reload_id, record.session_id))
    add_transcript_markers(selected, home / "sessions")

    if args.json:
        print(
            json.dumps(
                {
                    "home": str(home),
                    "records": [record.compact(show_lines=args.show_lines) for record in selected],
                    "global_hidden_sends": [event.compact() for event in hidden_sends],
                },
                indent=2,
                sort_keys=True,
            )
        )
    else:
        print(render_table(selected, hidden_sends, args.show_lines))

    return 0


if __name__ == "__main__":
    sys.exit(main())
