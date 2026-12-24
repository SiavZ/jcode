# Purpose: Print a runtime memory summary for a person or as JSON.
# Invariants: Printing never changes the summary.
# Outbound module/file tree:
# scripts/runtime_memory_report.py
# ├── external: collections [runtime]
# ├── external: pathlib [runtime]
# ├── external: typing [runtime]
# └── scripts/runtime_memory_metrics.py
"""Print a runtime-memory summary for a person or as JSON."""

from __future__ import annotations

from collections import Counter
from pathlib import Path
from typing import Any

from runtime_memory_metrics import fmt_duration_ms, fmt_mb, fmt_signed_mb, fmt_ts


def print_human(summary: dict[str, Any], paths: list[Path]) -> None:
    if "targets" in summary:
        print("Runtime Memory Log Analysis")
        print("===========================")
        if paths:
            print(f"files: {len(paths)}")
            for path in paths:
                print(f"  - {path}")
        for target, target_summary in summary["targets"].items():
            print(f"\n[{target}]")
            print_human(target_summary, [])
        return

    print("Runtime Memory Log Analysis")
    print("===========================")
    if paths:
        print(f"files: {len(paths)}")
        for path in paths:
            print(f"  - {path}")
    print(f"samples: {summary['sample_count']}")
    if summary.get("instance_id"):
        print(f"instance: {summary['instance_id']}")
    if summary.get("first_timestamp_ms") is not None:
        print(f"window: {fmt_ts(summary['first_timestamp_ms'])} -> {fmt_ts(summary['last_timestamp_ms'])}")
        print(
            f"duration: {fmt_duration_ms(summary['last_timestamp_ms'] - summary['first_timestamp_ms'])}"
        )

    proc = summary.get("process") or {}
    if proc:
        print("\nProcess memory")
        print("--------------")
        print(f"baseline PSS: {fmt_mb(proc.get('baseline_pss_bytes'))}")
        print(f"final PSS:    {fmt_mb(proc.get('final_pss_bytes'))} ({fmt_signed_mb(proc.get('net_pss_growth_bytes'))})")
        print(f"peak PSS:     {fmt_mb(proc.get('peak_pss_bytes'))} ({fmt_signed_mb(proc.get('peak_growth_vs_baseline_bytes'))} vs baseline)")
        print(f"median PSS:   {fmt_mb(proc.get('median_pss_bytes'))}")
        peak_ts = proc.get("peak_timestamp_ms")
        if peak_ts is not None:
            print(
                f"peak trigger: {fmt_ts(peak_ts)} | {proc.get('peak_trigger_category') or 'unknown'} / {proc.get('peak_trigger_reason') or 'unknown'}"
            )
        print(
            f"allocator: allocated {fmt_mb(proc.get('allocator_allocated_bytes'))} | resident {fmt_mb(proc.get('allocator_resident_bytes'))} | retained {fmt_mb(proc.get('allocator_retained_bytes'))}"
        )

    population = summary.get("session_population") or {}
    if population:
        print("\nSession population")
        print("------------------")
        print(
            f"live sessions:     {population.get('baseline_live_sessions')} -> {population.get('final_live_sessions')} "
            f"({population.get('net_live_session_growth'):+d}) | peak {population.get('peak_live_sessions')}"
        )
        print(
            f"connected clients: {population.get('final_connected_clients') if population.get('final_connected_clients') is not None else 'n/a'} | "
            f"detached/headless {population.get('detached_or_headless_live_sessions') if population.get('detached_or_headless_live_sessions') is not None else 'n/a'}"
        )
        print(
            f"allocator growth:  {fmt_signed_mb(population.get('net_allocator_live_growth_bytes'))} | "
            f"{fmt_mb(population.get('allocator_growth_per_added_session_bytes'))} per added session"
        )

    incident = summary.get("incident") or {}
    if incident:
        print("\nIncident assessment")
        print("-------------------")
        print(
            f"severity: {incident.get('severity')} | cause: {incident.get('primary_cause')} | confidence: {incident.get('confidence')}"
        )
        print(incident.get("summary") or "")
        for item in incident.get("evidence") or []:
            print(f"- evidence: {item}")
        print("next actions:")
        for action in incident.get("recommended_actions") or []:
            print(f"  {action.get('priority')}. {action.get('action')}")
            if action.get("why"):
                print(f"     why: {action['why']}")
            for command in action.get("commands") or []:
                print(f"     $ {command}")

    coverage = summary.get("coverage") or {}
    if coverage:
        print("\nAttribution coverage (last attribution sample)")
        print("----------------------------------------------")
        print(f"PSS:                {fmt_mb(coverage.get('pss_bytes'))}")
        if coverage.get("pss_anon_bytes") is not None or coverage.get("pss_file_bytes") is not None:
            print(
                f"PSS split:          anon {fmt_mb(coverage.get('pss_anon_bytes'))} | file {fmt_mb(coverage.get('pss_file_bytes'))} | shmem {fmt_mb(coverage.get('pss_shmem_bytes'))}"
            )
        print(f"attributed live:    {fmt_mb(coverage.get('attributed_live_bytes'))}")
        print(f"allocator live:     {fmt_mb(coverage.get('allocator_live_bytes'))}")
        if coverage.get("unattributed_live_heap_bytes") is not None:
            print(f"unattributed live:  {fmt_mb(coverage.get('unattributed_live_heap_bytes'))}")
        print(
            f"allocator retained: {fmt_mb(coverage.get('allocator_retained_resident_estimate_bytes'))}"
        )
        if coverage.get("main_stack_bytes") is not None or coverage.get("thread_count") is not None:
            threads = coverage.get("thread_count")
            print(
                f"stacks/threads:     main stack {fmt_mb(coverage.get('main_stack_bytes'))} | stack estimate {fmt_mb(coverage.get('thread_stack_estimate_bytes'))} | threads {threads if threads is not None else 'n/a'}"
            )
        ratio_pss = coverage.get("coverage_ratio_pss")
        ratio_live = coverage.get("coverage_ratio_live_heap")
        if ratio_pss is not None or ratio_live is not None:
            pss_text = f"{ratio_pss:.1%}" if isinstance(ratio_pss, int | float) else "n/a"
            live_text = f"{ratio_live:.1%}" if isinstance(ratio_live, int | float) else "n/a"
            print(f"coverage:           vs PSS {pss_text} | vs live heap {live_text}")
        if coverage.get("explained_pss_bytes") is not None:
            explained_ratio = coverage.get("explained_ratio")
            ratio_text = (
                f"{explained_ratio:.1%}" if isinstance(explained_ratio, int | float) else "n/a"
            )
            print(
                f"explained PSS:      {fmt_mb(coverage.get('explained_pss_bytes'))} ({ratio_text}) | unexplained {fmt_mb(coverage.get('unexplained_pss_bytes'))}"
            )

    print("\nEvent counts")
    print("------------")
    for category, count in list((summary.get("event_counts") or {}).items())[:12]:
        print(f"{category}: {count}")

    print("\nTop PSS spikes")
    print("-------------")
    spikes = summary.get("top_spikes") or []
    if not spikes:
        print("No spikes above threshold.")
    for spike in spikes:
        print(
            f"{fmt_ts(spike['from'])} -> {fmt_ts(spike['to'])} | {fmt_signed_mb(spike['delta_pss_bytes'])} | {spike['to_trigger_category'] or 'unknown'} / {spike['to_trigger_reason'] or 'unknown'}"
        )

    print("\nTop attribution deltas")
    print("----------------------")
    deltas = summary.get("top_attribution_deltas") or []
    if not deltas:
        print("Need at least two attribution samples.")
    for delta in deltas:
        print(
            f"{fmt_ts(delta['from'])} -> {fmt_ts(delta['to'])} | total {fmt_signed_mb(delta['delta_total_json_bytes'])} | cache {fmt_signed_mb(delta['delta_provider_cache_json_bytes'])} | tool {fmt_signed_mb(delta['delta_tool_result_bytes'])} | blob {fmt_signed_mb(delta['delta_large_blob_bytes'])} | text {fmt_signed_mb(delta['delta_payload_text_bytes'])} | {delta['to_trigger_category'] or 'unknown'}"
        )

    target = summary.get("target") or "server"
    section_title = "Heaviest sessions" if target == "server" else "Heaviest clients"
    print(f"\n{section_title}")
    print("-" * len(section_title))
    sessions = summary.get("top_sessions") or []
    clients = summary.get("top_clients") or []
    if not sessions:
        if target == "server":
            print("No per-session attribution data yet.")
    for item in sessions:
        print(
            f"{item['session_id']} | peak json {fmt_mb(item['peak_json_bytes'])} | provider cache {fmt_mb(item['peak_provider_cache_json_bytes'])} | tool results {fmt_mb(item['peak_tool_result_bytes'])} | large blobs {fmt_mb(item['peak_large_blob_bytes'])} | provider={item.get('provider') or 'unknown'} model={item.get('model') or 'unknown'}"
        )
    if target == "client":
        if not clients:
            print("No per-client attribution data yet.")
        for item in clients:
            print(
                f"{item['session_id']} | peak attributed {fmt_mb(item['peak_total_attributed_bytes'])} | display {fmt_mb(item['peak_display_messages_estimate_bytes'])} | provider view {fmt_mb(item['peak_provider_messages_json_bytes'])} | side panel {fmt_mb(item['peak_side_panel_estimate_bytes'])} | provider={item.get('provider') or 'unknown'} model={item.get('model') or 'unknown'}"
            )

    print("\nOptimization hints")
    print("------------------")
    for hint in summary.get("hints") or []:
        print(f"- {hint}")


def to_jsonable(value: Any) -> Any:
    if isinstance(value, Counter):
        return dict(value)
    if isinstance(value, dict):
        return {key: to_jsonable(inner) for key, inner in value.items()}
    if isinstance(value, list):
        return [to_jsonable(item) for item in value]
    return value


def print_instance_inventory(inventory: list[dict[str, Any]], paths: list[Path]) -> None:
    print("Runtime Memory Process Instances")
    print("================================")
    print(f"files: {len(paths)}")
    for item in inventory:
        print(
            f"{item['instance_id']} | target={item['target']} | samples={item['sample_count']} | "
            f"{fmt_ts(item['first_timestamp_ms'])} -> {fmt_ts(item['last_timestamp_ms'])} | "
            f"duration={fmt_duration_ms(item['duration_ms'])}"
        )
