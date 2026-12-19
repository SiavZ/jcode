// Purpose: Build the server memory incident report by classifying PSS, growth and live session population into warning or critical causes.
// Invariants: Never lock an Agent and compare growth against the first sample inside a fifteen-minute window.
// Outbound module/file tree:
// crates/jcode-app-core/src/server/debug_server_state/incident.rs
// ├── crates/jcode-app-core/src/server/debug_server_state.rs
// ├── crates/jcode-app-core/src/server/debug_server_state/estimates.rs
// ├── crates/jcode-app-core/src/server/debug_server_state/incident/tests.rs
// ├── crates/jcode-base/src/process_memory.rs
// ├── crates/jcode-base/src/runtime_memory_log.rs
// ├── external: serde [runtime]
// └── external: serde_json [runtime]
use super::estimates::summarize_status_counts;
use super::*;
use serde::Serialize;

const MEMORY_INCIDENT_WINDOW_MS: u128 = 15 * 60 * 1_000;
const MEMORY_WARNING_PSS_BYTES: u64 = 1024 * 1024 * 1024;
const MEMORY_CRITICAL_PSS_BYTES: u64 = 2 * 1024 * 1024 * 1024;
const MEMORY_WARNING_GROWTH_BYTES: u64 = 256 * 1024 * 1024;
const MEMORY_CRITICAL_GROWTH_BYTES: u64 = 1024 * 1024 * 1024;
const MEMORY_WARNING_LIVE_SESSIONS: usize = 128;
const MEMORY_CRITICAL_LIVE_SESSIONS: usize = 512;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct MemoryIncidentDecision {
    severity: &'static str,
    primary_cause: &'static str,
    confidence: &'static str,
}

#[derive(Debug, Default, Serialize)]
struct LiveSwarmPopulation {
    swarm_id: String,
    live_sessions: usize,
    headless_live_sessions: usize,
    status_counts: HashMap<String, usize>,
}

#[derive(Debug, Clone, Copy)]
struct MemoryIncidentMetrics {
    pss_bytes: u64,
    pss_growth_bytes: u64,
    allocator_live_bytes: u64,
    allocator_retained_resident_bytes: u64,
    live_sessions: usize,
    headless_live_sessions: usize,
    connected_clients: usize,
}

fn classify_memory_incident(metrics: MemoryIncidentMetrics) -> MemoryIncidentDecision {
    let detached_or_headless = metrics
        .live_sessions
        .saturating_sub(metrics.connected_clients);
    let session_population_dominates = metrics.live_sessions >= MEMORY_WARNING_LIVE_SESSIONS
        && (metrics.headless_live_sessions >= MEMORY_WARNING_LIVE_SESSIONS / 2
            || detached_or_headless >= MEMORY_WARNING_LIVE_SESSIONS);
    let retained_share_is_high = metrics.allocator_retained_resident_bytes >= 256 * 1024 * 1024
        && metrics.allocator_retained_resident_bytes.saturating_mul(4) >= metrics.pss_bytes;

    let (primary_cause, confidence) = if session_population_dominates {
        ("runaway_live_session_population", "high")
    } else if retained_share_is_high {
        ("allocator_retention", "high")
    } else if metrics.allocator_live_bytes >= MEMORY_WARNING_PSS_BYTES {
        ("unattributed_live_heap", "medium")
    } else if metrics.pss_bytes >= MEMORY_WARNING_PSS_BYTES {
        ("non_heap_or_mapping_growth", "medium")
    } else {
        ("within_normal_operating_range", "high")
    };

    let critical = metrics.pss_bytes >= MEMORY_CRITICAL_PSS_BYTES
        || metrics.pss_growth_bytes >= MEMORY_CRITICAL_GROWTH_BYTES
        || metrics.live_sessions >= MEMORY_CRITICAL_LIVE_SESSIONS;
    let warning = metrics.pss_bytes >= MEMORY_WARNING_PSS_BYTES
        || metrics.pss_growth_bytes >= MEMORY_WARNING_GROWTH_BYTES
        || metrics.live_sessions >= MEMORY_WARNING_LIVE_SESSIONS;
    let severity = if critical {
        "critical"
    } else if warning {
        "warning"
    } else {
        "healthy"
    };

    MemoryIncidentDecision {
        severity,
        primary_cause,
        confidence,
    }
}

struct MemoryIncidentTrend<'a> {
    current_timestamp_ms: u128,
    baseline: Option<&'a crate::process_memory::ProcessMemoryHistoryEntry>,
    sample_count: usize,
}

fn memory_incident_trend(
    history: &[crate::process_memory::ProcessMemoryHistoryEntry],
) -> MemoryIncidentTrend<'_> {
    // History is currently newest-first. Select by timestamps rather than
    // relying on its storage order, including when a caller reverses it.
    let current_timestamp_ms = history
        .iter()
        .map(|entry| entry.timestamp_ms)
        .max()
        .unwrap_or_default();
    let window_start_ms = current_timestamp_ms.saturating_sub(MEMORY_INCIDENT_WINDOW_MS);
    let mut window = history
        .iter()
        .filter(|entry| entry.timestamp_ms >= window_start_ms);
    let baseline = window.clone().min_by_key(|entry| entry.timestamp_ms);
    let sample_count = window.by_ref().count();
    MemoryIncidentTrend {
        current_timestamp_ms,
        baseline,
        sample_count,
    }
}

pub(super) async fn build_server_memory_incident_payload(
    sessions: &SessionAgents,
    client_connections: &Arc<RwLock<HashMap<String, ClientConnectionInfo>>>,
    swarm_members: &Arc<RwLock<HashMap<String, SwarmMember>>>,
    server_identity: &ServerIdentity,
    server_start_time: Instant,
) -> serde_json::Value {
    // This command intentionally avoids locking any Agent. It must remain usable
    // when thousands of sessions are resident and the full server:memory walk is
    // slow or contended.
    let process = crate::process_memory::snapshot_with_source("server:memory-incident");
    let diagnostics = crate::runtime_memory_log::build_process_diagnostics(&process);
    let history = crate::process_memory::history(512);
    let trend = memory_incident_trend(&history);
    let baseline = trend.baseline;
    let current_pss_bytes = process
        .os
        .as_ref()
        .and_then(|os| os.pss_bytes)
        .or(process.rss_bytes)
        .unwrap_or(0);
    let baseline_pss_bytes = baseline
        .and_then(|entry| {
            entry
                .snapshot
                .os
                .as_ref()
                .and_then(|os| os.pss_bytes)
                .or(entry.snapshot.rss_bytes)
        })
        .unwrap_or(current_pss_bytes);
    let pss_growth_bytes = current_pss_bytes.saturating_sub(baseline_pss_bytes);
    let allocator_live_bytes = process
        .allocator
        .stats
        .as_ref()
        .and_then(|stats| stats.allocated_bytes)
        .unwrap_or(0);
    let allocator_retained_resident_bytes = diagnostics
        .allocator_retained_resident_estimate_bytes
        .unwrap_or(0);

    let live_session_ids: HashSet<String> = sessions.read().await.keys().cloned().collect();
    let connected_clients = client_connections.read().await.len();
    let members = swarm_members.read().await;
    let total_member_count = members.len();
    let total_headless_members = members.values().filter(|member| member.is_headless).count();
    let total_status_counts =
        summarize_status_counts(members.values().map(|member| member.status.as_str()));
    let mut live_status_counts = HashMap::new();
    let mut headless_live_sessions = 0usize;
    let mut untracked_live_sessions = 0usize;
    let mut populations: HashMap<String, LiveSwarmPopulation> = HashMap::new();

    for session_id in &live_session_ids {
        let Some(member) = members.get(session_id) else {
            untracked_live_sessions += 1;
            continue;
        };
        *live_status_counts.entry(member.status.clone()).or_insert(0) += 1;
        if member.is_headless {
            headless_live_sessions += 1;
        }
        let swarm_id = member
            .swarm_id
            .clone()
            .unwrap_or_else(|| "<no-swarm>".to_string());
        let population =
            populations
                .entry(swarm_id.clone())
                .or_insert_with(|| LiveSwarmPopulation {
                    swarm_id,
                    ..LiveSwarmPopulation::default()
                });
        population.live_sessions += 1;
        if member.is_headless {
            population.headless_live_sessions += 1;
        }
        *population
            .status_counts
            .entry(member.status.clone())
            .or_insert(0) += 1;
    }
    drop(members);

    let mut top_live_swarms: Vec<LiveSwarmPopulation> = populations.into_values().collect();
    top_live_swarms.sort_by(|left, right| {
        right
            .live_sessions
            .cmp(&left.live_sessions)
            .then_with(|| left.swarm_id.cmp(&right.swarm_id))
    });
    top_live_swarms.truncate(12);

    let metrics = MemoryIncidentMetrics {
        pss_bytes: current_pss_bytes,
        pss_growth_bytes,
        allocator_live_bytes,
        allocator_retained_resident_bytes,
        live_sessions: live_session_ids.len(),
        headless_live_sessions,
        connected_clients,
    };
    let decision = classify_memory_incident(metrics);
    let detached_live_sessions = live_session_ids.len().saturating_sub(connected_clients);
    let allocated_per_live_session_bytes = (!live_session_ids.is_empty())
        .then(|| allocator_live_bytes / live_session_ids.len() as u64);

    let (summary, actions) = match decision.primary_cause {
        "runaway_live_session_population" => (
            format!(
                "{} live Agent runtimes are resident for {} attached clients; live session population is the dominant operational cause.",
                live_session_ids.len(), connected_clients
            ),
            vec![
                serde_json::json!({
                    "priority": 1,
                    "action": "Pause or cap the producer that is creating headless sessions before doing allocator work.",
                    "why": "The heap is live, so allocator purge cannot release the Agent runtimes.",
                    "commands": ["jcode debug 'swarm:list'", "jcode debug 'server:memory-incident'"]
                }),
                serde_json::json!({
                    "priority": 2,
                    "action": "Inspect top_live_swarms and stop or clean up workers that the owning coordinator no longer needs.",
                    "why": "Target the largest live swarm first; do not destroy active work blindly.",
                    "commands": ["Use `swarm list` and `swarm cleanup` from the owning coordinator", "Use `destroy_session:<id>` only for a confirmed disposable headless session"]
                }),
                serde_json::json!({
                    "priority": 3,
                    "action": "Re-run this report after cleanup and verify both live_sessions and allocator_live_bytes fall.",
                    "why": "A falling live heap confirms session retention was causal.",
                    "commands": ["jcode debug 'server:memory-incident'", "python scripts/analyze_runtime_memory_log.py --days 1"]
                }),
                serde_json::json!({
                    "priority": 4,
                    "action": "Only purge the allocator if retained_resident_bytes remains high after live sessions are reduced.",
                    "why": "Purge is a second-stage response for freed-but-held pages, not live Agents.",
                    "commands": ["jcode debug 'allocator:purge'"]
                }),
            ],
        ),
        "allocator_retention" => (
            "Freed-but-held allocator pages are a material share of resident memory.".to_string(),
            vec![
                serde_json::json!({
                    "priority": 1,
                    "action": "Capture this report, purge the allocator, and compare PSS immediately.",
                    "why": "A large drop proves allocator retention rather than live application state.",
                    "commands": ["jcode debug 'allocator:purge'", "jcode debug 'server:memory-incident'"]
                }),
                serde_json::json!({
                    "priority": 2,
                    "action": "If retention repeatedly regrows, inspect allocation churn and allocator decay settings.",
                    "commands": ["jcode debug 'allocator'", "jcode debug 'allocator:decay:1000'"]
                }),
            ],
        ),
        "unattributed_live_heap" => (
            "Allocator live bytes are high without a large session-population or retention signal.".to_string(),
            vec![
                serde_json::json!({
                    "priority": 1,
                    "action": "Capture full attribution and identify which tracked subsystem is missing from the live heap.",
                    "commands": ["jcode debug 'server:memory'", "python scripts/analyze_runtime_memory_log.py --days 1"]
                }),
                serde_json::json!({
                    "priority": 2,
                    "action": "Escalate to a jemalloc-prof build and heap dump if attribution remains below 50% of live heap.",
                    "commands": ["jcode debug 'allocator:profile:on'", "jcode debug 'allocator:profile:dump /tmp/jcode-server.heap'"]
                }),
            ],
        ),
        "non_heap_or_mapping_growth" => (
            "PSS is high but allocator live bytes do not explain it; inspect mappings, thread stacks, and shared memory.".to_string(),
            vec![serde_json::json!({
                "priority": 1,
                "action": "Inspect OS mappings and thread growth before changing application retention.",
                "commands": ["cat /proc/<server-pid>/smaps_rollup", "pmap -x <server-pid> | sort -k3 -nr | head"]
            })],
        ),
        _ => (
            "No memory incident threshold is currently exceeded.".to_string(),
            vec![serde_json::json!({
                "priority": 1,
                "action": "Continue normal monitoring; compare this report if memory begins to grow.",
                "commands": ["jcode debug 'server:memory-incident'"]
            })],
        ),
    };

    serde_json::json!({
        "schema_version": 1,
        "server": {
            "id": server_identity.id,
            "name": server_identity.name,
            "version": server_identity.version,
            "git_hash": server_identity.git_hash,
            "uptime_secs": server_start_time.elapsed().as_secs(),
        },
        "assessment": {
            "severity": decision.severity,
            "primary_cause": decision.primary_cause,
            "confidence": decision.confidence,
            "summary": summary,
        },
        "process": {
            "rss_bytes": process.rss_bytes,
            "pss_bytes": current_pss_bytes,
            "pss_anon_bytes": process.os.as_ref().and_then(|os| os.pss_anon_bytes),
            "pss_file_bytes": process.os.as_ref().and_then(|os| os.pss_file_bytes),
            "allocator_live_bytes": allocator_live_bytes,
            "allocator_retained_bytes": process.allocator.stats.as_ref().and_then(|stats| stats.retained_bytes),
            "allocator_retained_resident_bytes": allocator_retained_resident_bytes,
            "thread_count": process.thread_count,
        },
        "trend_15m": {
            "baseline_timestamp_ms": baseline.map(|entry| entry.timestamp_ms),
            "baseline_pss_bytes": baseline_pss_bytes,
            "current_timestamp_ms": trend.current_timestamp_ms,
            "current_pss_bytes": current_pss_bytes,
            "pss_growth_bytes": pss_growth_bytes,
            "sample_count": trend.sample_count,
        },
        "population": {
            "live_sessions": live_session_ids.len(),
            "headless_live_sessions": headless_live_sessions,
            "detached_live_sessions": detached_live_sessions,
            "untracked_live_sessions": untracked_live_sessions,
            "connected_clients": connected_clients,
            "allocated_per_live_session_bytes": allocated_per_live_session_bytes,
            "live_status_counts": live_status_counts,
            "top_live_swarms": top_live_swarms,
            "total_swarm_members": total_member_count,
            "total_headless_members": total_headless_members,
            "total_member_status_counts": total_status_counts,
        },
        "thresholds": {
            "warning_pss_bytes": MEMORY_WARNING_PSS_BYTES,
            "critical_pss_bytes": MEMORY_CRITICAL_PSS_BYTES,
            "warning_pss_growth_bytes": MEMORY_WARNING_GROWTH_BYTES,
            "critical_pss_growth_bytes": MEMORY_CRITICAL_GROWTH_BYTES,
            "warning_live_sessions": MEMORY_WARNING_LIVE_SESSIONS,
            "critical_live_sessions": MEMORY_CRITICAL_LIVE_SESSIONS,
        },
        "next_actions": actions,
        "safety": "Preserve active work. Stop the producer first, then clean only sessions confirmed disposable by their owning coordinator.",
        "runbook": "docs/MEMORY_INCIDENT_RUNBOOK.md",
    })
}

#[cfg(test)]
mod tests;
