// Purpose: Resolve live and departed peers and summarize all or any completion conditions.
// Invariants: Exclude the requester from dynamic rosters and never count an unknown member as terminal.
// Outbound module/file tree:
// crates/jcode-app-core/src/server/comm_await/status.rs
// ├── crates/jcode-app-core/src/server/state.rs
// ├── crates/jcode-app-core/src/server/swarm_mutation_state.rs
// ├── crates/jcode-base/src/session/persistence/load.rs
// ├── crates/jcode-base/src/session/record.rs
// ├── crates/jcode-protocol/src/swarm_status.rs
// ├── crates/jcode-session-types/src/lib.rs
// ├── external: std [runtime]
// └── external: tokio [runtime]
// Inbound consuming file tree:
// crates/jcode-app-core/src/server/comm_await/status.rs
// ├── crates/jcode-app-core/src/server/comm_await.rs
// ├── crates/jcode-app-core/src/server/comm_await/watcher.rs
// ├── crates/jcode-app-core/src/server/comm_control_tests/await_cache_freshness.rs
// ├── crates/jcode-app-core/src/server/comm_control_tests/await_explicit_stop.rs
// └── crates/jcode-app-core/src/server/comm_control_tests/await_recovery_spam.rs
use super::*;
use crate::server::swarm_mutation_state::{departure, explicit_stop};

pub(in crate::server) async fn awaited_member_statuses(
    req_session_id: &str,
    swarm_id: &str,
    requested_ids: &[String],
    target_status: &[String],
    swarm_members: &Arc<RwLock<HashMap<String, SwarmMember>>>,
    swarms_by_id: &Arc<RwLock<HashMap<String, HashSet<String>>>>,
) -> Vec<AwaitedMemberStatus> {
    let watch_ids = if requested_ids.is_empty() {
        current_peer_ids(req_session_id, swarm_id, swarms_by_id).await
    } else {
        requested_ids.to_vec()
    };

    let members = swarm_members.read().await;
    let live = watch_ids.iter().map(|session_id| {
        let member = members.get(session_id)?;
        Some((
            member.friendly_name.clone(),
            member.status.clone(),
            member.latest_completion_report.clone(),
        ))
    });
    let live: Vec<_> = live.collect();
    drop(members); // The fallbacks read the disk, and a stalled read would block every writer.
    watch_ids
        .iter()
        .zip(live)
        .map(|(session_id, live)| {
            let (name, status, completion_report) = live
                .or_else(|| {
                    crate::server::run_blocking_io(|| explicit_stop(swarm_id, session_id))
                        .map(|name| (name, "stopped".to_string(), None))
                })
                .or_else(|| {
                    crate::server::run_blocking_io(|| departure(swarm_id, session_id))
                        .map(|(name, status)| (name, status, None))
                })
                .or_else(|| {
                    persisted_terminal_status(session_id).map(|status| (None, status, None))
                })
                .unwrap_or_else(|| (None, "unknown".to_string(), None));
            // A missing runtime member is not evidence of completion. In
            // particular, the registry can be empty while a daemon restarts.
            let done = status != "unknown" && target_status.contains(&status);
            AwaitedMemberStatus {
                session_id: session_id.clone(),
                friendly_name: name,
                status,
                done,
                completion_report,
            }
        })
        .collect()
}

/// A worker that dropped out of the live registry without an explicit stop
/// (crash, error, closed client) still has a persisted session. Report its
/// terminal state so awaits resolve instead of hanging on "unknown" until
/// timeout. Non-terminal persisted states (e.g. active during a daemon
/// restart) stay unknown, because absence is not evidence of completion.
fn persisted_terminal_status(session_id: &str) -> Option<String> {
    let Ok(session) =
        crate::server::run_blocking_io(|| crate::session::Session::load_startup_stub(session_id))
    else {
        return None;
    };
    terminal_status_label(&session.status)
}

pub(in crate::server) fn terminal_status_label(
    status: &crate::session::SessionStatus,
) -> Option<String> {
    use crate::session::SessionStatus;
    match status {
        SessionStatus::Crashed { .. } | SessionStatus::Error { .. } => Some("failed".into()),
        SessionStatus::Closed => Some("stopped".into()),
        _ => None,
    }
}

pub(super) async fn current_peer_ids(
    requester: &str,
    swarm: &str,
    swarms: &RwLock<HashMap<String, HashSet<String>>>,
) -> Vec<String> {
    let swarms = swarms.read().await;
    let mut peers: Vec<_> = swarms
        .get(swarm)
        .into_iter()
        .flatten()
        .filter(|id| id.as_str() != requester)
        .cloned()
        .collect();
    peers.sort();
    peers
}

pub(super) fn short_member_name(member: &AwaitedMemberStatus) -> String {
    member.friendly_name.clone().unwrap_or_else(|| {
        member
            .session_id
            .strip_prefix("session_")
            .and_then(|id| id.split('_').next())
            .filter(|name| !name.is_empty())
            .map(str::to_string)
            .unwrap_or_else(|| member.session_id.chars().take(12).collect())
    })
}

pub(in crate::server) fn timeout_summary(member_statuses: &[AwaitedMemberStatus]) -> String {
    let pending: Vec<String> = member_statuses
        .iter()
        .filter(|member| !member.done)
        .map(|member| format!("{} ({})", short_member_name(member), member.status))
        .collect();
    if pending.is_empty() {
        return "Timed out. No watched members are available.".to_string();
    }
    format!("Timed out. Still waiting on: {}", pending.join(", "))
}

fn completion_summary(member_statuses: &[AwaitedMemberStatus]) -> String {
    let done_names: Vec<String> = member_statuses.iter().map(short_member_name).collect();
    format!(
        "All {} members are done: {}",
        done_names.len(),
        done_names.join(", ")
    )
}

pub(in crate::server) fn completion_mode(mode: Option<&str>) -> &str {
    match mode {
        Some("any") => "any",
        _ => "all",
    }
}

pub(in crate::server) fn mode_satisfied(
    member_statuses: &[AwaitedMemberStatus],
    mode: Option<&str>,
) -> bool {
    match completion_mode(mode) {
        "any" => member_statuses.iter().any(|status| status.done),
        _ => member_statuses.iter().all(|status| status.done),
    }
}

pub(in crate::server) fn mode_summary(
    member_statuses: &[AwaitedMemberStatus],
    mode: Option<&str>,
) -> String {
    match completion_mode(mode) {
        "any" => {
            let matching: Vec<String> = member_statuses
                .iter()
                .filter(|member| member.done)
                .map(short_member_name)
                .collect();
            format!(
                "Matched {} member{}: {}",
                matching.len(),
                if matching.len() == 1 { "" } else { "s" },
                matching.join(", ")
            )
        }
        _ => completion_summary(member_statuses),
    }
}

pub(in crate::server) fn deadline_to_instant(deadline_unix_ms: u64) -> tokio::time::Instant {
    let now_ms = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or(Duration::ZERO)
        .as_millis() as u64;
    tokio::time::Instant::now() + Duration::from_millis(deadline_unix_ms.saturating_sub(now_ms))
}
