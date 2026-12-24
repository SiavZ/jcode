# Purpose: Measure spikes, deltas, coverage and peaks of runtime memory samples.
# Invariants: A sample without a process reading is skipped and a missing attribution counter counts as zero.
# Outbound module/file tree:
# scripts/runtime_memory_metrics.py
# ├── external: collections [runtime]
# ├── external: dataclasses [runtime]
# ├── external: datetime [runtime]
# ├── external: statistics [runtime]
# ├── external: typing [runtime]
# └── scripts/runtime_memory_samples.py
"""Measure runtime-memory samples: spikes, deltas, coverage, peaks and their units."""

from __future__ import annotations

import statistics
from collections import Counter
from dataclasses import dataclass
from datetime import datetime, timezone
from typing import Any

from runtime_memory_samples import first_int, Sample


@dataclass
class Spike:
    start: Sample
    end: Sample
    delta_pss_bytes: int


@dataclass
class AttributionDelta:
    start: Sample
    end: Sample
    delta_total_json_bytes: int
    delta_payload_text_bytes: int
    delta_provider_cache_json_bytes: int
    delta_tool_result_bytes: int
    delta_large_blob_bytes: int
    delta_live_count: int
    delta_memory_enabled_session_count: int

    @property
    def magnitude_bytes(self) -> int:
        return max(
            abs(self.delta_total_json_bytes),
            abs(self.delta_provider_cache_json_bytes),
            abs(self.delta_tool_result_bytes),
            abs(self.delta_large_blob_bytes),
            abs(self.delta_payload_text_bytes),
        )


def bytes_to_mb(value: int | None) -> float | None:
    if value is None:
        return None
    return round(value / (1024.0 * 1024.0), 1)


def fmt_mb(value: int | None) -> str:
    if value is None:
        return "n/a"
    return f"{value / (1024.0 * 1024.0):.1f} MB"


def fmt_signed_mb(value: int | None) -> str:
    if value is None:
        return "n/a"
    sign = "+" if value >= 0 else "-"
    return f"{sign}{abs(value) / (1024.0 * 1024.0):.1f} MB"


def fmt_duration_ms(ms: int) -> str:
    seconds = ms / 1000.0
    if seconds < 60:
        return f"{seconds:.1f}s"
    minutes = seconds / 60.0
    if minutes < 60:
        return f"{minutes:.1f}m"
    hours = minutes / 60.0
    return f"{hours:.1f}h"


def fmt_ts(timestamp_ms: int) -> str:
    dt = datetime.fromtimestamp(timestamp_ms / 1000.0, tz=timezone.utc)
    return dt.isoformat().replace("+00:00", "Z")


def attributed_total_bytes(sample: Sample) -> int | None:
    if sample.sessions:
        value = sample.sessions.get("total_json_bytes")
        return int(value) if isinstance(value, int | float) else None
    if sample.totals:
        value = sample.totals.get("total_attributed_bytes")
        return int(value) if isinstance(value, int | float) else None
    return None


def compute_spikes(samples: list[Sample], min_spike_bytes: int) -> list[Spike]:
    process_samples = [sample for sample in samples if sample.pss_bytes is not None]
    spikes: list[Spike] = []
    for prev, curr in zip(process_samples, process_samples[1:]):
        if prev.pss_bytes is None or curr.pss_bytes is None:
            continue
        delta = curr.pss_bytes - prev.pss_bytes
        if abs(delta) >= min_spike_bytes:
            spikes.append(Spike(start=prev, end=curr, delta_pss_bytes=delta))
    spikes.sort(key=lambda spike: abs(spike.delta_pss_bytes), reverse=True)
    return spikes


def compute_attribution_deltas(samples: list[Sample]) -> list[AttributionDelta]:
    attribution = [sample for sample in samples if sample.sessions]
    deltas: list[AttributionDelta] = []
    for prev, curr in zip(attribution, attribution[1:]):
        prev_sessions = prev.sessions or {}
        curr_sessions = curr.sessions or {}
        deltas.append(
            AttributionDelta(
                start=prev,
                end=curr,
                delta_total_json_bytes=int(curr_sessions.get("total_json_bytes", 0))
                - int(prev_sessions.get("total_json_bytes", 0)),
                delta_payload_text_bytes=int(curr_sessions.get("total_payload_text_bytes", 0))
                - int(prev_sessions.get("total_payload_text_bytes", 0)),
                delta_provider_cache_json_bytes=int(curr_sessions.get("total_provider_cache_json_bytes", 0))
                - int(prev_sessions.get("total_provider_cache_json_bytes", 0)),
                delta_tool_result_bytes=int(curr_sessions.get("total_tool_result_bytes", 0))
                - int(prev_sessions.get("total_tool_result_bytes", 0)),
                delta_large_blob_bytes=int(curr_sessions.get("total_large_blob_bytes", 0))
                - int(prev_sessions.get("total_large_blob_bytes", 0)),
                delta_live_count=int(curr_sessions.get("live_count", 0))
                - int(prev_sessions.get("live_count", 0)),
                delta_memory_enabled_session_count=int(curr_sessions.get("memory_enabled_session_count", 0))
                - int(prev_sessions.get("memory_enabled_session_count", 0)),
            )
        )
    deltas.sort(key=lambda delta: delta.magnitude_bytes, reverse=True)
    return deltas


def collect_session_peaks(samples: list[Sample]) -> list[dict[str, Any]]:
    session_stats: dict[str, dict[str, Any]] = {}
    for sample in samples:
        sessions = sample.sessions or {}
        top = sessions.get("top_by_json_bytes") or []
        if not isinstance(top, list):
            continue
        for entry in top:
            if not isinstance(entry, dict):
                continue
            session_id = str(entry.get("session_id") or "")
            if not session_id:
                continue
            json_bytes = int(entry.get("json_bytes") or 0)
            current = session_stats.get(session_id)
            if current is None or json_bytes > current["peak_json_bytes"]:
                session_stats[session_id] = {
                    "session_id": session_id,
                    "provider": entry.get("provider"),
                    "model": entry.get("model"),
                    "memory_enabled": bool(entry.get("memory_enabled")),
                    "peak_json_bytes": json_bytes,
                    "peak_payload_text_bytes": int(entry.get("payload_text_bytes") or 0),
                    "peak_provider_cache_json_bytes": int(entry.get("provider_cache_json_bytes") or 0),
                    "peak_tool_result_bytes": int(entry.get("tool_result_bytes") or 0),
                    "peak_large_blob_bytes": int(entry.get("large_blob_bytes") or 0),
                    "message_count": int(entry.get("message_count") or 0),
                    "last_seen_timestamp_ms": sample.timestamp_ms,
                }
    return sorted(session_stats.values(), key=lambda item: item["peak_json_bytes"], reverse=True)


def last_attribution_sample(samples: list[Sample]) -> Sample | None:
    for sample in reversed(samples):
        if sample.sessions or sample.totals:
            return sample
    return None


def build_coverage_report(sample: Sample) -> dict[str, Any]:
    """Decompose PSS into attributed live, unattributed live heap, allocator
    retention, file-backed, and stack buckets.

    Uses allocator stats (mallinfo2/jemalloc) plus the newer smaps_rollup and
    process_diagnostics fields when present; older logs degrade gracefully to
    whatever fields exist. The key outputs are two coverage ratios:
    - coverage_ratio_pss: attributed / PSS (the historical, misleading one; the
      denominator includes allocator retention and file maps).
    - coverage_ratio_live_heap: attributed / allocator live bytes (estimator
      quality against the memory the app actually holds).

    Explained PSS follows the in-binary summary definition:
    total_attributed + allocator_retained_resident_estimate + pss_file +
    thread_stack_estimate.
    """
    pss = sample.pss_bytes
    attributed = attributed_total_bytes(sample)
    allocator_live = sample.allocator_allocated_bytes
    allocator_retained = sample.allocator_retained_bytes

    process_info = sample.process_info
    os_info = sample.os_info
    pss_file = first_int(os_info, "pss_file_bytes")
    pss_anon = first_int(os_info, "pss_anon_bytes")
    pss_shmem = first_int(os_info, "pss_shmem_bytes")
    anon_huge_pages = first_int(os_info, "anon_huge_pages_bytes")
    rss_file = first_int(os_info, "rss_file_bytes")
    stack_bytes = first_int(process_info, "main_stack_bytes") or first_int(
        os_info, "main_stack_bytes", "stack_bytes", "vm_stk_bytes"
    )
    thread_count = first_int(process_info, "thread_count") or first_int(
        os_info, "thread_count", "threads"
    )

    diagnostics = sample.process_diagnostics
    retained_resident = first_int(
        diagnostics,
        "allocator_retained_resident_estimate_bytes",
        "allocator_retained_bytes",
    )
    if retained_resident is None:
        retained_resident = allocator_retained
    thread_stack_estimate = first_int(diagnostics, "thread_stack_estimate_bytes")
    if thread_stack_estimate is None:
        thread_stack_estimate = stack_bytes

    report: dict[str, Any] = {
        "timestamp_ms": sample.timestamp_ms,
        "pss_bytes": pss,
        "pss_anon_bytes": pss_anon,
        "pss_file_bytes": pss_file,
        "pss_shmem_bytes": pss_shmem,
        "anon_huge_pages_bytes": anon_huge_pages,
        "rss_file_bytes": rss_file,
        "main_stack_bytes": stack_bytes,
        "thread_stack_estimate_bytes": thread_stack_estimate,
        "thread_count": thread_count,
        "attributed_live_bytes": attributed,
        "allocator_live_bytes": allocator_live,
        "allocator_retained_bytes": allocator_retained,
        "allocator_retained_resident_estimate_bytes": retained_resident,
    }

    if attributed is not None and allocator_live is not None:
        report["unattributed_live_heap_bytes"] = max(0, allocator_live - attributed)
    if pss is not None and attributed is not None:
        report["coverage_ratio_pss"] = round(attributed / pss, 4) if pss else 0.0
    if allocator_live is not None and attributed is not None:
        report["coverage_ratio_live_heap"] = (
            round(attributed / allocator_live, 4) if allocator_live else 0.0
        )

    # Explained PSS matches the in-binary summary: attributed live + allocator
    # retention (resident estimate) + file-backed PSS + thread stacks. The
    # remainder is what the buckets still miss (unattributed live heap, shared
    # anon, allocator metadata).
    if pss is not None:
        explained = 0
        for key in (
            "attributed_live_bytes",
            "allocator_retained_resident_estimate_bytes",
            "pss_file_bytes",
            "thread_stack_estimate_bytes",
        ):
            value = report.get(key)
            if isinstance(value, int):
                explained += value
        report["explained_pss_bytes"] = explained
        report["unexplained_pss_bytes"] = max(0, pss - explained)
        report["explained_ratio"] = round(explained / pss, 4) if pss else 0.0
    return report


def count_event_categories(samples: list[Sample]) -> Counter[str]:
    counter: Counter[str] = Counter()
    for sample in samples:
        category = sample.trigger_category or sample.kind
        counter[category] += 1
    return counter


def process_summary(samples: list[Sample]) -> dict[str, Any]:
    process_samples = [sample for sample in samples if sample.pss_bytes is not None]
    if not process_samples:
        return {}
    first = process_samples[0]
    last = process_samples[-1]
    peak = max(process_samples, key=lambda sample: sample.pss_bytes or -1)
    pss_values = [sample.pss_bytes for sample in process_samples if sample.pss_bytes is not None]
    median_pss = int(statistics.median(pss_values)) if pss_values else None
    return {
        "sample_count": len(process_samples),
        "first_timestamp_ms": first.timestamp_ms,
        "last_timestamp_ms": last.timestamp_ms,
        "duration_ms": max(0, last.timestamp_ms - first.timestamp_ms),
        "baseline_pss_bytes": first.pss_bytes,
        "final_pss_bytes": last.pss_bytes,
        "net_pss_growth_bytes": (last.pss_bytes or 0) - (first.pss_bytes or 0),
        "peak_pss_bytes": peak.pss_bytes,
        "peak_growth_vs_baseline_bytes": (peak.pss_bytes or 0) - (first.pss_bytes or 0),
        "median_pss_bytes": median_pss,
        "peak_timestamp_ms": peak.timestamp_ms,
        "peak_trigger_category": peak.trigger_category,
        "peak_trigger_reason": peak.trigger_reason,
        "allocator_allocated_bytes": last.allocator_allocated_bytes,
        "allocator_resident_bytes": last.allocator_resident_bytes,
        "allocator_retained_bytes": last.allocator_retained_bytes,
    }


def session_population_summary(samples: list[Sample]) -> dict[str, Any]:
    attribution = [
        sample
        for sample in samples
        if sample.sessions and isinstance(sample.sessions.get("live_count"), int | float)
    ]
    if not attribution:
        return {}
    first = attribution[0]
    last = attribution[-1]
    peak = max(attribution, key=lambda sample: int((sample.sessions or {}).get("live_count") or 0))
    baseline_live = int((first.sessions or {}).get("live_count") or 0)
    final_live = int((last.sessions or {}).get("live_count") or 0)
    peak_live = int((peak.sessions or {}).get("live_count") or 0)
    baseline_allocated = first.allocator_allocated_bytes
    final_allocated = last.allocator_allocated_bytes
    net_allocated_growth = (
        final_allocated - baseline_allocated
        if final_allocated is not None and baseline_allocated is not None
        else None
    )
    added_sessions = final_live - baseline_live
    connected_count = first_int(last.raw.get("clients") or {}, "connected_count", "connected_clients")
    return {
        "baseline_timestamp_ms": first.timestamp_ms,
        "final_timestamp_ms": last.timestamp_ms,
        "baseline_live_sessions": baseline_live,
        "final_live_sessions": final_live,
        "peak_live_sessions": peak_live,
        "peak_timestamp_ms": peak.timestamp_ms,
        "net_live_session_growth": added_sessions,
        "final_connected_clients": connected_count,
        "detached_or_headless_live_sessions": (
            max(0, final_live - connected_count) if connected_count is not None else None
        ),
        "baseline_allocator_live_bytes": baseline_allocated,
        "final_allocator_live_bytes": final_allocated,
        "net_allocator_live_growth_bytes": net_allocated_growth,
        "allocator_growth_per_added_session_bytes": (
            max(0, net_allocated_growth) // added_sessions
            if net_allocated_growth is not None and added_sessions > 0
            else None
        ),
    }


def collect_client_peaks(samples: list[Sample]) -> list[dict[str, Any]]:
    client_stats: dict[str, dict[str, Any]] = {}
    for sample in samples:
        if not sample.totals:
            continue
        client = sample.raw.get("client") or {}
        session_id = str(client.get("session_id") or "")
        if not session_id:
            continue
        total = int(sample.totals.get("total_attributed_bytes") or 0)
        current = client_stats.get(session_id)
        if current is None or total > current["peak_total_attributed_bytes"]:
            client_stats[session_id] = {
                "session_id": session_id,
                "client_instance_id": client.get("client_instance_id"),
                "provider": client.get("provider"),
                "model": client.get("model"),
                "is_remote": bool(client.get("is_remote")),
                "peak_total_attributed_bytes": total,
                "peak_display_messages_estimate_bytes": int(sample.totals.get("display_messages_estimate_bytes") or 0),
                "peak_provider_messages_json_bytes": int(sample.totals.get("provider_messages_json_bytes") or 0),
                "peak_side_panel_estimate_bytes": int(sample.totals.get("side_panel_estimate_bytes") or 0),
                "peak_remote_state_bytes": int(sample.totals.get("remote_state_bytes") or 0),
                "last_seen_timestamp_ms": sample.timestamp_ms,
            }
    return sorted(client_stats.values(), key=lambda item: item["peak_total_attributed_bytes"], reverse=True)
