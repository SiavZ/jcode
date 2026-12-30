// Purpose: Collect live transcript, tools and provider state and stream the negotiated history snapshot.
// Invariants: Release the agent before slower metadata work and socket writes and bound the model catalog wait to five milliseconds.
// Outbound module/file tree:
// crates/jcode-app-core/src/server/client_state/live_history.rs
// ├── crates/jcode-app-core/src/agent.rs
// ├── crates/jcode-app-core/src/server.rs
// ├── crates/jcode-app-core/src/server/client_state.rs
// ├── crates/jcode-app-core/src/server/client_state/history_window.rs
// ├── crates/jcode-app-core/src/server/client_writer.rs
// ├── crates/jcode-app-core/src/server/history_serving.rs
// ├── crates/jcode-app-core/src/server/history_timing.rs
// ├── crates/jcode-app-core/src/server/session_manager.rs
// ├── crates/jcode-app-core/src/session_accounts.rs
// ├── crates/jcode-base/src/applets.rs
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
// crates/jcode-app-core/src/server/client_state/live_history.rs
// ├── crates/jcode-app-core/src/server/client_state.rs
// ├── crates/jcode-app-core/src/server/client_state/history.rs
// └── crates/jcode-app-core/src/server/client_state_tests/history_snapshot.rs
use super::*;

/// How long the bootstrap History payload may wait on the model-name catalog.
///
/// The catalog is a memo hit most of the time (~5ms), but a cold or
/// invalidated memo rebuilds every provider's routes, which measured p90 667ms
/// and up to 7s on a busy shared server. History gates the client's first
/// real frame (session name, transcript, model facts), while the catalog only
/// feeds the model picker, and the client already requests the full catalog
/// right after History. So History never waits long for it.
const HISTORY_MODEL_CATALOG_BUDGET: Duration = Duration::from_millis(5);

/// Model names for the History payload, bounded by
/// [`HISTORY_MODEL_CATALOG_BUDGET`]. On timeout the build keeps running in the
/// background (warming the shared routes memo for the follow-up
/// `GetModelCatalog`) and History ships without names. Clients treat an empty
/// list as "not loaded yet" and fill it from that follow-up.
async fn available_models_for_history(provider: Arc<dyn Provider>) -> Vec<String> {
    let build = tokio::task::spawn_blocking(move || provider.available_models_display());
    match tokio::time::timeout(HISTORY_MODEL_CATALOG_BUDGET, build).await {
        Ok(Ok(models)) => models,
        Ok(Err(_)) => Vec::new(),
        Err(_) => {
            crate::logging::info(&format!(
                "History model catalog not ready within {}ms; deferring to GetModelCatalog",
                HISTORY_MODEL_CATALOG_BUDGET.as_millis()
            ));
            Vec::new()
        }
    }
}

#[expect(
    clippy::too_many_arguments,
    reason = "history payload assembly includes agent state, sessions, counts, writer, activity, payload mode, and server identity"
)]
pub(super) async fn send_history_with_guard(
    id: u64,
    session_id: &str,
    agent_guard: tokio::sync::MutexGuard<'_, Agent>,
    sessions: &SessionAgents,
    client_count: &Arc<RwLock<usize>>,
    writer: &Arc<Mutex<WriteHalf>>,
    server_name: &str,
    server_icon: &str,
    was_interrupted: Option<bool>,
    activity: Option<SessionActivitySnapshot>,
    payload_mode: HistoryPayloadMode,
    include_model_catalog: bool,
    supports_pdf_panels: bool,
    supports_turn_identity: bool,
    history_base: Option<crate::protocol::HistoryBase>,
) -> Result<()> {
    let mut timing = Timing::new("live_history", Some(id), session_id);
    let history_start = Instant::now();
    let account_labels = crate::session_accounts::account_infos_with_pins(
        agent_guard.provider_handle().as_ref(),
        agent_guard.account_pins(),
    );
    let catalog_provider = include_model_catalog.then(|| agent_guard.provider_handle());
    let (
        messages,
        images,
        is_canary,
        provider_name,
        provider_model,
        subagent_model,
        autoreview_enabled,
        autojudge_enabled,
        available_model_routes,
        skills,
        tool_names,
        upstream_provider,
        resolved_credential,
        connection_type,
        status_detail,
        reasoning_effort,
        service_tier,
        compaction_mode,
        token_usage_totals,
        history_snapshot_ms,
        image_render_ms,
        tool_names_ms,
        model_routes_ms,
        skills_ms,
        provider_meta_ms,
        compaction_mode_ms,
    ) = {
        let provider = agent_guard.provider_handle();

        let history_snapshot_start = Instant::now();
        let (messages, images) = agent_guard.get_history_and_rendered_images();
        let history_snapshot_ms = history_snapshot_start.elapsed().as_millis();
        let image_render_ms = 0;

        let tool_names_start = Instant::now();
        // Only the `mcp__*` names are consumed below (the header's `mcp:`
        // inventory); avoid materializing every tool definition.
        let tool_names = agent_guard.visible_mcp_tool_names().await;
        let tool_names_ms = tool_names_start.elapsed().as_millis();

        // Model-route expansion can be relatively expensive (provider/account routing,
        // endpoint cache reads, etc.). The TUI already supports later
        // AvailableModelsUpdated events, so keep the initial History payload fast and
        // let the background refresh populate detailed routes asynchronously.
        let available_model_routes = Vec::new();
        let model_routes_ms = 0;

        let skills_start = Instant::now();
        let skills = agent_guard.available_skill_names();
        let skills_ms = skills_start.elapsed().as_millis();

        let provider_meta_start = Instant::now();
        let reasoning_effort = provider.reasoning_effort();
        let service_tier = provider.service_tier();
        let provider_meta_ms = provider_meta_start.elapsed().as_millis();

        let compaction_mode_start = Instant::now();
        let compaction_mode = agent_guard.compaction_mode().await;
        let compaction_mode_ms = compaction_mode_start.elapsed().as_millis();

        (
            messages,
            images,
            agent_guard.is_canary(),
            agent_guard.provider_name(),
            agent_guard.provider_model(),
            agent_guard.subagent_model(),
            agent_guard.autoreview_enabled(),
            agent_guard.autojudge_enabled(),
            available_model_routes,
            skills,
            tool_names,
            agent_guard.last_upstream_provider(),
            agent_guard.active_resolved_credential(),
            agent_guard.last_connection_type(),
            agent_guard.last_status_detail(),
            reasoning_effort,
            service_tier,
            compaction_mode,
            agent_guard.token_usage_totals(),
            history_snapshot_ms,
            image_render_ms,
            tool_names_ms,
            model_routes_ms,
            skills_ms,
            provider_meta_ms,
            compaction_mode_ms,
        )
    };

    let available_service_tiers = Some(
        agent_guard
            .provider_handle()
            .available_service_tiers()
            .into_iter()
            .map(str::to_string)
            .collect(),
    );
    let provider_oauth_email = provider_oauth_email(agent_guard.provider_handle().as_ref());
    let provider_oauth_account_label = agent_guard.provider_handle().serving_oauth_account_label();
    let inferred_interrupted = was_interrupted
        .is_none()
        .then(|| session_interrupted_by_reload(agent_guard.session_for_history()));

    // Only snapshot preparation needs the agent. Never hold it across session
    // metadata locks or socket backpressure.
    drop(agent_guard);

    // The model-name catalog is fetched after the agent is released: on a
    // cold memo it can take far longer than the rest of the snapshot, and it
    // must neither block a racing turn nor (beyond a short budget) the client's
    // first real frame.
    let (available_models, available_models_ms) = match catalog_provider {
        Some(provider) => {
            let start = Instant::now();
            let models = available_models_for_history(provider).await;
            (models, start.elapsed().as_millis())
        }
        None => (Vec::new(), 0),
    };

    let side_panel_start = Instant::now();
    let side_panel = crate::server::client_writer::side_panel_for_client(
        crate::side_panel::snapshot_for_session(session_id).unwrap_or_else(|error| {
            crate::logging::debug(&format!(
                "Could not load side panel for {session_id}: {error}"
            ));
            Default::default()
        }),
        supports_pdf_panels,
    );
    let side_panel_ms = side_panel_start.elapsed().as_millis();

    let mut mcp_map: BTreeMap<String, usize> = BTreeMap::new();
    for name in &tool_names {
        if let Some(rest) = name.strip_prefix("mcp__")
            && let Some((server, _tool)) = rest.split_once("__")
        {
            *mcp_map.entry(server.to_string()).or_default() += 1;
        }
    }
    let mcp_servers: Vec<String> = mcp_map
        .into_iter()
        .map(|(name, count)| format!("{name}:{count}"))
        .collect();

    let (all_sessions, current_client_count) = {
        let sessions_snapshot_start = Instant::now();
        let sessions_guard = sessions.read().await;
        let all: Vec<String> = sessions_guard.keys().cloned().collect();
        let count = *client_count.read().await;
        let sessions_snapshot_ms = sessions_snapshot_start.elapsed().as_millis();
        crate::logging::info(&format!(
            "[TIMING] send_history prep: session={}, mode={:?}, messages={}, images={}, mcp_servers={}, history={}ms, images={}ms, tool_names={}ms, models={}ms, routes={}ms, skills={}ms, provider_meta={}ms, compaction={}ms, side_panel={}ms, sessions={}ms, total={}ms",
            session_id,
            payload_mode,
            messages.len(),
            images.len(),
            mcp_servers.len(),
            history_snapshot_ms,
            image_render_ms,
            tool_names_ms,
            available_models_ms,
            model_routes_ms,
            skills_ms,
            provider_meta_ms,
            compaction_mode_ms,
            side_panel_ms,
            sessions_snapshot_ms,
            history_start.elapsed().as_millis(),
        ));
        (all, count)
    };

    let build_start = Instant::now();
    let (agent_model_overrides, server_has_update, reload_recovery, applets, build_parts) =
        crate::server::run_blocking_io(|| {
            let t = Instant::now();
            let overrides = crate::session::Session::read_agent_model_overrides(session_id);
            let overrides_ms = t.elapsed().as_millis();
            let t = Instant::now();
            let has_update = advertise_reload();
            let update_ms = t.elapsed().as_millis();
            let t = Instant::now();
            let recovery =
                history_reload_recovery_snapshot_with(session_id, was_interrupted, || {
                    inferred_interrupted.unwrap_or(false)
                });
            let recovery_ms = t.elapsed().as_millis();
            let t = Instant::now();
            let applets =
                crate::applets::snapshot_for_session(session_id).unwrap_or_else(|error| {
                    crate::logging::debug(&format!(
                        "Could not load applets for {session_id}: {error}"
                    ));
                    Default::default()
                });
            let applets_ms = t.elapsed().as_millis();
            (
                overrides,
                has_update,
                recovery,
                applets,
                format!(
                    "overrides={overrides_ms}ms, update_check={update_ms}ms, recovery={recovery_ms}ms, applets={applets_ms}ms"
                ),
            )
        });
    let (messages, messages_base_count) = apply_history_base(messages, history_base);
    let (messages, images) =
        apply_recent_history_base(messages, images, history_base, messages_base_count);
    let (images, images_unchanged) = apply_history_images_base(
        images,
        history_base.filter(|_| messages_base_count.is_some()),
    );
    let history_event = ServerEvent::History {
        id,
        session_id: session_id.to_string(),
        messages,
        messages_base_count,
        images_unchanged,
        images,
        provider_name: Some(provider_name),
        provider_model: Some(provider_model),
        subagent_model,
        gateway_route: None,
        agent_model_overrides,
        account_labels,
        autoreview_enabled,
        autojudge_enabled,
        available_models,
        available_model_routes,
        available_service_tiers,
        mcp_servers,
        skills,
        total_tokens: optional_total_tokens(token_usage_totals),
        token_usage_totals: optional_token_usage_totals(token_usage_totals),
        all_sessions,
        client_count: Some(current_client_count),
        is_canary: Some(is_canary),
        server_version: Some(jcode_build_meta::version().to_string()),
        server_name: Some(server_name.to_string()),
        server_icon: Some(server_icon.to_string()),
        server_has_update: Some(server_has_update),
        was_interrupted,
        reload_recovery,
        connection_type,
        status_detail,
        upstream_provider,
        resolved_credential,
        provider_oauth_email,
        provider_oauth_account_label,
        reasoning_effort,
        service_tier,
        compaction_mode,
        activity,
        side_panel,
        applets,
    };
    let build_ms = build_start.elapsed().as_millis();
    timing.stage("encode");
    let encode_start = Instant::now();
    let json = encode_event(&history_event);
    // Free the structured event as soon as the wire bytes exist so only ~1x
    // the payload stays resident across the awaited socket write.
    drop(history_event);
    let json_len = json.len();
    let encode_ms = encode_start.elapsed().as_millis();
    timing.stage("writer_lock");
    let writer_lock_start = Instant::now();
    let mut writer_guard = writer.lock().await;
    let writer_lock_ms = writer_lock_start.elapsed().as_millis();
    timing.stage("write");
    let write_start = Instant::now();
    let result = write_history_snapshot(
        &mut writer_guard,
        &json,
        sessions,
        session_id,
        supports_turn_identity,
    )
    .await;
    timing.result(&result);
    drop(writer_guard);
    // Release the serialized payload before any further work (logging below
    // only needs the captured length).
    drop(json);
    let write_ms = write_start.elapsed().as_millis();

    crate::logging::info(&format!(
        "[TIMING] send_history write: session={}, bytes={}, build={}ms ({}), encode={}ms, writer_lock={}ms, write={}ms, total={}ms",
        session_id,
        json_len,
        build_ms,
        build_parts,
        encode_ms,
        writer_lock_ms,
        write_ms,
        history_start.elapsed().as_millis(),
    ));

    result.map_err(Into::into)
}
