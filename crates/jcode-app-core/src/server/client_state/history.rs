// Purpose: Choose a live snapshot without waiting or render persisted history while the agent is busy.
// Invariants: Keep the successful try-lock through snapshot capture and respect negotiated history, panel and turn identity capabilities.
// Outbound module/file tree:
// crates/jcode-app-core/src/server/client_state/history.rs
// ├── crates/jcode-app-core/src/agent.rs
// ├── crates/jcode-app-core/src/server.rs
// ├── crates/jcode-app-core/src/server/client_state.rs
// ├── crates/jcode-app-core/src/server/client_state/history_window.rs
// ├── crates/jcode-app-core/src/server/client_state/live_history.rs
// ├── crates/jcode-app-core/src/server/client_writer.rs
// ├── crates/jcode-app-core/src/server/debug/clients.rs
// ├── crates/jcode-app-core/src/server/history_provider_label.rs
// ├── crates/jcode-app-core/src/server/history_serving.rs
// ├── crates/jcode-app-core/src/server/history_timing.rs
// ├── crates/jcode-app-core/src/server/model_refresh.rs
// ├── crates/jcode-app-core/src/server/session_manager.rs
// ├── crates/jcode-app-core/src/session_accounts.rs
// ├── crates/jcode-base/src/applets.rs
// ├── crates/jcode-base/src/config.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/provider/mod.rs
// ├── crates/jcode-base/src/session.rs
// ├── crates/jcode-base/src/side_panel.rs
// ├── crates/jcode-base/src/transport/mod.rs
// ├── crates/jcode-build-meta/src/lib.rs
// ├── crates/jcode-protocol/src/lib.rs
// ├── external: anyhow [runtime]
// ├── external: std [runtime]
// └── external: tokio [runtime]
// Inbound consuming file tree:
// crates/jcode-app-core/src/server/client_state/history.rs
// ├── crates/jcode-app-core/src/server/client_session/restore.rs
// ├── crates/jcode-app-core/src/server/client_session/resume.rs
// ├── crates/jcode-app-core/src/server/client_state.rs
// ├── crates/jcode-app-core/src/server/client_state_tests.rs
// ├── crates/jcode-app-core/src/server/client_state_tests/history_delta.rs
// └── crates/jcode-app-core/src/server/client_state_tests/history_snapshot.rs
use super::*;

#[expect(
    clippy::too_many_arguments,
    reason = "history fetch needs session state, client activity, provider handle, and server identity metadata"
)]
pub(in crate::server) async fn handle_get_history(
    id: u64,
    client_session_id: &str,
    client_is_processing: bool,
    agent: &Arc<Mutex<Agent>>,
    provider: &Arc<dyn Provider>,
    sessions: &SessionAgents,
    client_connections: &Arc<RwLock<HashMap<String, ClientConnectionInfo>>>,
    client_count: &Arc<RwLock<usize>>,
    writer: &Arc<Mutex<WriteHalf>>,
    server_name: &str,
    server_icon: &str,
    was_interrupted: Option<bool>,
    supports_pdf_panels: bool,
    supports_turn_identity: bool,
    history_base: Option<crate::protocol::HistoryBase>,
) -> Result<()> {
    let mut timing = Timing::new("history", Some(id), client_session_id);
    let history_start = Instant::now();
    let activity =
        session_activity_snapshot(client_connections, client_session_id, client_is_processing)
            .await;

    // Keep ownership from the nonblocking decision through snapshot preparation.
    // A probe followed by send_history would release and re-acquire this mutex,
    // allowing a new turn to make GetHistory wait for the entire turn.
    let Ok(agent_guard) = agent.try_lock() else {
        crate::logging::info(&format!(
            "handle_get_history: session {} busy, falling back to persisted remote-startup snapshot",
            client_session_id
        ));
        timing.stage("persisted");
        let result = send_history_from_persisted_session(
            id,
            client_session_id,
            provider,
            sessions,
            client_count,
            writer,
            server_name,
            server_icon,
            was_interrupted,
            activity,
            supports_pdf_panels,
            supports_turn_identity,
            history_base,
        )
        .await;
        timing.result(&result);
        result?;
        crate::logging::info(&format!(
            "[TIMING] handle_get_history: session={}, persisted_fallback total={}ms",
            client_session_id,
            history_start.elapsed().as_millis(),
        ));
        return Ok(());
    };

    timing.stage("live");
    let result = send_history_with_guard(
        id,
        client_session_id,
        agent_guard,
        sessions,
        client_count,
        writer,
        server_name,
        server_icon,
        was_interrupted,
        activity,
        HistoryPayloadMode::Full,
        true,
        supports_pdf_panels,
        supports_turn_identity,
        history_base,
    )
    .await;
    timing.result(&result);
    result?;
    let send_history_ms = history_start.elapsed().as_millis();

    let prefetch_start = Instant::now();
    spawn_model_prefetch_update(Arc::clone(provider), Arc::clone(agent));
    crate::logging::info(&format!(
        "[TIMING] handle_get_history: session={}, send_history={}ms, prefetch_spawn={}ms, total={}ms",
        client_session_id,
        send_history_ms,
        prefetch_start.elapsed().as_millis(),
        history_start.elapsed().as_millis(),
    ));
    Ok(())
}

#[expect(
    clippy::too_many_arguments,
    reason = "persisted history fallback still needs session/client/server metadata for a usable bootstrap payload"
)]
async fn send_history_from_persisted_session(
    id: u64,
    session_id: &str,
    provider: &Arc<dyn Provider>,
    sessions: &SessionAgents,
    client_count: &Arc<RwLock<usize>>,
    writer: &Arc<Mutex<WriteHalf>>,
    server_name: &str,
    server_icon: &str,
    was_interrupted: Option<bool>,
    activity: Option<SessionActivitySnapshot>,
    supports_pdf_panels: bool,
    supports_turn_identity: bool,
    history_base: Option<crate::protocol::HistoryBase>,
) -> Result<()> {
    let mut timing = Timing::new("persisted_history", Some(id), session_id);
    let loaded = crate::server::run_blocking_io(|| {
        crate::session::Session::load_for_remote_startup(session_id)
            .or_else(|_| crate::session::Session::load_startup_stub(session_id))
    });
    let session = match loaded {
        Ok(session) => session,
        Err(error)
            if error
                .downcast_ref::<std::io::Error>()
                .is_some_and(|error| error.kind() == std::io::ErrorKind::NotFound)
                && sessions.read().await.contains_key(session_id) =>
        {
            // Fresh sessions intentionally have no transcript on disk until
            // their first visible message. Metadata prefetch (or another
            // history request) can still briefly own their agent mutex. An
            // empty persisted view is valid here and must not disconnect the
            // client or wait behind a turn. Provider metadata is filled below.
            // Do not save this synthetic snapshot or mask other I/O errors.
            Session::create_with_id(session_id.to_string(), None, None)
        }
        Err(error) => {
            timing.result(&Err::<(), _>(()));
            return Err(error);
        }
    };
    timing.stage("render");
    let token_usage_totals = session.token_usage_totals();
    let (rendered_messages, images) = crate::session::render_messages_and_images(&session);
    // Extract the small metadata fields we need, then drop the full Session
    // (including its message transcript) before building and serializing the
    // large History event, so we do not hold Session + rendered payload +
    // serialized wire bytes simultaneously.
    let provider = busy_provider(session_id, provider);
    let provider_name = history_provider_name(&session, provider.as_ref());
    let provider_model = Some(snapshot_model(provider.as_ref(), session.model.clone()));
    let subagent_model = session.subagent_model.clone();
    let autoreview_enabled = session.autoreview_enabled;
    let autojudge_enabled = session.autojudge_enabled;
    let is_canary = session.is_canary;
    let reasoning_effort = session
        .reasoning_effort
        .clone()
        .or_else(|| provider.reasoning_effort());
    let account_labels = crate::session_accounts::account_infos_from_pins(
        &session.account_pins,
        &session.account_failover_home,
    );
    let agent_model_overrides = session.agent_model_overrides.clone();
    let inferred_interrupted = was_interrupted
        .is_none()
        .then(|| session_interrupted_by_reload(&session));
    drop(session);

    let messages: Vec<HistoryMessage> = rendered_messages
        .into_iter()
        .map(rendered_to_history_message)
        .collect();
    let (messages, messages_base_count) = apply_history_base(messages, history_base);
    let (messages, images) =
        apply_recent_history_base(messages, images, history_base, messages_base_count);
    let (images, images_unchanged) = apply_history_images_base(
        images,
        history_base.filter(|_| messages_base_count.is_some()),
    );
    let side_panel = crate::server::client_writer::side_panel_for_client(
        crate::side_panel::snapshot_for_session(session_id).unwrap_or_else(|error| {
            crate::logging::debug(&format!(
                "Could not load side panel for {session_id}: {error}"
            ));
            Default::default()
        }),
        supports_pdf_panels,
    );

    let (all_sessions, current_client_count) = {
        let sessions_guard = sessions.read().await;
        let mut all: Vec<String> = sessions_guard.keys().cloned().collect();
        all.sort();
        let count = *client_count.read().await;
        (all, count)
    };

    let history_event = ServerEvent::History {
        id,
        session_id: session_id.to_string(),
        messages,
        messages_base_count,
        images_unchanged,
        images,
        provider_name,
        provider_model,
        subagent_model,
        gateway_route: None,
        agent_model_overrides,
        autoreview_enabled,
        autojudge_enabled,
        available_models: Vec::new(),
        available_model_routes: Vec::new(),
        available_service_tiers: Some(
            provider
                .available_service_tiers()
                .into_iter()
                .map(str::to_string)
                .collect(),
        ),
        mcp_servers: Vec::new(),
        skills: Vec::new(),
        total_tokens: optional_total_tokens(token_usage_totals),
        token_usage_totals: optional_token_usage_totals(token_usage_totals),
        all_sessions,
        client_count: Some(current_client_count),
        is_canary: Some(is_canary),
        server_version: Some(jcode_build_meta::version().to_string()),
        server_name: Some(server_name.to_string()),
        server_icon: Some(server_icon.to_string()),
        server_has_update: Some(advertise_reload()),
        was_interrupted,
        reload_recovery: history_reload_recovery_snapshot_with(session_id, was_interrupted, || {
            inferred_interrupted.unwrap_or(false)
        }),
        connection_type: None,
        status_detail: None,
        upstream_provider: None,
        resolved_credential: provider.active_resolved_credential(),
        provider_oauth_email: provider_oauth_email(provider.as_ref()),
        provider_oauth_account_label: provider.serving_oauth_account_label(),
        reasoning_effort,
        // The transcript is persisted, but the tier is live provider state and
        // can be read without waiting for the busy agent's mutex.
        service_tier: provider.service_tier(),
        account_labels,
        compaction_mode: crate::config::config().compaction.mode.clone(),
        activity,
        side_panel,
        applets: crate::applets::snapshot_for_session(session_id).unwrap_or_else(|error| {
            crate::logging::debug(&format!("Could not load applets for {session_id}: {error}"));
            Default::default()
        }),
    };

    timing.stage("encode");
    let json = encode_event(&history_event);
    timing.stage("writer_lock");
    let mut writer_guard = writer.lock().await;
    timing.stage("write");
    let result = write_history_snapshot(
        &mut writer_guard,
        &json,
        sessions,
        session_id,
        supports_turn_identity,
    )
    .await;
    timing.result(&result);
    result.map_err(Into::into)
}
