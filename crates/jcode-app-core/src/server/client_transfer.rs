// Purpose: Create a fork or a summary handoff from the requested parent session.
// Invariants: Keep the selected parent identity across busy and persisted paths and send a child identity only after successful creation.
// Outbound module/file tree:
// crates/jcode-app-core/src/server/client_transfer.rs
// ├── crates/jcode-app-core/src/agent.rs
// ├── crates/jcode-app-core/src/server/session_transfer_snapshot.rs
// ├── crates/jcode-base/src/compaction.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/session.rs
// ├── crates/jcode-base/src/util.rs
// ├── crates/jcode-protocol/src/lib.rs
// ├── external: std [runtime]
// └── external: tokio [runtime]
// Inbound consuming file tree:
// crates/jcode-app-core/src/server/client_transfer.rs
// ├── crates/jcode-app-core/src/server/client_actions.rs
// ├── crates/jcode-app-core/src/server/client_actions_part_01_tests.rs
// └── crates/jcode-app-core/src/server/client_actions_part_02_tests.rs
use super::*;

pub(in crate::server) async fn handle_split(
    id: u64,
    client_session_id: &str,
    agent: &Arc<Mutex<Agent>>,
    client_event_tx: &mpsc::UnboundedSender<ServerEvent>,
    feedback_role: Option<&str>,
) {
    let started = Instant::now();
    crate::logging::event_info(
        "SESSION_LIFECYCLE",
        vec![
            ("phase", "split_start".to_string()),
            ("request_id", id.to_string()),
            ("session_id", client_session_id.to_string()),
        ],
    );
    // Splitting must remain available during a streaming turn. Never await the
    // Agent lock: busy sessions can still fork their last persisted snapshot.
    let result = {
        let idle_agent = agent.try_lock();
        clone_split_session_with_feedback(
            client_session_id,
            match &idle_agent {
                Ok(agent) => Some(agent.session_for_split()),
                Err(_) => None,
            },
            feedback_role,
        )
    };
    let (new_session_id, new_session_name) = match result {
        Ok(result) => result,
        Err(e) => {
            crate::logging::event_warn(
                "SESSION_LIFECYCLE",
                vec![
                    ("phase", "split_error".to_string()),
                    ("request_id", id.to_string()),
                    ("session_id", client_session_id.to_string()),
                    ("error", crate::util::format_error_chain(&e)),
                    ("elapsed_ms", started.elapsed().as_millis().to_string()),
                ],
            );
            if client_event_tx
                .send(ServerEvent::Error {
                    id,
                    message: format!("Failed to save split session: {e}"),
                    retry_after_secs: None,
                    server_resumes: false,
                })
                .is_err()
            {
                crate::logging::debug("Client disconnected before event delivery");
            }
            return;
        }
    };
    crate::logging::event_info(
        "SESSION_LIFECYCLE",
        vec![
            ("phase", "split_done".to_string()),
            ("request_id", id.to_string()),
            ("session_id", client_session_id.to_string()),
            ("new_session_id", new_session_id.clone()),
            ("elapsed_ms", started.elapsed().as_millis().to_string()),
        ],
    );

    if client_event_tx
        .send(ServerEvent::SplitResponse {
            id,
            new_session_id,
            new_session_name,
        })
        .is_err()
    {
        crate::logging::debug("Client disconnected before event delivery");
    }
}

pub(in crate::server) async fn handle_transfer(
    id: u64,
    client_session_id: &str,
    agent: &Arc<Mutex<Agent>>,
    client_event_tx: &mpsc::UnboundedSender<ServerEvent>,
) {
    let started = Instant::now();
    crate::logging::event_info(
        "SESSION_LIFECYCLE",
        vec![
            ("phase", "transfer_start".to_string()),
            ("request_id", id.to_string()),
            ("session_id", client_session_id.to_string()),
        ],
    );
    let parent = match crate::server::run_blocking_io(|| Session::load(client_session_id)) {
        Ok(session) => session,
        Err(error) => {
            crate::logging::event_warn(
                "SESSION_LIFECYCLE",
                vec![
                    ("phase", "transfer_load_error".to_string()),
                    ("request_id", id.to_string()),
                    ("session_id", client_session_id.to_string()),
                    ("error", crate::util::format_error_chain(&error)),
                    ("elapsed_ms", started.elapsed().as_millis().to_string()),
                ],
            );
            if client_event_tx
                .send(ServerEvent::Error {
                    id,
                    message: format!("Failed to load session for transfer: {error}"),
                    retry_after_secs: None,
                    server_resumes: false,
                })
                .is_err()
            {
                crate::logging::debug("Client disconnected before event delivery");
            }
            return;
        }
    };

    let provider = {
        let agent_guard = agent.lock().await;
        agent_guard.provider_fork()
    };

    let transfer_compaction = match crate::compaction::build_transfer_compaction_state(
        provider,
        transfer_active_messages(&parent),
        parent.compaction.as_deref().cloned(),
    )
    .await
    {
        Ok(compaction) => compaction,
        Err(error) => {
            crate::logging::event_warn(
                "SESSION_LIFECYCLE",
                vec![
                    ("phase", "transfer_compaction_error".to_string()),
                    ("request_id", id.to_string()),
                    ("session_id", client_session_id.to_string()),
                    ("error", crate::util::format_error_chain(&error)),
                    ("elapsed_ms", started.elapsed().as_millis().to_string()),
                ],
            );
            if client_event_tx
                .send(ServerEvent::Error {
                    id,
                    message: format!("Failed to compact session for transfer: {error}"),
                    retry_after_secs: None,
                    server_resumes: false,
                })
                .is_err()
            {
                crate::logging::debug("Client disconnected before event delivery");
            }
            return;
        }
    };

    let (new_session_id, new_session_name) = match create_transfer_child_session(
        client_session_id,
        &parent,
        transfer_compaction.map(Arc::new),
    ) {
        Ok(result) => result,
        Err(error) => {
            crate::logging::event_warn(
                "SESSION_LIFECYCLE",
                vec![
                    ("phase", "transfer_create_error".to_string()),
                    ("request_id", id.to_string()),
                    ("session_id", client_session_id.to_string()),
                    ("error", crate::util::format_error_chain(&error)),
                    ("elapsed_ms", started.elapsed().as_millis().to_string()),
                ],
            );
            if client_event_tx
                .send(ServerEvent::Error {
                    id,
                    message: format!("Failed to create transfer session: {error}"),
                    retry_after_secs: None,
                    server_resumes: false,
                })
                .is_err()
            {
                crate::logging::debug("Client disconnected before event delivery");
            }
            return;
        }
    };
    crate::logging::event_info(
        "SESSION_LIFECYCLE",
        vec![
            ("phase", "transfer_done".to_string()),
            ("request_id", id.to_string()),
            ("session_id", client_session_id.to_string()),
            ("new_session_id", new_session_id.clone()),
            ("elapsed_ms", started.elapsed().as_millis().to_string()),
        ],
    );

    if client_event_tx
        .send(ServerEvent::SplitResponse {
            id,
            new_session_id,
            new_session_name,
        })
        .is_err()
    {
        crate::logging::debug("Client disconnected before event delivery");
    }
}
