# Purpose: Read runtime memory JSONL logs and select one process lifetime.
# Invariants: Samples stay in time order and one summary covers one process lifetime.
# Outbound module/file tree:
# scripts/runtime_memory_samples.py
# ├── external: argparse [runtime]
# ├── external: collections [runtime]
# ├── external: dataclasses [runtime]
# ├── external: json [runtime]
# ├── external: os [runtime]
# ├── external: pathlib [runtime]
# └── external: typing [runtime]
"""Read runtime-memory JSONL logs and select one process lifetime."""

from __future__ import annotations

import argparse
import json
import os
from collections import Counter
from dataclasses import dataclass
from pathlib import Path
from typing import Any, Iterable

DEFAULT_LOG_GLOB = "*runtime-memory-*.jsonl"


@dataclass
class Sample:
    path: Path
    line_no: int
    raw: dict[str, Any]
    timestamp_ms: int
    kind: str
    target: str
    instance_id: str
    source: str
    trigger_category: str
    trigger_reason: str
    sessions: dict[str, Any] | None
    totals: dict[str, Any] | None

    @property
    def pss_bytes(self) -> int | None:
        os_info = self.raw.get("process", {}).get("os") or {}
        value = os_info.get("pss_bytes")
        return int(value) if isinstance(value, int | float) else None

    @property
    def rss_bytes(self) -> int | None:
        value = self.raw.get("process", {}).get("rss_bytes")
        return int(value) if isinstance(value, int | float) else None

    @property
    def allocator_allocated_bytes(self) -> int | None:
        value = (((self.raw.get("process") or {}).get("allocator") or {}).get("stats") or {}).get(
            "allocated_bytes"
        )
        return int(value) if isinstance(value, int | float) else None

    @property
    def allocator_resident_bytes(self) -> int | None:
        value = (((self.raw.get("process") or {}).get("allocator") or {}).get("stats") or {}).get(
            "resident_bytes"
        )
        return int(value) if isinstance(value, int | float) else None

    @property
    def allocator_retained_bytes(self) -> int | None:
        value = (((self.raw.get("process") or {}).get("allocator") or {}).get("stats") or {}).get(
            "retained_bytes"
        )
        return int(value) if isinstance(value, int | float) else None

    @property
    def os_info(self) -> dict[str, Any]:
        value = (self.raw.get("process") or {}).get("os")
        return value if isinstance(value, dict) else {}

    @property
    def process_info(self) -> dict[str, Any]:
        value = self.raw.get("process")
        return value if isinstance(value, dict) else {}

    @property
    def process_diagnostics(self) -> dict[str, Any]:
        value = self.raw.get("process_diagnostics")
        return value if isinstance(value, dict) else {}


def first_int(mapping: dict[str, Any], *keys: str) -> int | None:
    """Return the first present integer value among candidate key names."""
    for key in keys:
        value = mapping.get(key)
        if isinstance(value, int | float):
            return int(value)
    return None


def default_log_dir() -> Path:
    jcode_home = os.environ.get("JCODE_HOME")
    if jcode_home:
        return Path(jcode_home).expanduser() / "logs" / "memory"
    return Path.home() / ".jcode" / "logs" / "memory"


def resolve_paths(args: argparse.Namespace) -> list[Path]:
    raw_paths = [Path(value).expanduser() for value in args.paths]
    if args.log_dir:
        raw_paths.append(Path(args.log_dir).expanduser())
    if not raw_paths:
        raw_paths.append(default_log_dir())

    files: list[Path] = []
    for raw in raw_paths:
        if raw.is_file():
            files.append(raw)
            continue
        if raw.is_dir():
            files.extend(sorted(raw.glob(DEFAULT_LOG_GLOB)))
    files = sorted(dict.fromkeys(path.resolve() for path in files))
    if args.days is not None and args.days > 0:
        selected_dates = []
        for path in reversed(files):
            date = extract_log_date(path)
            if date is None or date in selected_dates:
                continue
            selected_dates.append(date)
            if len(selected_dates) >= args.days:
                break
        files = [path for path in files if extract_log_date(path) in selected_dates]
    return files


def extract_log_date(path: Path) -> str | None:
    name = path.name
    if not name.endswith('.jsonl'):
        return None
    stem = name[:-len('.jsonl')]
    parts = stem.rsplit('-', 3)[-3:]
    return '-'.join(parts) if len(parts) == 3 else None


def load_samples(paths: Iterable[Path]) -> list[Sample]:
    samples: list[Sample] = []
    for path in paths:
        try:
            lines = path.read_text().splitlines()
        except FileNotFoundError:
            continue
        for idx, line in enumerate(lines, start=1):
            line = line.strip()
            if not line:
                continue
            try:
                raw = json.loads(line)
            except json.JSONDecodeError:
                continue
            if not isinstance(raw, dict):
                continue
            trigger = raw.get("trigger") or {}
            source = str(raw.get("source") or "")
            kind = infer_kind(raw, source)
            target = infer_target(raw, path)
            instance_id = infer_instance_id(raw, target)
            trigger_category, trigger_reason = infer_trigger(raw, kind, source, trigger)
            samples.append(
                Sample(
                    path=path,
                    line_no=idx,
                    raw=raw,
                    timestamp_ms=int(raw.get("timestamp_ms") or 0),
                    kind=kind,
                    target=target,
                    instance_id=instance_id,
                    source=source,
                    trigger_category=trigger_category,
                    trigger_reason=trigger_reason,
                    sessions=raw.get("sessions") if isinstance(raw.get("sessions"), dict) else None,
                    totals=raw.get("totals") if isinstance(raw.get("totals"), dict) else None,
                )
            )
    samples.sort(key=lambda sample: (sample.timestamp_ms, str(sample.path), sample.line_no))
    return samples


def infer_instance_id(raw: dict[str, Any], target: str) -> str:
    if target == "server":
        server = raw.get("server") or {}
        value = server.get("id")
    else:
        client = raw.get("client") or {}
        value = client.get("client_instance_id")
    return str(value) if value else "legacy"


def select_latest_instances(samples: list[Sample]) -> list[Sample]:
    """Keep one coherent process lifetime per target.

    Daily JSONL files contain multiple server reloads and client processes. PSS
    deltas across process boundaries are meaningless and previously produced
    multi-gigabyte false spikes. The default report now follows the latest
    instance for each target; --all-instances preserves the old forensic view.
    """
    latest_by_target: dict[str, tuple[str, int]] = {}
    for sample in samples:
        current = latest_by_target.get(sample.target)
        if current is None or sample.timestamp_ms > current[1]:
            latest_by_target[sample.target] = (sample.instance_id, sample.timestamp_ms)
    selected = [
        sample
        for sample in samples
        if latest_by_target.get(sample.target, (None, 0))[0] == sample.instance_id
    ]
    selected.sort(key=lambda sample: (sample.timestamp_ms, str(sample.path), sample.line_no))
    return selected


def select_instance(samples: list[Sample], instance_id: str) -> list[Sample]:
    selected = [sample for sample in samples if sample.instance_id == instance_id]
    selected.sort(key=lambda sample: (sample.timestamp_ms, str(sample.path), sample.line_no))
    return selected


def instance_inventory(samples: list[Sample]) -> list[dict[str, Any]]:
    grouped: dict[tuple[str, str], list[Sample]] = {}
    for sample in samples:
        grouped.setdefault((sample.target, sample.instance_id), []).append(sample)

    inventory: list[dict[str, Any]] = []
    for (target, instance_id), group in grouped.items():
        ordered = sorted(group, key=lambda sample: (sample.timestamp_ms, str(sample.path), sample.line_no))
        inventory.append(
            {
                "target": target,
                "instance_id": instance_id,
                "sample_count": len(ordered),
                "first_timestamp_ms": ordered[0].timestamp_ms,
                "last_timestamp_ms": ordered[-1].timestamp_ms,
                "duration_ms": max(0, ordered[-1].timestamp_ms - ordered[0].timestamp_ms),
                "kinds": dict(Counter(sample.kind for sample in ordered)),
            }
        )
    inventory.sort(key=lambda item: (item["last_timestamp_ms"], item["target"]), reverse=True)
    return inventory


def infer_kind(raw: dict[str, Any], source: str) -> str:
    kind = raw.get("kind")
    if isinstance(kind, str) and kind:
        return kind
    if isinstance(raw.get("sessions"), dict):
        return "attribution"
    if source.startswith("process:"):
        return "process"
    if source.startswith("attribution:"):
        return "attribution"
    return "legacy"


def infer_target(raw: dict[str, Any], path: Path) -> str:
    if isinstance(raw.get("client"), dict):
        return "client"
    if isinstance(raw.get("server"), dict):
        return "server"
    name = path.name
    if name.startswith("client-runtime-memory-"):
        return "client"
    return "server"


def infer_trigger(
    raw: dict[str, Any], kind: str, source: str, trigger: dict[str, Any]
) -> tuple[str, str]:
    category = str(trigger.get("category") or "")
    reason = str(trigger.get("reason") or "")
    if category and reason:
        return category, reason
    if source == "startup" or source.endswith(":startup"):
        return category or "startup", reason or "server_start"
    if source == "interval" or source.startswith("process:heartbeat"):
        return category or "process_heartbeat", reason or "periodic"
    if source.startswith("attribution:heartbeat"):
        return category or "attribution_heartbeat", reason or "periodic"
    if source.startswith("attribution:event:") or source.startswith("process:event:"):
        suffix = source.split(":event:", 1)[1]
        return category or suffix, reason or "event"
    if source.startswith("server:runtime-log:"):
        suffix = source.rsplit(":", 1)[-1]
        return category or suffix, reason or ("periodic" if suffix == "interval" else kind)
    return category or kind, reason or "legacy"
