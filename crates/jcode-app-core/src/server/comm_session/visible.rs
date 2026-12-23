// Purpose: Persist launch settings and startup input, open a terminal and register the visible worker.
// Invariants: Save the prepared session before launch and remove its temporary state if the terminal fails to start.
// Outbound module/file tree:
// crates/jcode-app-core/src/server/comm_session/visible.rs
// ├── crates/jcode-app-core/src/server/spawn_policy.rs
// ├── crates/jcode-app-core/src/server/state.rs
// ├── crates/jcode-app-core/src/server/swarm.rs
// ├── crates/jcode-app-core/src/server/swarm_event_history.rs
// ├── crates/jcode-app-core/src/session_accounts.rs
// ├── crates/jcode-app-core/src/session_env.rs
// ├── crates/jcode-app-core/src/session_launch.rs
// ├── crates/jcode-base/src/client_input.rs
// ├── crates/jcode-base/src/id.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/session/creation.rs
// ├── crates/jcode-base/src/session/persistence/save.rs
// ├── crates/jcode-base/src/session/record.rs
// ├── crates/jcode-base/src/session/storage_paths.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-build-support/src/launcher.rs
// ├── crates/jcode-protocol/src/swarm_status.rs
// ├── external: anyhow [runtime]
// ├── external: std [runtime]
// └── external: tokio [runtime]
// Inbound consuming file tree:
// crates/jcode-app-core/src/server/comm_session/visible.rs
// ├── crates/jcode-app-core/src/server/comm_session.rs
// ├── crates/jcode-app-core/src/server/comm_session/spawn.rs
// ├── crates/jcode-app-core/src/server/comm_session_tests.rs
// ├── crates/jcode-app-core/src/server/comm_session_tests/selection.rs
// └── crates/jcode-app-core/src/server/comm_session_tests/visible.rs
use super::*;

fn create_visible_spawn_session(
    working_dir: Option<&str>,
    selection: &SwarmSpawnSelection,
    provider_key_override: Option<&str>,
    effort_override: Option<&str>,
    accounts: &crate::session_accounts::AccountInheritance,
    selfdev_requested: bool,
) -> anyhow::Result<(String, PathBuf)> {
    let cwd = working_dir
        .map(PathBuf::from)
        .unwrap_or_else(|| std::env::current_dir().unwrap_or_else(|_| PathBuf::from(".")));

    let mut session = Session::create(None, None);
    session.working_dir = Some(cwd.display().to_string());
    let mut selection = selection.clone();
    selection.provider_key = provider_key_override.map(str::to_string);
    selection.route_api_method = selection
        .route_api_method
        .as_deref()
        .map(str::trim)
        .filter(|route| !route.is_empty())
        .map(str::to_string);
    selection.apply_to(&mut session);
    if let Some(effort) = effort_override.map(str::trim).filter(|e| !e.is_empty()) {
        // Persisted effort is restored (and validated against the resolved
        // provider/model) by `restore_reasoning_effort_from_session` when the
        // headed client attaches to this session.
        session.reasoning_effort = Some(effort.to_string());
    }
    // Restored by `restore_account_pins_from_session` when the headed client
    // attaches, like the model and effort above.
    accounts.apply_to_session(&mut session);
    if selfdev_requested {
        session.set_canary("self-dev");
    }
    // The headed client attaches in a separate process and must find the
    // prepared model/provider/effort on disk, so bypass the untouched-session
    // save gate from 783c979a0.
    session.save_prepared()?;

    Ok((session.id.clone(), cwd))
}

/// Launch a headed window for `session_id`, exporting the given spawn context
/// (`JCODE_SPAWN_KIND`, swarm/coordinator ids, ...) to spawn hooks and
/// spawned terminals so external programs can reroute the window.
pub(super) fn spawn_visible_session_window_with_context(
    session_id: &str,
    cwd: &std::path::Path,
    selfdev_requested: bool,
    provider_key: Option<&str>,
    context: &crate::session_launch::SessionSpawnContext,
) -> anyhow::Result<bool> {
    let exe = crate::build::client_update_candidate(selfdev_requested)
        .map(|(path, _label)| path)
        .unwrap_or_else(|| std::env::current_exe().unwrap_or_else(|_| PathBuf::from("jcode")));
    if selfdev_requested {
        crate::session_launch::spawn_selfdev_in_new_terminal_with_context(
            &exe,
            session_id,
            cwd,
            provider_key,
            context,
        )
    } else {
        crate::session_launch::spawn_resume_in_new_terminal_with_context(
            &exe,
            session_id,
            cwd,
            provider_key,
            context,
        )
    }
}

pub(super) fn persist_headed_startup_message(session_id: &str, message: &str) {
    crate::logging::info(&format!(
        "Headed spawn: persisting startup submission for {session_id} (chars={}) to client-input handoff file",
        message.chars().count(),
    ));
    crate::client_input::save_startup_submission_for_session(
        session_id,
        message.to_string(),
        Vec::new(),
    );
}

fn clear_headed_startup_message(session_id: &str) {
    if let Ok(jcode_dir) = crate::storage::jcode_dir() {
        let path = jcode_dir.join(format!("client-input-{}", session_id));
        if let Err(error) = std::fs::remove_file(&path)
            && error.kind() != std::io::ErrorKind::NotFound
        {
            crate::logging::warn(&format!(
                "Unable to remove prepared spawn file {}: {error}",
                path.display()
            ));
        }
    }
}

fn cleanup_prepared_visible_spawn_session(session_id: &str) {
    crate::session_env::remove_session_env(session_id);
    clear_headed_startup_message(session_id);
    if let Ok(path) = crate::session::session_path(session_id)
        && let Err(error) = std::fs::remove_file(&path)
        && error.kind() != std::io::ErrorKind::NotFound
    {
        crate::logging::warn(&format!(
            "Failed to clean prepared session file {}: {error}",
            path.display()
        ));
    }
    if let Ok(path) = crate::session::session_journal_path(session_id)
        && let Err(error) = std::fs::remove_file(&path)
        && error.kind() != std::io::ErrorKind::NotFound
    {
        crate::logging::warn(&format!(
            "Failed to clean prepared session file {}: {error}",
            path.display()
        ));
    }
}

pub(super) fn prepare_visible_spawn_session<F>(
    working_dir: Option<&str>,
    selection: &SwarmSpawnSelection,
    effort_override: Option<&str>,
    accounts: &crate::session_accounts::AccountInheritance,
    selfdev_requested: bool,
    startup_message: Option<&str>,
    launch_visible: F,
) -> anyhow::Result<(String, bool)>
where
    F: FnOnce(&str, &std::path::Path, bool, Option<&str>) -> anyhow::Result<bool>,
{
    let provider_key = provider_key_for_spawn_model(
        selection.model.as_deref(),
        selection.provider_key.as_deref(),
    );
    let (new_session_id, cwd) = create_visible_spawn_session(
        working_dir,
        selection,
        provider_key.as_deref(),
        effort_override,
        accounts,
        selfdev_requested,
    )?;

    if let Some(message) = startup_message {
        persist_headed_startup_message(&new_session_id, message);
    }

    match launch_visible(
        &new_session_id,
        &cwd,
        selfdev_requested,
        provider_key.as_deref(),
    ) {
        Ok(launched) => {
            if !launched {
                cleanup_prepared_visible_spawn_session(&new_session_id);
            }
            Ok((new_session_id, launched))
        }
        Err(error) => {
            cleanup_prepared_visible_spawn_session(&new_session_id);
            Err(error)
        }
    }
}

#[expect(
    clippy::too_many_arguments,
    reason = "visible spawn registration updates swarm state, event history, and UI delivery metadata together"
)]
pub(super) async fn register_visible_spawned_member(
    session_id: &str,
    swarm_id: &str,
    working_dir: Option<&str>,
    has_startup_message: bool,
    report_back_to_session_id: Option<&str>,
    swarm_members: &Arc<RwLock<HashMap<String, SwarmMember>>>,
    swarms_by_id: &Arc<RwLock<HashMap<String, HashSet<String>>>>,
    event_history: &Arc<RwLock<std::collections::VecDeque<SwarmEvent>>>,
    event_counter: &Arc<std::sync::atomic::AtomicU64>,
    swarm_event_tx: &broadcast::Sender<SwarmEvent>,
) {
    let (event_tx, _event_rx) = mpsc::unbounded_channel();
    let now = Instant::now();
    let friendly_name = crate::id::extract_session_name(session_id)
        .map(|name| name.to_string())
        .unwrap_or_else(|| session_id.to_string());
    let (status, detail) = if has_startup_message {
        ("running".to_string(), Some("startup queued".to_string()))
    } else {
        ("spawned".to_string(), Some("launching client".to_string()))
    };

    {
        let mut members = swarm_members.write().await;
        members.insert(
            session_id.to_string(),
            SwarmMember {
                session_id: session_id.to_string(),
                event_tx,
                event_txs: HashMap::new(),
                working_dir: working_dir.map(PathBuf::from),
                swarm_id: Some(swarm_id.to_string()),
                swarm_enabled: true,
                status,
                detail,
                task_label: None,
                friendly_name: Some(friendly_name),
                report_back_to_session_id: report_back_to_session_id.map(str::to_string),
                latest_completion_report: None,
                role: "agent".to_string(),
                joined_at: now,
                last_status_change: now,
                is_headless: false,
                output_tail: None,
                todo_progress: None,
                todo_items: Vec::new(),
                runtime: crate::protocol::SwarmMemberRuntime::default(),
            },
        );
    }

    {
        let mut swarms = swarms_by_id.write().await;
        swarms
            .entry(swarm_id.to_string())
            .or_insert_with(HashSet::new)
            .insert(session_id.to_string());
    }

    record_swarm_event_for_session(
        session_id,
        SwarmEventType::MemberChange {
            action: "joined".to_string(),
        },
        swarm_members,
        event_history,
        event_counter,
        swarm_event_tx,
    )
    .await;
    broadcast_swarm_status(swarm_id, swarm_members, swarms_by_id).await;
}
