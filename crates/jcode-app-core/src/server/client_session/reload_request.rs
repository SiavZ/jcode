// Purpose: Decide whether to request an upgrade and announce or defer reload for hosted and local sessions.
// Invariants: Require a newer binary for unforced reloads and avoid interrupting hosted work before the server can restart.
// Outbound module/file tree:
// crates/jcode-app-core/src/server/client_session/reload_request.rs
// ├── crates/jcode-app-core/src/agent.rs
// ├── crates/jcode-app-core/src/server/client_session.rs
// ├── crates/jcode-app-core/src/server/reload.rs
// ├── crates/jcode-app-core/src/server/reload_state.rs
// ├── crates/jcode-app-core/src/server/session_reload_signals.rs
// ├── crates/jcode-app-core/src/server/state.rs
// ├── crates/jcode-app-core/src/server/util.rs
// ├── crates/jcode-base/src/id.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-build-meta/src/lib.rs
// ├── crates/jcode-protocol/src/lib.rs
// ├── external: std [runtime]
// └── external: tokio [runtime]
// Inbound consuming file tree:
// crates/jcode-app-core/src/server/client_session/reload_request.rs
// ├── crates/jcode-app-core/src/server/client_session.rs
// └── crates/jcode-app-core/src/server/client_session_tests/reload_signals.rs
use super::*;
use crate::server::state::send_event_to_targets;

pub(in crate::server) async fn handle_reload(
    id: u64,
    force: bool,
    client_session_id: &str,
    agent: &Arc<Mutex<Agent>>,
    swarm_members: &Arc<RwLock<HashMap<String, SwarmMember>>>,
    client_event_tx: &mpsc::UnboundedSender<ServerEvent>,
) {
    // A non-forced reload (e.g. `jcode server reload`) is a graceful upgrade
    // request: only reload when this server is provably running older code than
    // an available reload candidate. This keeps us from downgrading a newer
    // server (such as a self-dev daemon next to an older release client) and
    // from re-entering the reload-loop family (#277), where a server that merely
    // "differs" can never make the difference go away by reloading.
    if !force && !crate::server::server_has_newer_binary() {
        crate::logging::info(&format!(
            "handle_reload: skipping non-forced reload for client_session_id={} (no strictly-newer binary)",
            client_session_id
        ));
        // Tell the requester this was a deliberate no-op (not a silent success)
        // so callers like `jcode server reload` can report "already up to date"
        // distinctly from an actual reload.
        send_event_to_targets(
            [client_event_tx],
            ServerEvent::ReloadProgress {
                step: "skip".to_string(),
                message: "Server already running the newest binary; no reload needed.".to_string(),
                success: Some(true),
                output: None,
            },
        );
        send_event_to_targets([client_event_tx], ServerEvent::Done { id });
        return;
    }

    let request_id = crate::id::new_id("reload");
    // Even a forced hosted reload must wait for idle admission. Starting
    // rejects new turns and implies an interruption to recovery, so only
    // await_reload_signal can publish it on a hosted daemon.
    let hosted = crate::server::reload::hosted_daemon();
    let deferred = crate::server::reload::hosted_reload_busy();
    let (triggering_session, prefer_selfdev_binary) = match agent.try_lock() {
        Ok(agent_guard) => (
            Some(agent_guard.session_id().to_string()),
            agent_guard.is_canary(),
        ),
        Err(_) => {
            crate::logging::warn(&format!(
                "SERVER_RELOAD_AGENT_BUSY request_id={} client_session_id={} fallback_triggering_session={} prefer_selfdev_binary=false",
                request_id, client_session_id, client_session_id
            ));
            (Some(client_session_id.to_string()), false)
        }
    };

    if !hosted {
        if let Err(refusal) = crate::server::startable_reload_target(prefer_selfdev_binary).await {
            send_event_to_targets([client_event_tx], reload_refused(refusal));
            send_event_to_targets([client_event_tx], ServerEvent::Done { id });
            return;
        }
        mark_remote_reload_started(&request_id);
    }

    let notice = if deferred {
        Some(ServerEvent::ReloadProgress {
            step: "deferred".into(),
            message: "The hosted server is busy. It will reload when idle.".into(),
            success: None,
            output: None,
        })
    } else if !hosted
        && notify_live_clients(swarm_members, ServerEvent::Reloading { new_socket: None }).await
            == 0
    {
        Some(ServerEvent::Reloading { new_socket: None })
    } else {
        None
    };
    if let Some(event) = notice
        && client_event_tx.send(event).is_err()
    {
        crate::logging::debug("Reload requester disconnected before the reload notice");
    }

    let hash = jcode_build_meta::git_hash().to_string();
    let signal_request_id =
        crate::server::send_reload_signal(hash, triggering_session.clone(), prefer_selfdev_binary);

    crate::logging::info(&format!(
        "handle_reload: queued reload signal {signal_request_id} from remote client request {request_id} (triggering_session={triggering_session:?}, prefer_selfdev_binary={prefer_selfdev_binary}, hosted={hosted}, deferred={deferred})"
    ));
    send_event_to_targets([client_event_tx], ServerEvent::Done { id });
}
