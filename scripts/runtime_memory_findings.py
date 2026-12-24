# Purpose: Turn runtime memory measurements into an incident assessment and hints.
# Invariants: A log without samples gives no assessment.
# Outbound module/file tree:
# scripts/runtime_memory_findings.py
# ├── external: typing [runtime]
# ├── scripts/runtime_memory_metrics.py
# └── scripts/runtime_memory_samples.py
"""Turn runtime-memory measurements into an incident assessment and hints."""

from __future__ import annotations

from typing import Any

from runtime_memory_samples import Sample
from runtime_memory_metrics import (
    build_coverage_report, fmt_mb, fmt_signed_mb, last_attribution_sample,
    session_population_summary,
)


def build_incident_assessment(
    samples: list[Sample],
    process: dict[str, Any],
    coverage: dict[str, Any] | None,
    population: dict[str, Any],
) -> dict[str, Any]:
    if not samples:
        return {}
    final_pss = int(process.get("final_pss_bytes") or 0)
    growth = int(process.get("net_pss_growth_bytes") or 0)
    final_live = int(population.get("final_live_sessions") or 0)
    live_growth = int(population.get("net_live_session_growth") or 0)
    connected = population.get("final_connected_clients")
    detached = population.get("detached_or_headless_live_sessions")
    allocator_live = int((coverage or {}).get("allocator_live_bytes") or 0)
    attributed = int((coverage or {}).get("attributed_live_bytes") or 0)
    retained_resident = int(
        (coverage or {}).get("allocator_retained_resident_estimate_bytes") or 0
    )
    coverage_live = (coverage or {}).get("coverage_ratio_live_heap")

    runaway_population = final_live >= 128 and (
        live_growth >= 64
        or (isinstance(detached, int) and detached >= 128)
        or (isinstance(connected, int) and final_live >= max(128, connected * 16))
    )
    retention_dominates = (
        retained_resident >= 256 * 1024 * 1024
        and final_pss > 0
        and retained_resident * 4 >= final_pss
    )
    attributed_state_dominates = (
        allocator_live > 0 and attributed >= 512 * 1024 * 1024 and attributed * 2 >= allocator_live
    )

    if runaway_population:
        cause = "runaway_live_session_population"
        confidence = "high"
        summary = (
            f"Live Agent population grew from {population.get('baseline_live_sessions')} to "
            f"{final_live} while allocator live memory grew by "
            f"{fmt_mb(population.get('net_allocator_live_growth_bytes'))}."
        )
        evidence = [
            f"{final_live} live sessions vs {connected if connected is not None else 'unknown'} connected clients",
            f"{live_growth:+d} live sessions during this process lifetime",
            f"{fmt_mb(population.get('allocator_growth_per_added_session_bytes'))} allocator growth per added session",
            f"allocator live {fmt_mb(allocator_live)} vs attributed session JSON {fmt_mb(attributed)}",
        ]
        actions = [
            {
                "priority": 1,
                "action": "Pause or cap the workload creating headless sessions.",
                "why": "These are live allocations; allocator purge is not the first response.",
                "commands": ["jcode debug 'server:memory-incident'", "jcode debug 'swarm:list'"],
            },
            {
                "priority": 2,
                "action": "Inspect the largest live swarm and clean only workers confirmed disposable by its owning coordinator.",
                "commands": ["Use `swarm list` and `swarm cleanup` from the owning coordinator"],
            },
            {
                "priority": 3,
                "action": "Re-measure and require live_sessions, allocator live, and PSS to fall together.",
                "commands": ["python scripts/analyze_runtime_memory_log.py --days 1"],
            },
            {
                "priority": 4,
                "action": "Purge only after session cleanup if freed-but-held memory remains high.",
                "commands": ["jcode debug 'allocator:purge'"],
            },
        ]
    elif retention_dominates:
        cause = "allocator_retention"
        confidence = "high"
        summary = "Freed-but-held allocator pages are a material share of current PSS."
        evidence = [
            f"retained resident estimate {fmt_mb(retained_resident)}",
            f"allocator live {fmt_mb(allocator_live)} vs PSS {fmt_mb(final_pss)}",
        ]
        actions = [
            {
                "priority": 1,
                "action": "Capture a before/after allocator purge and compare PSS.",
                "commands": ["jcode debug 'allocator:purge'", "jcode debug 'server:memory-incident'"],
            },
            {
                "priority": 2,
                "action": "If retained pages repeatedly regrow, inspect allocation churn and allocator decay.",
                "commands": ["jcode debug 'allocator'", "jcode debug 'allocator:decay:1000'"],
            },
        ]
    elif attributed_state_dominates:
        cause = "session_payload_growth"
        confidence = "high"
        summary = "Tracked transcript, provider-cache, tool-result, or blob state explains most live heap."
        evidence = [
            f"attributed live {fmt_mb(attributed)}",
            f"live-heap attribution coverage {coverage_live:.1%}"
            if isinstance(coverage_live, int | float)
            else "live-heap attribution coverage unavailable",
        ]
        actions = [
            {
                "priority": 1,
                "action": "Start with the heaviest sessions and dominant payload category in this report.",
                "commands": ["jcode debug 'server:memory'"],
            }
        ]
    elif allocator_live >= 1024 * 1024 * 1024:
        cause = "unattributed_live_heap"
        confidence = "medium"
        summary = "Live allocator bytes are high, but current application attribution is incomplete."
        evidence = [
            f"allocator live {fmt_mb(allocator_live)}",
            f"attributed live {fmt_mb(attributed)}",
            f"live-heap attribution coverage {coverage_live:.1%}"
            if isinstance(coverage_live, int | float)
            else "live-heap attribution coverage unavailable",
        ]
        actions = [
            {
                "priority": 1,
                "action": "Capture full server attribution and add counters for the missing owner.",
                "commands": ["jcode debug 'server:memory'"],
            },
            {
                "priority": 2,
                "action": "Use a jemalloc-prof build and heap dump if coverage remains below 50%.",
                "commands": [
                    "jcode debug 'allocator:profile:on'",
                    "jcode debug 'allocator:profile:dump /tmp/jcode-server.heap'",
                ],
            },
        ]
    elif final_pss >= 1024 * 1024 * 1024:
        cause = "non_heap_or_mapping_growth"
        confidence = "medium"
        summary = "PSS is high without matching allocator live bytes; inspect mappings and threads."
        evidence = [f"PSS {fmt_mb(final_pss)}", f"allocator live {fmt_mb(allocator_live)}"]
        actions = [
            {
                "priority": 1,
                "action": "Inspect smaps, pmap, thread count, and shared mappings.",
                "commands": ["cat /proc/<pid>/smaps_rollup", "pmap -x <pid> | sort -k3 -nr | head"],
            }
        ]
    else:
        cause = "within_normal_operating_range"
        confidence = "high"
        summary = "No server memory incident threshold is exceeded in this process lifetime."
        evidence = [f"final PSS {fmt_mb(final_pss)}", f"net PSS growth {fmt_signed_mb(growth)}"]
        actions = [
            {
                "priority": 1,
                "action": "Continue normal monitoring and preserve this process-lifetime baseline.",
                "commands": ["python scripts/analyze_runtime_memory_log.py --days 1"],
            }
        ]

    critical = final_pss >= 2 * 1024 * 1024 * 1024 or growth >= 1024 * 1024 * 1024 or final_live >= 512
    warning = final_pss >= 1024 * 1024 * 1024 or growth >= 256 * 1024 * 1024 or final_live >= 128
    severity = "critical" if critical else "warning" if warning else "healthy"
    return {
        "severity": severity,
        "primary_cause": cause,
        "confidence": confidence,
        "summary": summary,
        "evidence": evidence,
        "recommended_actions": actions,
        "runbook": "docs/MEMORY_INCIDENT_RUNBOOK.md",
    }


def build_server_hints(samples: list[Sample], session_peaks: list[dict[str, Any]]) -> list[str]:
    hints: list[str] = []
    last_attr = last_attribution_sample(samples)
    if not last_attr or not last_attr.sessions:
        return ["Need at least one attribution sample before generating optimization hints."]

    sessions = last_attr.sessions
    total_json = int(sessions.get("total_json_bytes") or 0)
    provider_cache_json = int(sessions.get("total_provider_cache_json_bytes") or 0)
    tool_result_bytes = int(sessions.get("total_tool_result_bytes") or 0)
    large_blob_bytes = int(sessions.get("total_large_blob_bytes") or 0)
    payload_text_bytes = int(sessions.get("total_payload_text_bytes") or 0)
    population = session_population_summary(samples)

    if int(population.get("final_live_sessions") or 0) >= 128:
        hints.append(
            f"Live session population is high ({population['final_live_sessions']} sessions, "
            f"{population.get('final_connected_clients') or 0} connected clients). Reduce or cap session population before optimizing individual transcripts."
        )

    if total_json > 0 and provider_cache_json / total_json >= 0.35:
        hints.append(
            f"Provider cache is a large share of attributed state ({provider_cache_json / total_json:.0%} of total JSON). Prioritize cache compaction, cache invalidation discipline, and avoiding redundant provider-message mirrors."
        )
    if total_json > 0 and tool_result_bytes / total_json >= 0.25:
        hints.append(
            f"Tool results are heavy ({tool_result_bytes / total_json:.0%} of total JSON). Consider truncating stored tool output, summarizing verbose results, or storing large artifacts out-of-line."
        )
    if total_json > 0 and large_blob_bytes / total_json >= 0.15:
        hints.append(
            f"Large blobs are materially retained ({large_blob_bytes / total_json:.0%} of total JSON). Focus on blob thresholds, attachment retention, and aggressive post-use slimming."
        )
    if payload_text_bytes > 0 and total_json > 0 and payload_text_bytes / total_json >= 0.45:
        hints.append(
            f"Transcript payload text dominates attributed state ({payload_text_bytes / total_json:.0%} of total JSON). Compaction and transcript summarization will likely pay off."
        )

    last_process = samples[-1] if samples else None
    process_diag = (last_process.raw.get("process_diagnostics") or {}) if last_process else {}
    resident_minus_active = process_diag.get("allocator_resident_minus_active_bytes")
    pss_minus_allocated = process_diag.get("pss_minus_allocator_allocated_bytes")
    if isinstance(resident_minus_active, int) and resident_minus_active >= 64 * 1024 * 1024:
        hints.append(
            f"Allocator resident slack is high ({fmt_mb(resident_minus_active)} above active). Some memory pressure may be allocator retention rather than live app state."
        )
    if isinstance(pss_minus_allocated, int) and pss_minus_allocated >= 64 * 1024 * 1024:
        hints.append(
            f"PSS is materially above allocator allocated ({fmt_mb(pss_minus_allocated)} delta), suggesting shared mappings, allocator overhead, or retained pages are worth checking alongside app-owned structures."
        )

    embedding_events = [s for s in samples if s.trigger_category in {"embedding_loaded", "embedding_unloaded"}]
    if embedding_events:
        hints.append(
            f"Embedding lifecycle events were observed ({len(embedding_events)} samples). Compare memory before/after those windows to decide whether local embeddings should unload more aggressively."
        )

    if session_peaks:
        heaviest = session_peaks[0]
        hints.append(
            f"Heaviest observed session was {heaviest['session_id']} at {fmt_mb(heaviest['peak_json_bytes'])} attributed JSON. Start optimization work with that session’s transcript and tool-result profile."
        )

    if not hints:
        hints.append("No single dominant culprit stood out yet. Collect more runtime history and compare multiple attribution samples after heavier real usage.")
    return hints


def build_client_hints(samples: list[Sample], client_peaks: list[dict[str, Any]]) -> list[str]:
    hints: list[str] = []
    last_attr = last_attribution_sample(samples)
    if not last_attr or not last_attr.totals:
        return ["Need at least one client attribution sample before generating optimization hints."]

    totals = last_attr.totals
    total = int(totals.get("total_attributed_bytes") or 0)
    display = int(totals.get("display_messages_estimate_bytes") or 0)
    provider_messages = int(totals.get("provider_messages_json_bytes") or 0)
    side_panel = int(totals.get("side_panel_estimate_bytes") or 0)
    remote_state = int(totals.get("remote_state_bytes") or 0)

    if total > 0 and display / total >= 0.45:
        hints.append(
            f"Display-message state is a large share of attributed client memory ({display / total:.0%}). Tighten UI duplication and display-history retention first."
        )
    if total > 0 and provider_messages / total >= 0.20:
        hints.append(
            f"Resident provider-message copies are a meaningful share of client memory ({provider_messages / total:.0%}). Prefer borrowing or lazy hydration where possible."
        )
    if total > 0 and side_panel / total >= 0.15:
        hints.append(
            f"Side-panel state is materially retained ({side_panel / total:.0%} of attributed client memory). Focus on page content retention and render-cache discipline."
        )
    if total > 0 and remote_state / total >= 0.10:
        hints.append(
            f"Remote session metadata is non-trivial ({remote_state / total:.0%} of attributed client memory). Review retained model/session lists and remote bootstrap state."
        )

    coverage = build_coverage_report(last_attr)
    pss = coverage.get("pss_bytes")
    retained = coverage.get("allocator_retained_resident_estimate_bytes")
    if isinstance(pss, int) and isinstance(retained, int) and pss > 0 and retained / pss >= 0.30:
        hints.append(
            f"Allocator retention dominates PSS ({retained / pss:.0%}, {fmt_mb(retained)}). This is freed-but-held heap, not live app state; malloc_trim/purge cadence matters more than estimator coverage here."
        )
    unattributed_live = coverage.get("unattributed_live_heap_bytes")
    live = coverage.get("allocator_live_bytes")
    if (
        isinstance(unattributed_live, int)
        and isinstance(live, int)
        and live > 0
        and unattributed_live / live >= 0.40
    ):
        hints.append(
            f"Estimators miss {unattributed_live / live:.0%} of live heap ({fmt_mb(unattributed_live)}). The real estimator gap is tokio/render/runtime structures, not allocator slack."
        )

    if client_peaks:
        heaviest = client_peaks[0]
        hints.append(
            f"Heaviest observed client session was {heaviest['session_id']} at {fmt_mb(heaviest['peak_total_attributed_bytes'])} attributed client memory. Start with that session’s display and provider-message layers."
        )

    if not hints:
        hints.append("No single dominant client-side culprit stood out yet. Collect more client runtime history during heavier UI usage.")
    return hints
