#!/usr/bin/env python3
# Purpose: Analyze jcode runtime memory JSONL logs and print the main memory hints.
# Invariants: Read-only; the command line, the text and the JSON output stay stable for people and scripts.
# Outbound module/file tree:
# scripts/analyze_runtime_memory_log.py
# ├── external: argparse [runtime]
# ├── external: collections [runtime]
# ├── external: json [runtime]
# ├── external: pathlib [runtime]
# ├── external: sys [runtime]
# ├── external: typing [runtime]
# ├── scripts/runtime_memory_findings.py
# ├── scripts/runtime_memory_metrics.py
# ├── scripts/runtime_memory_report.py
# └── scripts/runtime_memory_samples.py
from __future__ import annotations

import argparse
import json
from collections import Counter
from pathlib import Path
from typing import Any
import sys

sys.path.insert(0, str(Path(__file__).resolve().parent))
from runtime_memory_samples import (  # noqa: E402
    instance_inventory, load_samples, resolve_paths, Sample, select_instance,
    select_latest_instances,
)
from runtime_memory_metrics import (  # noqa: E402
    build_coverage_report, collect_client_peaks, collect_session_peaks, compute_attribution_deltas,
    compute_spikes, count_event_categories, last_attribution_sample, process_summary,
    session_population_summary,
)
from runtime_memory_findings import (  # noqa: E402
    build_client_hints, build_incident_assessment, build_server_hints,
)
from runtime_memory_report import print_human, print_instance_inventory, to_jsonable  # noqa: E402

DEFAULT_TOP_N = 8


def parse_args() -> argparse.Namespace:
    parser = argparse.ArgumentParser(
        description="Analyze jcode runtime memory JSONL logs for growth, spikes, attribution, and optimization hints"
    )
    parser.add_argument("paths", nargs="*", help="Specific JSONL files or directories to analyze")
    parser.add_argument(
        "--log-dir",
        help="Directory containing runtime memory JSONL logs (default: ~/.jcode/logs/memory or $JCODE_HOME/logs/memory)",
    )
    parser.add_argument("--days", type=int, default=None, help="Only include files from the last N daily logs")
    parser.add_argument("--top", type=int, default=DEFAULT_TOP_N, help="How many spikes/sessions/deltas to show")
    parser.add_argument("--json", action="store_true", help="Emit machine-readable JSON summary")
    instance_mode = parser.add_mutually_exclusive_group()
    instance_mode.add_argument(
        "--all-instances",
        action="store_true",
        help="Analyze all process instances in the selected files instead of the latest server/client instance",
    )
    instance_mode.add_argument(
        "--instance",
        help="Analyze one exact server or client process instance ID",
    )
    instance_mode.add_argument(
        "--list-instances",
        action="store_true",
        help="List available process instance IDs and their time ranges, then exit",
    )
    parser.add_argument(
        "--min-spike-mb",
        type=float,
        default=8.0,
        help="Minimum absolute PSS delta in MB to include in spike lists",
    )
    return parser.parse_args()


def summarize_target(samples: list[Sample], top_n: int, min_spike_bytes: int) -> dict[str, Any]:
    spikes = compute_spikes(samples, min_spike_bytes=min_spike_bytes)
    target = samples[0].target if samples else "unknown"
    deltas = compute_attribution_deltas(samples) if target == "server" else []
    session_peaks = collect_session_peaks(samples) if target == "server" else []
    client_peaks = collect_client_peaks(samples) if target == "client" else []
    event_counts = count_event_categories(samples)
    proc = process_summary(samples)
    last_attr = last_attribution_sample(samples)
    coverage = build_coverage_report(last_attr) if last_attr else None
    population = session_population_summary(samples) if target == "server" else {}
    incident = (
        build_incident_assessment(samples, proc, coverage, population)
        if target == "server"
        else {}
    )
    summary = {
        "target": target,
        "instance_id": samples[-1].instance_id if samples else None,
        "sample_count": len(samples),
        "first_timestamp_ms": samples[0].timestamp_ms if samples else None,
        "last_timestamp_ms": samples[-1].timestamp_ms if samples else None,
        "kinds": Counter(sample.kind for sample in samples),
        "process": proc,
        "coverage": coverage,
        "session_population": population,
        "incident": incident,
        "last_attribution": {
            "timestamp_ms": last_attr.timestamp_ms,
            "sessions": last_attr.sessions,
            "totals": last_attr.totals,
            "client": last_attr.raw.get("client") if target == "client" else None,
            "trigger_category": last_attr.trigger_category,
            "trigger_reason": last_attr.trigger_reason,
        }
        if last_attr
        else None,
        "top_spikes": [
            {
                "from": spike.start.timestamp_ms,
                "to": spike.end.timestamp_ms,
                "delta_pss_bytes": spike.delta_pss_bytes,
                "from_source": spike.start.source,
                "to_source": spike.end.source,
                "to_trigger_category": spike.end.trigger_category,
                "to_trigger_reason": spike.end.trigger_reason,
            }
            for spike in spikes[:top_n]
        ],
        "top_attribution_deltas": [
            {
                "from": delta.start.timestamp_ms,
                "to": delta.end.timestamp_ms,
                "to_trigger_category": delta.end.trigger_category,
                "to_trigger_reason": delta.end.trigger_reason,
                "delta_total_json_bytes": delta.delta_total_json_bytes,
                "delta_payload_text_bytes": delta.delta_payload_text_bytes,
                "delta_provider_cache_json_bytes": delta.delta_provider_cache_json_bytes,
                "delta_tool_result_bytes": delta.delta_tool_result_bytes,
                "delta_large_blob_bytes": delta.delta_large_blob_bytes,
                "delta_live_count": delta.delta_live_count,
                "delta_memory_enabled_session_count": delta.delta_memory_enabled_session_count,
            }
            for delta in deltas[:top_n]
        ],
        "top_sessions": session_peaks[:top_n],
        "top_clients": client_peaks[:top_n],
        "event_counts": dict(event_counts.most_common()),
        "hints": build_server_hints(samples, session_peaks[:top_n])
        if target == "server"
        else build_client_hints(samples, client_peaks[:top_n]),
    }
    return summary


def summarize(samples: list[Sample], top_n: int, min_spike_bytes: int) -> dict[str, Any]:
    targets = sorted({sample.target for sample in samples})
    if len(targets) <= 1:
        return summarize_target(samples, top_n=top_n, min_spike_bytes=min_spike_bytes)
    return {
        "targets": {
            target: summarize_target(
                [sample for sample in samples if sample.target == target],
                top_n=top_n,
                min_spike_bytes=min_spike_bytes,
            )
            for target in targets
        }
    }


def main() -> int:
    args = parse_args()
    paths = resolve_paths(args)
    if not paths:
        raise SystemExit("No runtime memory log files found.")
    samples = load_samples(paths)
    if not samples:
        raise SystemExit("No runtime memory samples found in selected files.")
    inventory = instance_inventory(samples)
    if args.list_instances:
        if args.json:
            print(
                json.dumps(
                    {
                        "files": [str(path) for path in paths],
                        "instances": inventory,
                    },
                    indent=2,
                )
            )
        else:
            print_instance_inventory(inventory, paths)
        return 0
    if args.instance:
        samples = select_instance(samples, args.instance)
        if not samples:
            available = ", ".join(item["instance_id"] for item in inventory)
            raise SystemExit(
                f"Process instance {args.instance!r} was not found. Available instances: {available}"
            )
    elif not args.all_instances:
        samples = select_latest_instances(samples)
    summary = summarize(samples, top_n=args.top, min_spike_bytes=int(args.min_spike_mb * 1024 * 1024))
    if args.json:
        payload = to_jsonable(summary)
        payload["files"] = [str(path) for path in paths]
        print(json.dumps(payload, indent=2))
    else:
        print_human(summary, paths)
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
