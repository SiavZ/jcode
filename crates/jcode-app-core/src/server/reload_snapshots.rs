// Purpose: Collect recovery candidates and snapshot live sessions that lack durable session files.
// Invariants: Union active turns with member and initiator state and avoid manufacturing a retry after hosted work drained.
// Outbound module/file tree:
// crates/jcode-app-core/src/server/reload_snapshots.rs
// ├── crates/jcode-agent-runtime/src/lib.rs
// ├── crates/jcode-app-core/src/agent.rs
// ├── crates/jcode-app-core/src/server/reload_recovery.rs
// ├── crates/jcode-app-core/src/server/reload_trace.rs
// ├── crates/jcode-app-core/src/server/session_manager.rs
// ├── crates/jcode-app-core/src/server/state.rs
// ├── crates/jcode-app-core/src/tool/selfdev/mod.rs
// ├── crates/jcode-app-core/src/turn_cancel_registry.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/session.rs
// ├── external: serde_json [runtime]
// ├── external: std [runtime]
// └── external: tokio [runtime]
// Inbound consuming file tree:
// crates/jcode-app-core/src/server/reload_snapshots.rs
// ├── crates/jcode-app-core/src/server/reload.rs
// └── crates/jcode-app-core/src/server/reload_tests.rs
use super::*;

/// Swarm status can lag turn startup (or the member can be absent entirely).
/// Union actual turn registrations with running members and the reload initiator,
/// retaining known headless metadata even for members not marked running.
fn reload_recovery_candidates<'a>(
    members: impl IntoIterator<Item = (&'a str, &'a str, bool)>,
    active_session_ids: Vec<String>,
    triggering_session: Option<&str>,
) -> Vec<(String, bool)> {
    let members: HashMap<_, _> = members
        .into_iter()
        .map(|(id, status, headless)| (id, (status, headless)))
        .collect();
    let mut candidates: HashMap<String, bool> = members
        .iter()
        // A rate-limited member is parked in a quota wait inside its turn.
        .filter(|(_, (status, _))| matches!(*status, "running" | "rate_limited"))
        .map(|(id, (_, headless))| ((*id).to_string(), *headless))
        .collect();
    for id in active_session_ids
        .into_iter()
        .chain(triggering_session.map(str::to_string))
    {
        let headless = members
            .get(id.as_str())
            .is_some_and(|(_, headless)| *headless);
        candidates.entry(id).or_insert(headless);
    }
    let mut candidates: Vec<_> = candidates.into_iter().collect();
    candidates.sort_by(|a, b| a.0.cmp(&b.0));
    candidates
}

pub(super) async fn persist_reload_recovery_intents(
    reload_id: &str,
    swarm_members: &Arc<RwLock<HashMap<String, SwarmMember>>>,
    triggering_session: Option<&str>,
    interrupting: bool,
) {
    let candidates = {
        let members = swarm_members.read().await;
        let active_session_ids = crate::turn_cancel_registry::active_session_ids();
        let snapshot = members
            .iter()
            .map(|(session_id, member)| {
                serde_json::json!({
                    "session_id": session_id,
                    "status": member.status,
                    "is_headless": member.is_headless,
                    "swarm_id": member.swarm_id,
                    "role": member.role,
                })
            })
            .collect::<Vec<_>>();
        crate::server::reload_trace::record_value(
            reload_id,
            "candidate_snapshot",
            serde_json::json!({
                "triggering_session": triggering_session,
                "members": snapshot,
                "active_session_ids": active_session_ids,
            }),
        );
        reload_recovery_candidates(
            members
                .iter()
                .map(|(id, member)| (id.as_str(), member.status.as_str(), member.is_headless)),
            active_session_ids,
            triggering_session,
        )
    };

    for (session_id, is_headless) in candidates {
        let reload_ctx = ReloadContext::peek_for_session(&session_id).unwrap_or_else(|error| {
            crate::logging::warn(&format!(
                "Cannot read reload context for {session_id}: {error}"
            ));
            None
        });
        let is_triggering = Some(session_id.as_str()) == triggering_session;
        let Some(directive) = ReloadContext::recovery_directive_for_session(
            &session_id,
            reload_ctx.as_ref(),
            // A hosted turn drained before exec. Swarm status can still say
            // running until its client handles Done. Preserve explicit reload
            // context, never manufacture a continuation from that stale row.
            interrupting && (is_headless || !is_triggering),
            None,
        ) else {
            crate::server::reload_trace::record_value(
                reload_id,
                "intent_skipped",
                serde_json::json!({
                    "session_id": session_id,
                    "triggering": is_triggering,
                    "is_headless": is_headless,
                    "has_reload_ctx": reload_ctx.is_some(),
                    "reason": "no directive generated",
                }),
            );
            crate::logging::info(&format!(
                "reload recovery store: no directive generated for reload_id={} session={} triggering={} headless={} has_reload_ctx={}",
                reload_id,
                session_id,
                is_triggering,
                is_headless,
                reload_ctx.is_some()
            ));
            continue;
        };

        let role = if is_headless {
            ReloadRecoveryRole::Headless
        } else if is_triggering {
            ReloadRecoveryRole::Initiator
        } else {
            ReloadRecoveryRole::InterruptedPeer
        };
        let reason = if is_triggering {
            "triggering session for reload"
        } else if is_headless {
            "headless session running during reload"
        } else {
            "attached peer session running during reload"
        };

        if let Err(err) = crate::server::reload_recovery::persist_intent(
            reload_id,
            &session_id,
            role,
            directive,
            reason,
        ) {
            crate::server::reload_trace::record_value(
                reload_id,
                "intent_persist_failed",
                serde_json::json!({
                    "session_id": session_id,
                    "error": err.to_string(),
                }),
            );
            crate::logging::warn(&format!(
                "reload recovery store: failed to persist intent reload_id={} session={}: {}",
                reload_id, session_id, err
            ));
        } else {
            crate::server::reload_trace::record_value(
                reload_id,
                "intent_persisted",
                serde_json::json!({
                    "session_id": session_id,
                    "triggering": is_triggering,
                    "is_headless": is_headless,
                }),
            );
        }
    }
}

/// Snapshot live in-memory sessions that have no durable file in `sessions/`
/// yet (for example newly opened empty panels in Desktop/iOS/SDK/TUI) into the
/// transient reload-handoff store so reconnecting clients do not hit
/// `Unknown session` after the daemon execs into its replacement binary.
pub(in crate::server) async fn persist_unpersisted_live_sessions(
    reload_id: &str,
    sessions: &SessionAgents,
) -> usize {
    let pruned = crate::session::prune_expired_reload_handoffs();
    let live: Vec<(String, Arc<tokio::sync::Mutex<crate::agent::Agent>>)> = {
        let guard = sessions.read().await;
        guard
            .iter()
            .map(|(id, agent)| (id.clone(), Arc::clone(agent)))
            .collect()
    };

    let mut snapshots = Vec::new();
    let mut skipped_busy = 0usize;
    for (session_id, agent_arc) in live {
        if crate::session::session_exists(&session_id) {
            continue;
        }
        match tokio::time::timeout(Duration::from_millis(50), agent_arc.lock()).await {
            Ok(agent) => {
                if !crate::session::session_exists(&session_id) {
                    snapshots.push(agent.session_for_split().clone());
                }
            }
            Err(_) => {
                skipped_busy += 1;
            }
        }
    }

    let mut saved = 0usize;
    let mut failed = 0usize;
    for snapshot in snapshots {
        match crate::session::save_reload_handoff(&snapshot) {
            Ok(()) => saved += 1,
            Err(error) => {
                failed += 1;
                crate::logging::warn(&format!(
                    "Server: failed to persist reload handoff for unpersisted live session {}: {}",
                    snapshot.id, error
                ));
            }
        }
    }

    if saved > 0 || failed > 0 || pruned > 0 || skipped_busy > 0 {
        crate::logging::info(&format!(
            "Server: reload live-session handoff complete request={} saved={} failed={} skipped_busy={} pruned={}",
            reload_id, saved, failed, skipped_busy, pruned
        ));
        crate::server::reload_trace::record_value(
            reload_id,
            "live_session_handoffs_persisted",
            serde_json::json!({
                "saved": saved,
                "failed": failed,
                "skipped_busy": skipped_busy,
                "pruned": pruned,
            }),
        );
    }

    saved
}

#[cfg(test)]
mod recovery_candidate_tests {
    use super::reload_recovery_candidates;
    use crate::turn_cancel_registry::{active_session_ids, register_active_turn};
    use jcode_agent_runtime::InterruptSignal;

    #[test]
    fn includes_registered_ready_and_absent_members_preserving_headless_metadata() {
        let ready = "reload_candidates_ready";
        let absent = "reload_candidates_absent";
        let _ready_turn = register_active_turn(ready, InterruptSignal::new());
        let _absent_turn = register_active_turn(absent, InterruptSignal::new());
        let candidates = reload_recovery_candidates(
            [(ready, "ready", true), ("idle", "ready", false)],
            active_session_ids(),
            Some(ready),
        );
        assert!(candidates.contains(&(ready.to_string(), true)));
        assert!(candidates.contains(&(absent.to_string(), false)));
        assert!(!candidates.iter().any(|(id, _)| id == "idle"));
        assert_eq!(candidates.iter().filter(|(id, _)| id == ready).count(), 1);
    }

    #[test]
    fn unions_running_active_and_triggering_sessions_in_sorted_unique_order() {
        assert_eq!(
            reload_recovery_candidates(
                [("running", "running", true), ("trigger", "ready", true)],
                vec![
                    "running".to_string(),
                    "active".to_string(),
                    "active".to_string()
                ],
                Some("trigger"),
            ),
            vec![
                ("active".to_string(), false),
                ("running".to_string(), true),
                ("trigger".to_string(), true),
            ]
        );
        assert_eq!(
            reload_recovery_candidates([], Vec::new(), Some("unknown-trigger")),
            vec![("unknown-trigger".to_string(), false)]
        );
    }
}
