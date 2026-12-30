// Purpose: Build the picker payload from cached live routes or a busy session's effective provider and saved pins.
// Invariants: Prefer the attached agent's credential state and send a request-scoped error when catalog construction fails.
// Outbound module/file tree:
// crates/jcode-app-core/src/server/client_state/catalog.rs
// ├── crates/jcode-app-core/src/agent.rs
// ├── crates/jcode-app-core/src/server/available_models_cache.rs
// ├── crates/jcode-app-core/src/server/client_state.rs
// ├── crates/jcode-app-core/src/server/client_writer.rs
// ├── crates/jcode-app-core/src/server/history_serving.rs
// ├── crates/jcode-app-core/src/session_accounts.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/model_usage.rs
// ├── crates/jcode-base/src/provider/mod.rs
// ├── crates/jcode-base/src/session.rs
// ├── crates/jcode-base/src/transport/mod.rs
// ├── crates/jcode-protocol/src/lib.rs
// ├── external: anyhow [runtime]
// ├── external: std [runtime]
// └── external: tokio [runtime]
// Inbound consuming file tree:
// crates/jcode-app-core/src/server/client_state/catalog.rs
// ├── crates/jcode-app-core/src/server/client_state.rs
// ├── crates/jcode-app-core/src/server/client_state_tests/account_pins.rs
// ├── crates/jcode-app-core/src/server/client_state_tests/discovery.rs
// └── crates/jcode-app-core/src/server/client_state_tests/model_catalog.rs
use super::*;

fn saved_gateway_route(session: &Session) -> Option<crate::provider::RouteSelection> {
    let binding = session.gateway_binding.as_deref()?;
    let key = session.provider_key.as_deref()?;
    let profile = key.strip_prefix("openai-compatible:").unwrap_or(key);
    let config = crate::config::config();
    let configured =
        crate::provider_catalog::configured_gateway_binding(config.providers.get(profile)?)?;
    if configured != binding
        || session.route_api_method.as_deref().is_some_and(|method| {
            method != key && method.strip_prefix("openai-compatible:") != Some(profile)
        })
    {
        return None;
    }
    Some(crate::server::provider_control::named_gateway_route(
        profile.to_owned(),
        session.model.clone()?,
    ))
}

async fn build_model_catalog(
    id: u64,
    session_id: &str,
    agent: &Arc<Mutex<Agent>>,
    provider: &Arc<dyn Provider>,
) -> Result<(ServerEvent, &'static str, u128)> {
    let build_started = Instant::now();
    let live = crate::server::available_models_cache::try_for_agent(agent, |agent_guard| {
        let provider = agent_guard.provider_handle();
        (
            crate::server::provider_control::gateway_route(provider.as_ref()),
            agent_guard.active_resolved_credential(),
            provider.service_tier(),
            Some(
                provider
                    .available_service_tiers()
                    .into_iter()
                    .map(str::to_string)
                    .collect(),
            ),
            provider.reasoning_effort(),
            provider_oauth_email(provider.as_ref()),
            provider.serving_oauth_account_label(),
            crate::session_accounts::account_infos_with_pins(
                provider.as_ref(),
                agent_guard.account_pins(),
            ),
        )
    })
    .await?;
    let (
        provider_name,
        provider_model,
        available_models,
        available_model_routes,
        gateway_route,
        resolved_credential,
        service_tier,
        available_service_tiers,
        reasoning_effort,
        account_labels,
        source,
        provider_oauth_email,
        provider_oauth_account_label,
    ) = {
        match live {
            Some((
                catalog,
                (
                    gateway_route,
                    credential,
                    tier,
                    tiers,
                    effort,
                    email,
                    account_label,
                    account_labels,
                ),
            )) => {
                let catalog = catalog.snapshot();
                (
                    catalog.provider_name,
                    catalog.provider_model,
                    catalog.available_models,
                    catalog.model_routes,
                    gateway_route,
                    credential,
                    tier,
                    tiers,
                    effort,
                    account_labels,
                    "live",
                    email,
                    account_label,
                )
            }
            None => {
                crate::logging::warn(&format!(
                    "handle_get_model_catalog: session {} busy, using provider/persisted fallback",
                    session_id
                ));
                let session_id = session_id.to_string();
                let agent = Arc::clone(agent);
                let provider = busy_provider(&session_id, provider);
                tokio::task::spawn_blocking(move || {
                    // Startup can still hold the lock before the connection's
                    // provider has switched. Read model and binding together,
                    // including journaled changes, without loading the transcript.
                    let saved = Session::load_startup_stub(&session_id)
                        .inspect_err(|error| {
                            crate::logging::debug(&format!(
                                "No saved catalog metadata for {session_id}: {error}"
                            ));
                        })
                        .ok();
                    let gateway_route = saved.as_ref().and_then(saved_gateway_route);
                    let (persisted_model, mut pins, mut homes) = saved
                        .map(|session| {
                            (
                                session.model,
                                session.account_pins,
                                session.account_failover_home,
                            )
                        })
                        .unwrap_or_default();
                    // The connection's `provider` belongs to its FIRST agent. After a
                    // live attach `agent` is another connection's agent with its own
                    // provider, so read that one. Fall back to `busy_provider` (the
                    // session's serverless provider, else the connection's handle)
                    // only for an agent that was never registered.
                    let provider = &agent_provider(&agent).unwrap_or_else(|| Arc::clone(&provider));
                    let mut model_routes = provider.model_routes();
                    crate::model_usage::enrich_routes(&mut model_routes);
                    (
                        // Same field the non-busy path builds: it must name the
                        // profile, not the multiplexing slot (#1286). This fallback
                        // is exactly the lock-contention case a client cannot
                        // correct, so `provider.name()` here reached the header and
                        // the spend ledger as `OpenRouter`.
                        Some(provider.display_name()),
                        Some(snapshot_model(provider.as_ref(), persisted_model)),
                        provider.available_models_display(),
                        model_routes,
                        gateway_route,
                        provider.active_resolved_credential(),
                        provider.service_tier(),
                        Some(
                            provider
                                .available_service_tiers()
                                .into_iter()
                                .map(str::to_owned)
                                .collect(),
                        ),
                        provider.reasoning_effort(),
                        // A brand-new session may not be on disk yet. Its pins are
                        // then empty, but stored accounts still apply. An empty list
                        // here would erase the window's account badge (#1613 flake).
                        // `provider` is the reported agent's own streaming handle
                        // (see above), so its live pins win: a window pinned with
                        // `--account` before its first save has none on disk.
                        {
                            for kind in crate::provider::AccountProviderKind::ALL {
                                if let Some(pin) = provider.account_pin(kind) {
                                    pins.insert(kind.key().to_string(), pin);
                                }
                                if let Some(home) = provider.account_failover_home(kind) {
                                    homes.insert(kind.key().to_string(), home);
                                }
                            }
                            crate::session_accounts::account_infos_from_pins(&pins, &homes)
                        },
                        "fallback",
                        provider_oauth_email(provider.as_ref()),
                        provider.serving_oauth_account_label(),
                    )
                })
                .await?
            }
        }
    };
    let build_ms = build_started.elapsed().as_millis();

    let event = ServerEvent::History {
        id,
        session_id: session_id.to_string(),
        messages: Vec::new(),
        messages_base_count: None,
        images_unchanged: false,
        images: Vec::new(),
        provider_name,
        provider_model,
        available_models,
        available_model_routes,
        available_service_tiers,
        mcp_servers: Vec::new(),
        skills: Vec::new(),
        total_tokens: None,
        token_usage_totals: None,
        all_sessions: Vec::new(),
        client_count: None,
        is_canary: None,
        server_version: None,
        server_name: None,
        server_icon: None,
        server_has_update: None,
        was_interrupted: None,
        reload_recovery: None,
        connection_type: None,
        status_detail: None,
        upstream_provider: None,
        resolved_credential,
        provider_oauth_email,
        provider_oauth_account_label,
        reasoning_effort,
        // Catalog replies still use History, so the TUI applies this field as
        // authoritative. Omitting it falsely turns off /fast status and its badge.
        service_tier,
        subagent_model: None,
        gateway_route,
        agent_model_overrides: Default::default(),
        account_labels,
        autoreview_enabled: None,
        autojudge_enabled: None,
        compaction_mode: Default::default(),
        activity: None,
        side_panel: Default::default(),
        applets: Default::default(),
    };
    Ok((event, source, build_ms))
}

pub(in crate::server) async fn handle_get_model_catalog(
    id: u64,
    session_id: &str,
    agent: &Arc<Mutex<Agent>>,
    provider: &Arc<dyn Provider>,
    writer: &Arc<Mutex<WriteHalf>>,
) -> Result<()> {
    let started = Instant::now();
    // Catalog discovery is ancillary to this attachment. A refresh racing the
    // build (or a failed blocking worker) must not close the transport and
    // revoke an otherwise healthy cloud session's owner.
    let built = build_model_catalog(id, session_id, agent, provider).await;
    let (event, source, build_ms) = match built {
        Ok(built) => built,
        Err(error) => {
            crate::logging::warn(&format!(
                "Model catalog request failed without disconnecting session {session_id}: {error:#}"
            ));
            return crate::server::client_writer::write_direct_event(
                writer,
                &ServerEvent::Error {
                    server_resumes: false,
                    id,
                    message: format!("Could not refresh model catalog: {error}"),
                    retry_after_secs: None,
                },
            )
            .await;
        }
    };
    let encode_started = Instant::now();
    let json = encode_event(&event);
    let encode_ms = encode_started.elapsed().as_millis();
    let write_started = Instant::now();
    let mut writer_guard = writer.lock().await;
    let writer_lock_ms = write_started.elapsed().as_millis();
    writer_guard.write_all(json.as_bytes()).await?;
    let write_ms = write_started
        .elapsed()
        .as_millis()
        .saturating_sub(writer_lock_ms);
    crate::logging::info(&format!(
        "[TIMING] handle_get_model_catalog: session={}, source={}, bytes={}, build={}ms, encode={}ms, writer_lock={}ms, write={}ms, total={}ms",
        session_id,
        source,
        json.len(),
        build_ms,
        encode_ms,
        writer_lock_ms,
        write_ms,
        started.elapsed().as_millis()
    ));
    Ok(())
}
