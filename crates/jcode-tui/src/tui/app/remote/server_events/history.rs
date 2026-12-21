// Purpose: Validate the incoming session snapshot and coordinate runtime, catalog and transcript restoration.
// Invariants: Reject stale deltas before route changes and preserve retained state on catalog-only refreshes.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/remote/server_events/history.rs
// ├── crates/jcode-app-core/src/build.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-build-meta/src/lib.rs
// ├── crates/jcode-protocol/src/wire/events.rs
// ├── crates/jcode-provider-core/src/lib.rs
// ├── crates/jcode-telemetry-core/src/lib.rs
// ├── crates/jcode-tui-messages/src/message.rs
// ├── crates/jcode-tui/src/tui/app/agent_profiles.rs
// ├── crates/jcode-tui/src/tui/app/catchup.rs
// ├── crates/jcode-tui/src/tui/app/cloud_environment.rs
// ├── crates/jcode-tui/src/tui/app/completion_candidates.rs
// ├── crates/jcode-tui/src/tui/app/conversation_state/notices.rs
// ├── crates/jcode-tui/src/tui/app/conversation_state/startup_notice.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive/agent_models.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive/catalog_refresh.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive/remote_catalog.rs
// ├── crates/jcode-tui/src/tui/app/jarvis.rs
// ├── crates/jcode-tui/src/tui/app/prompt_history_switch.rs
// ├── crates/jcode-tui/src/tui/app/remote/effort.rs
// ├── crates/jcode-tui/src/tui/app/remote/reconnect.rs
// ├── crates/jcode-tui/src/tui/app/remote/server_events/history/session.rs
// ├── crates/jcode-tui/src/tui/app/remote/server_events/history/transcript.rs
// ├── crates/jcode-tui/src/tui/app/remote/server_events/history_fingerprint.rs
// ├── crates/jcode-tui/src/tui/app/remote/server_events/runtime_identity.rs
// ├── crates/jcode-tui/src/tui/app/remote_header_hint.rs
// ├── crates/jcode-tui/src/tui/app/rewind.rs
// ├── crates/jcode-tui/src/tui/app/rewind/drafts.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_display_stats.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_messages.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_panels.rs
// ├── crates/jcode-tui/src/tui/app/tui_lifecycle_runtime.rs
// ├── crates/jcode-tui/src/tui/app/turn_fields.rs
// ├── crates/jcode-tui/src/tui/app/window_account.rs
// ├── crates/jcode-tui/src/tui/backend.rs
// ├── crates/jcode-tui/src/tui/mod.rs
// └── crates/jcode-tui/src/tui/workspace_client.rs
use super::*;

mod session;
mod transcript;
pub(super) fn handle(
    app: &mut App,
    event: ServerEvent,
    remote: &mut impl RemoteEventState,
) -> bool {
    let ServerEvent::History {
        id,
        mut messages,
        messages_base_count,
        images_unchanged,
        mut images,
        session_id,
        provider_name,
        provider_model,
        subagent_model,
        agent_model_overrides,
        autoreview_enabled,
        autojudge_enabled,
        available_models,
        available_model_routes,
        mcp_servers,
        skills,
        total_tokens,
        all_sessions,
        client_count,
        is_canary,
        server_version,
        server_name,
        server_icon,
        server_has_update,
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
        available_service_tiers,
        compaction_mode,
        activity,
        token_usage_totals,
        side_panel,
        account_labels,
        ..
    } = event
    else {
        return false;
    };
    if !app.prompt_history_switch_accepts(&session_id, Some(id)) {
        return false;
    }
    let checkpoint_history = app.is_checkpoint_history(id, &session_id);
    if app.checkpoint_conversation_restore_pending(&session_id) && !checkpoint_history {
        return false;
    }
    if let Some(redraw) = transcript::restore_prefix(
        app,
        remote,
        &session_id,
        &mut messages,
        &mut images,
        messages_base_count,
        images_unchanged,
    ) {
        return redraw;
    }
    // A stale or incomplete delta must not overwrite live account or route state.
    if app.remote_session_id.as_deref() != Some(session_id.as_str())
        || provider_model.as_deref() != app.remote_provider_model.as_deref()
    {
        app.remote_model_route = None;
    }
    app.replace_window_accounts(account_labels);
    let history_handler_start = Instant::now();
    let mut history_lap = Instant::now();
    let mut history_laps: Vec<(&'static str, u128)> = Vec::new();
    let prev_session_id = app.remote_session_id.clone();
    if prev_session_id.as_ref() != Some(&session_id) {
        app.invalidate_agent_profile_ui();
    }
    app.rewind_ui.last_empty_escape = None;
    if prev_session_id
        .as_ref()
        .is_some_and(|previous| previous != &session_id)
    {
        app.invalidate_rewind_ui();
    }
    let session_changed = prev_session_id.as_deref() != Some(session_id.as_str());
    if session_changed {
        app.hosted_failover_source = None;
        app.serving_route = None;
    }
    // Catalog-only History carries no server identity. Classify it before
    // applying optional snapshots so its empty defaults cannot erase
    // restored panels or their retained images. Session switches and
    // full same-session History remain authoritative, including empties.
    let carries_server_identity =
        server_name.is_some() || server_version.is_some() || is_canary.is_some();
    // Catalog-only History must not satisfy F2's attach gate or
    // consume the first real transcript, even with a cached session.
    if app.awaiting_local_history() && !carries_server_identity {
        return false;
    }
    let authoritative = session_changed || carries_server_identity;
    // Catalog replies may have been built before the latest hosted inference.
    let hosted = provider_name
        .as_deref()
        .map_or_else(|| app.is_serverless_session(), |p| p == "serverless");
    // An attached busy session replays its live identity after History.
    // The History itself can still carry the pre-turn route preference.
    let busy_hosted = hosted
        && (app.remote_turn_fence.active.is_some()
            || activity
                .as_ref()
                .is_some_and(|snapshot| snapshot.is_processing));
    if busy_hosted && session_changed {
        app.clear_hosted_account();
    }
    let apply_identity = !busy_hosted
        && (authoritative
            || !app.same_hosted_route(provider_name.as_deref(), provider_model.as_deref()));
    if apply_identity {
        app.remote_serverless_account_confirmed &= !session_changed
            && app.remote_provider_oauth_account_label == provider_oauth_account_label
            && app.remote_resolved_credential == resolved_credential;
        app.remote_provider_oauth_email = provider_oauth_email.clone();
        app.remote_provider_oauth_account_label = provider_oauth_account_label;
        if resolved_credential == Some(jcode_provider_core::ResolvedCredential::Oauth)
            && let Some(email) = provider_oauth_email
            && let Some(provider) = provider_name.as_deref()
        {
            crate::telemetry::enqueue_oauth_account(provider, email.as_str());
        }
    }
    let history_message_count = messages.len();
    let history_mcp_count = mcp_servers.len();
    let history_model = provider_model.clone();
    let local_provider = app.awaiting_local_history().then(|| provider_name.clone());
    let local_prompt = app.local_history_prompt(&messages);
    let local_busy = activity
        .as_ref()
        .is_some_and(|snapshot| snapshot.is_processing);

    // Do not defer authoritative history behind a reload this client
    // cannot perform automatically, including hot-exec resume handoffs.
    // An owned daemon may wait for background work before it can
    // upgrade. Once dispatch will only show a notice, accept History
    // so a prompt held during attach can actually be sent.
    // The F2 daemon was just started from this exact executable.
    // Reloading mid-handoff would lose the one-shot continuation.
    if !app.awaiting_local_history()
        && app.auto_server_reload
        && app.server_auto_reload_attempts < MAX_AUTO_SERVER_RELOADS
        && !crate::tui::is_ssh_remote()
        && should_defer_history_for_runtime_identity(server_has_update, server_version.as_deref())
    {
        if auto_reload_loop_guard_tripped() {
            clear_auto_reload_loop_guard();
            crate::logging::warn(
                "Auto-reload suppressed after repeated reload attempts in a short window; attaching to current server",
            );
            app.push_display_message(DisplayMessage::system(
                        "⚠ Auto-reload suppressed after repeated reload attempts. Check for duplicate jcode installations on PATH or run `jcode server stop`.".to_string(),
                    ));
        } else {
            let client_detected_stale = server_release_is_older_than_client(
                server_version.as_deref(),
                &client_release_version(),
            );
            app.remote_server_version = server_version;
            app.remote_server_short_name = server_name.clone();
            app.remote_server_icon = server_icon.clone();
            app.remote_server_has_update = server_has_update;
            app.pending_server_reload = true;
            // Remember the session the server told us about *before* bailing
            // out. We deliberately return below without assigning
            // `app.remote_session_id` (history stays deferred until after the
            // server reloads), but the client reload handoff still needs a
            // real session id to resume. Without this, the handoff falls back
            // to a freshly fabricated `ses_<ts>_<rand>` id that no store can
            // ever resolve, leaving the user at a "No session found matching
            // ..." shell prompt after an auto-update (issue #328).
            if !session_id.is_empty() {
                app.pending_reload_session_id = Some(session_id.clone());
            }
            app.clear_remote_startup_phase();
            if client_detected_stale {
                // The client independently measured the server's release as
                // older than its own. This covers both a pre-self-heal daemon
                // (server_has_update: None) AND a daemon that self-reports
                // "no update" because its own shared-server channel still
                // points at its old binary (the "current client, stale
                // server" report). Repair the channel client-side so the
                // forced reload below has a strictly-newer binary to exec
                // into instead of re-execing the same old build.
                match crate::build::repair_stale_shared_server_channel() {
                    Ok(crate::build::SharedServerRepair::Repaired { repaired_to, .. }) => {
                        crate::logging::info(&format!(
                            "stale-server repair: repointed shared-server channel to {} before reloading older server",
                            repaired_to
                        ));
                    }
                    Ok(crate::build::SharedServerRepair::AlreadyCurrent) => {}
                    Err(err) => {
                        crate::logging::warn(&format!(
                            "stale-server repair: failed to repoint shared-server channel: {}",
                            err
                        ));
                    }
                }
                app.set_status_notice(
                    "Connected server is an older release; reloading it before attach",
                );
                app.push_display_message(DisplayMessage::system(format!(
                        "ℹ Connected server is running an older release ({}) than this client ({}). Reloading it before applying session state. If reload does not take, run `jcode server stop` and relaunch. Set JCODE_ALLOW_SERVER_VERSION_MISMATCH=1 only for intentional compatibility testing.",
                        app.remote_server_version.as_deref().unwrap_or("unknown"),
                        jcode_build_meta::version(),
                    )));
            } else {
                app.set_status_notice(
                    "Server/runtime mismatch detected; reloading server before attach",
                );
                app.push_display_message(DisplayMessage::system(
                        "ℹ Connected server binary differs from the installed client channel. Reloading the server before applying remote session state. Set JCODE_ALLOW_SERVER_VERSION_MISMATCH=1 only for intentional compatibility testing."
                            .to_string(),
                    ));
            }
            app.update_terminal_title();
            return false;
        }
    } else {
        clear_auto_reload_loop_guard();
    }

    remote.set_session_id(session_id.clone());
    // Both read the previous remote_session_id, so they run before the bind.
    app.leave_previous_remote_session(&session_id);
    app.set_remote_prompt_history_session(&session_id);
    app.bind_remote_session(&session_id);
    history_laps.push(("pre_set_session", history_lap.elapsed().as_millis()));
    history_lap = Instant::now();

    let session_changed = session::enter(app, remote, &session_id, prev_session_id.as_deref());
    // Facts seeded from the last launch are only a first-frame guess.
    // When History reports a different model, drop them so the snapshot
    // below is applied exactly as on a cold start (including the
    // context-window lookup that only runs on a model change). When it
    // is the same model, keep the remembered server-resolved window:
    // re-deriving it from the static catalog could briefly show a
    // different value until the resume ModelChanged lands.
    if app.remote_session_facts_provisional
        && provider_model.as_deref() != app.remote_provider_model.as_deref()
    {
        app.remote_session_facts_provisional = false;
        app.remote_provider_model = None;
        app.remote_provider_name = None;
    }
    let model_catalog_snapshot = jcode_provider_core::ModelCatalogSnapshot::new(
        provider_name,
        provider_model,
        available_models,
        available_model_routes,
    );
    history_laps.push(("pre_catalog_replace", history_lap.elapsed().as_millis()));
    history_lap = Instant::now();
    let catalog_outcome = app.replace_remote_model_catalog_snapshot(model_catalog_snapshot);
    if let Some(tiers) = available_service_tiers {
        app.remote_available_service_tiers = Some(tiers);
    }
    app.remote_session_facts_provisional = false;
    app.clear_remote_startup_phase();
    crate::tui::app::remote::announce_serverless_connected(app);
    if authoritative || !remote.has_loaded_history() {
        app.observe_hosted_history(history_message_count == 0);
    }
    // The model-catalog response reuses the History event shape with
    // every server-identity, session-list and session-setting field left
    // empty. Applying those empties wiped the server name/icon/version/
    // canary flag, skills, and session list for a frame right after
    // startup, so the header and the Overview session row flickered
    // (`peak hare` -> `hare`), and reset per-session subagent/autoreview
    // settings. Only overwrite what the event actually carries (see
    // `authoritative` above); a real session switch still resets everything.
    app.apply_history_agent_settings(
        authoritative,
        subagent_model,
        agent_model_overrides,
        autoreview_enabled,
        autojudge_enabled,
    );
    if upstream_provider.is_some() && !busy_hosted {
        app.upstream_provider = upstream_provider;
    }
    if apply_identity
        && (session_changed
            || hosted
            || resolved_credential.is_some()
            || app.awaiting_local_history())
    {
        app.remote_resolved_credential = resolved_credential;
    }
    if session_changed || connection_type.is_some() {
        app.connection_type = connection_type;
    }
    if session_changed || status_detail.is_some() {
        app.status_detail = status_detail;
    }
    if session_changed || reasoning_effort.is_some() {
        if session_changed {
            app.reset_remote_effort_for_session();
        }
        app.observe_remote_effort(reasoning_effort, Some(id));
    }
    app.remote_service_tier = service_tier;
    app.remote_compaction_mode = Some(compaction_mode);
    history_laps.push(("pre_header_hint", history_lap.elapsed().as_millis()));
    history_lap = Instant::now();
    app.persist_remote_header_hint();
    // Catalog-only defaults cannot erase restored panels or images.
    if authoritative || !side_panel.pages.is_empty() {
        app.set_side_panel_snapshot(side_panel);
    }
    if !authoritative && images.is_empty() {
        // A catalog refresh does not carry an image snapshot.
    } else if history_images_match_retained(&images, &app.remote_side_pane_images) {
        // The already-retained image set is identical (count + per-image
        // byte length + metadata). Drop the incoming copy immediately so
        // two full base64 payloads are never alive side by side.
        if !images.is_empty() {
            crate::logging::info(&format!(
                "History images identical to retained set ({} images); dropping incoming copy",
                images.len()
            ));
        }
        drop(images);
    } else {
        app.remote_side_pane_images = images;
        app.invalidate_side_pane_images_signature();
    }
    if catalog_outcome.catalog_changed {
        history_laps.push(("pre_catalog_persist", history_lap.elapsed().as_millis()));
        history_lap = Instant::now();
        app.persist_remote_model_catalog_cache();
    }
    // `/model` may have been opened while the initial session catalog
    // was still loading. Replace that loading row as soon as history
    // supplies the authoritative snapshot.
    app.refresh_open_model_picker_after_catalog_update();
    // The model-catalog response reuses the History event shape with
    // every server-identity and session-list field left empty. Applying
    // those empties wiped the server name/icon/version/canary flag,
    // skills, and session list for a frame right after startup, so the
    // header and the Overview session row flickered (`peak hare` ->
    // `hare`). Only overwrite what the event actually carries; a real
    // session switch still resets everything.
    if authoritative || !skills.is_empty() {
        app.remote_skills = skills;
        app.invalidate_command_candidates_cache();
    }
    if authoritative {
        app.remote_sessions = all_sessions;
        app.remote_client_count = client_count;
        app.remote_is_canary = is_canary;
        app.remote_server_version = server_version;
        app.remote_server_short_name = server_name.clone();
        app.remote_server_icon = server_icon.clone();
        app.remote_server_has_update = server_has_update;
    }

    session::restore_usage(
        app,
        remote,
        &session_id,
        session_changed,
        total_tokens,
        token_usage_totals,
        messages.iter().any(|m| m.role == "assistant"),
    );
    app.workspace_client
        .sync_after_history(&session_id, &app.remote_sessions);

    if app.auto_server_reload
        && !crate::tui::is_ssh_remote()
        && server_has_update == Some(true)
        && !app.awaiting_local_history()
        && !app.pending_server_reload
    {
        app.pending_server_reload = true;
        app.set_status_notice("Server update available");
    }
    if authoritative {
        app.remote_server_short_name = server_name;
    }
    if let Some(icon) = server_icon {
        app.remote_server_icon = Some(icon);
    }

    app.update_terminal_title();

    if !mcp_servers.is_empty() {
        let previous = std::mem::take(&mut app.mcp_server_names);
        app.mcp_server_names = mcp_servers
            .iter()
            .filter_map(|s| {
                let (name, count_str) = s.split_once(':')?;
                let count = count_str.parse::<usize>().unwrap_or(0);
                Some((name.to_string(), count))
            })
            .collect();
        if previous != app.mcp_server_names {
            app.persist_remote_header_hint();
        }
    }

    let should_apply_history_payload =
        session_changed || !remote.has_loaded_history() || checkpoint_history;

    if should_apply_history_payload {
        session::restore_activity(app, &session_id, activity);
    }
    history_laps.push(("pre_bootstrap_log", history_lap.elapsed().as_millis()));
    if should_apply_history_payload {
        if app.conversation_rewind_history_pending(&session_id) {
            app.clear_rewind_continuation_state();
        }
        crate::logging::info(&format!(
            "[TIMING] remote bootstrap: history after {}ms (session={}, resumed={}, messages={}, mcp_servers={}, model={})",
            app.app_started.elapsed().as_millis(),
            session_id,
            app.resume_session_id.is_some(),
            history_message_count,
            history_mcp_count,
            history_model.as_deref().unwrap_or("<none>")
        ));
        crate::logging::info(&format!(
            "[TIMING] history handler laps: {} total={}ms",
            history_laps
                .iter()
                .map(|(name, ms)| format!("{name}={ms}ms"))
                .collect::<Vec<_>>()
                .join(" "),
            history_handler_start.elapsed().as_millis()
        ));
        remote.mark_history_loaded();
        app.idle_hibernation.history_reload_needed = false;
        // History arrived: cancel the "stuck on loading session…"
        // recovery watchdog so it doesn't re-request on a later tick.
        app.clear_remote_history_wait();

        transcript::restore(
            app,
            &session_id,
            messages,
            session_changed,
            checkpoint_history,
        );
    } else {
        crate::logging::info(
            "Ignoring duplicate History event for active session after local state was restored",
        );
    }

    app.maybe_show_catchup_after_history(&session_id);

    // The bootstrap above may have cleared/replaced the transcript for a
    // brand-new session, wiping the startup notice card (launch-hotkeys /
    // welcome tip). Re-apply it so it stays visible on the idle screen
    // instead of flashing for a moment and disappearing.
    app.reapply_pending_startup_notice_if_cleared();

    if let Some(provider) = local_provider {
        app.confirm_local_history(
            &session_id,
            provider.as_deref(),
            history_model.as_deref(),
            local_prompt,
            local_busy,
        );
    }
    if app.handles_local_recovery(&session_id) {
        if carries_server_identity && !local_busy && app.remote_turn_fence.active.is_none() {
            app.finish_local_resume_if_idle();
        }
        app.pending_reload_reconnect_status = None;
        // F2 replaces this bootstrap's generic interruption directive.
        // A replay of the same History must not launch a second turn.
        return true;
    }

    transcript::finish_reload(app, &session_id, was_interrupted, reload_recovery);
    // History is the completion signal for a session attach/resume and
    // can replace the entire visible transcript. Request a frame now so
    // the new session does not appear stuck until another event arrives.
    true
}
