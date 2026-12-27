// Purpose: Apply model, usage, credential, service tier, transport and compaction updates.
// Invariants: Keep route identity scoped and send effort acknowledgements through request correlation.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/remote/server_events/catalog.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/provider/mod.rs
// ├── crates/jcode-protocol/src/wire/events.rs
// ├── crates/jcode-provider-core/src/lib.rs
// ├── crates/jcode-tui-messages/src/message.rs
// ├── crates/jcode-tui/src/tui/app/conversation_state/notices.rs
// ├── crates/jcode-tui/src/tui/app/helpers.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive/catalog_refresh.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive/remote_catalog.rs
// ├── crates/jcode-tui/src/tui/app/model_context.rs
// ├── crates/jcode-tui/src/tui/app/remote/effort.rs
// ├── crates/jcode-tui/src/tui/app/remote/server_events/model_changed.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_messages.rs
// ├── crates/jcode-tui/src/tui/app/tui_lifecycle.rs
// ├── crates/jcode-tui/src/tui/app/tui_lifecycle_runtime.rs
// ├── crates/jcode-tui/src/tui/app/turn_fields.rs
// ├── crates/jcode-tui/src/tui/app/usage_remote_recovery.rs
// └── crates/jcode-tui/src/tui/app/window_account.rs
use super::*;

pub(super) fn handle(app: &mut App, event: ServerEvent) -> bool {
    match event {
        ServerEvent::McpReady { .. } => false,
        ServerEvent::McpStatus { servers } => {
            app.mcp_server_names = servers
                .iter()
                .filter_map(|s| {
                    let (name, count_str) = s.split_once(':')?;
                    let count = count_str.parse::<usize>().unwrap_or(0);
                    Some((name.to_string(), count))
                })
                .collect();
            // Keep MCP readiness non-intrusive. The footer/tool indicator reads
            // `mcp_server_names` directly, so avoid a transient status notice here:
            // status notices render near the prompt and can cover text while the
            // user is typing during startup.
            false
        }
        event @ ServerEvent::ModelChanged { .. } => model_changed::handle(app, event),
        usage @ ServerEvent::AccountUsage { .. } => app.apply_remote_account_usage(usage),
        ServerEvent::ModelUsageUpdated { route } => {
            for cached in &mut app.remote_model_options {
                if cached.model == route.model
                    && cached.provider == route.provider
                    && cached.api_method == route.api_method
                {
                    cached.usage = route.usage.clone();
                }
            }
            app.invalidate_model_picker_cache();
            true
        }
        ServerEvent::CredentialsChanged {
            provider,
            account_label,
        } => {
            if !app
                .credential_change_is_for_this_window(provider.as_deref(), account_label.as_deref())
            {
                crate::logging::info(&format!(
                    "Credentials changed for {:?} ({:?}), not this window's account; keeping hold",
                    provider, account_label
                ));
                return false;
            }
            crate::logging::info(&format!(
                "Credentials changed on server (provider={:?}); releasing any rate-limit hold",
                provider
            ));
            app.release_rate_limit_hold_after_credentials_changed(provider.as_deref())
        }
        ServerEvent::SessionAccountChanged {
            provider,
            label,
            pinned,
            is_default,
            reason,
            ..
        } => {
            app.handle_session_account_changed(provider, label, pinned, is_default, reason);
            true
        }
        ServerEvent::AvailableModelsUpdated {
            provider_name,
            provider_model,
            available_models,
            available_model_routes,
        } => {
            if provider_model
                .as_deref()
                .is_some_and(|model| Some(model) != app.remote_provider_model.as_deref())
            {
                app.remote_model_route = None;
            }
            // The server downgrades oversized catalog changes to names-only, which
            // cannot add routes for names already listed (a new gateway serving an
            // existing model id). Refetch full routes once `/model` is open.
            if available_model_routes.is_empty() && !available_models.is_empty() {
                app.remote_model_routes_stale = true;
            }
            // Prefetch can hydrate account capabilities after initial History.
            // This legacy event has no tiers, so request authoritative metadata.
            app.model_catalog_after_history = true;
            let model_catalog_snapshot = jcode_provider_core::ModelCatalogSnapshot::new(
                provider_name,
                provider_model,
                available_models,
                available_model_routes,
            );
            let mut explicit_refresh_summary_shown = false;
            if let Some((before_models, before_routes)) =
                app.pending_remote_model_refresh_snapshot.take()
            {
                let summary = crate::provider::summarize_model_catalog_refresh(
                    before_models,
                    model_catalog_snapshot.available_models.clone(),
                    before_routes,
                    model_catalog_snapshot.model_routes.clone(),
                );
                app.push_display_message(DisplayMessage::system(
                    app_mod::model_context::format_model_refresh_summary(&summary),
                ));
                app.set_status_notice(format!(
                    "Model list refreshed: +{} models, +{} routes, ~{} changed",
                    summary.models_added, summary.routes_added, summary.routes_changed
                ));
                explicit_refresh_summary_shown = true;
            }
            let outcome = app.replace_remote_model_catalog_snapshot(model_catalog_snapshot);
            if !outcome.catalog_changed {
                // Exact duplicate of the catalog we already hold. Shared-server
                // bus chatter rebroadcasts this frequently; skip the cache
                // rewrite, picker refresh, and full-frame redraw so idle
                // catalog noise cannot stall the input line. An explicit
                // user-requested refresh still repaints so its summary message
                // appears immediately.
                return explicit_refresh_summary_shown;
            }
            app.remote_model_catalog_generation =
                app.remote_model_catalog_generation.saturating_add(1);
            app.persist_remote_model_catalog_cache();
            if outcome.provider_meta_changed {
                app.update_terminal_title();
            }
            // A picker opened before the catalog landed is showing placeholder
            // rows; rebuild it in place now that real routes exist.
            app.refresh_open_model_picker_after_catalog_update();
            // The catalog event can arrive while the client is otherwise idle.
            // Returning false here leaves the updated picker, refresh summary,
            // and status notice invisible until an unrelated input or periodic
            // redraw happens.
            true
        }
        ServerEvent::ReasoningEffortChanged {
            id,
            effort,
            model,
            error,
        } => crate::tui::app::remote::effort::handle_effort_changed(app, id, effort, model, error),
        ServerEvent::ServiceTierChanged {
            service_tier,
            error,
            pending,
            ..
        } => {
            if pending {
                app.push_display_message(DisplayMessage::system(
                    "Speed change requested. Waiting for session configuration access.",
                ));
                app.set_status_notice("Speed: change requested (waiting)");
            } else if let Some(err) = error {
                app.push_display_message(DisplayMessage::error(format!(
                    "Failed to set fast mode: {}",
                    err
                )));
            } else {
                let tier_changed = app.remote_service_tier != service_tier;
                app.remote_service_tier = service_tier.clone();
                if tier_changed {
                    app.remote_reported_service_tier = None;
                    app.remote_service_tier_confirmation_pending = true;
                }
                let enabled = app_mod::service_tier_is_fast(service_tier.as_deref());
                let label = service_tier
                    .as_deref()
                    .map(app_mod::service_tier_display_label)
                    .unwrap_or("Standard");
                let applies_next_request = app.is_processing;
                // Duplicate acknowledgements should not flood the transcript or
                // discard a provider confirmation for the unchanged tier.
                if tier_changed {
                    app.push_display_message(DisplayMessage::system(
                        app_mod::fast_mode_success_message(enabled, label, applies_next_request),
                    ));
                }
                app.set_status_notice(app_mod::fast_mode_status_notice(
                    service_tier.as_deref(),
                    applies_next_request,
                ));
            }
            true
        }
        ServerEvent::TransportChanged {
            transport, error, ..
        } => {
            if let Some(err) = error {
                app.push_display_message(DisplayMessage::error(format!(
                    "Failed to set transport: {}",
                    err
                )));
            } else {
                app.remote_transport = transport.clone();
                let label = transport.as_deref().unwrap_or("unknown");
                app.push_display_message(DisplayMessage::system(format!(
                    "✓ Transport → {}",
                    label
                )));
                app.set_status_notice(format!("Transport: {}", label));
            }
            false
        }
        ServerEvent::CompactionModeChanged { mode, error, .. } => {
            if let Some(err) = error {
                app.push_display_message(DisplayMessage::error(format!(
                    "Failed to set compaction mode: {}",
                    err
                )));
            } else {
                let label = mode.as_str();
                app.remote_compaction_mode = Some(mode);
                app.push_display_message(DisplayMessage::system(format!(
                    "✓ Compaction mode → {}",
                    label
                )));
                app.set_status_notice(format!("Compaction: {}", label));
            }
            false
        }

        _ => false,
    }
}
