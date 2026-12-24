// Purpose: Classify failed turns, reconcile rate limits and decide between retry, failover and draft restoration.
// Invariants: Capture fallback input before cleanup and never automatically replay an uncertain hosted outcome.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/remote/server_events/errors.rs
// ├── crates/jcode-app-core/src/network_retry.rs
// ├── crates/jcode-app-core/src/server.rs
// ├── crates/jcode-base/src/auth/mod.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/provider/mod.rs
// ├── crates/jcode-protocol/src/wire/events.rs
// ├── crates/jcode-provider-core/src/lib.rs
// ├── crates/jcode-tui-messages/src/message.rs
// ├── crates/jcode-tui/src/tui/app/auth.rs
// ├── crates/jcode-tui/src/tui/app/commands.rs
// ├── crates/jcode-tui/src/tui/app/commands_overnight.rs
// ├── crates/jcode-tui/src/tui/app/conversation_state/notices.rs
// ├── crates/jcode-tui/src/tui/app/helpers_rate_limit_parse.rs
// ├── crates/jcode-tui/src/tui/app/input/followups.rs
// ├── crates/jcode-tui/src/tui/app/model_context.rs
// ├── crates/jcode-tui/src/tui/app/model_context_countdown.rs
// ├── crates/jcode-tui/src/tui/app/model_context_fallback_recovery.rs
// ├── crates/jcode-tui/src/tui/app/model_context_turn_error.rs
// ├── crates/jcode-tui/src/tui/app/prepared_recovery.rs
// ├── crates/jcode-tui/src/tui/app/remote/queue_recovery/continuation.rs
// ├── crates/jcode-tui/src/tui/app/retry_policy.rs
// ├── crates/jcode-tui/src/tui/app/runtime_types.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_messages.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_runtime.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_storage_recovery.rs
// ├── crates/jcode-tui/src/tui/app/subscribe_nudge.rs
// ├── crates/jcode-tui/src/tui/app/tui_lifecycle.rs
// ├── crates/jcode-tui/src/tui/app/tui_lifecycle_remote_startup.rs
// ├── crates/jcode-tui/src/tui/app/turn_fields.rs
// ├── crates/jcode-tui/src/tui/app/usage_remote_recovery.rs
// ├── crates/jcode-tui/src/tui/backend.rs
// ├── crates/jcode-tui/src/tui/mermaid.rs
// └── external: chrono [runtime]
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/app/remote/server_events/errors.rs
// ├── crates/jcode-tui/src/tui/app/remote/server_events.rs
// └── crates/jcode-tui/src/tui/app/remote/server_events/terminal.rs
use super::*;

pub(super) fn settle(
    app: &mut App,
    remote: &mut impl RemoteEventState,
    message: String,
    retry_after_secs: Option<u64>,
    invalid_tool_calls_exhausted: bool,
    usage_recovery: Option<crate::protocol::UsageRecoveryCursor>,
) -> bool {
    app.finish_failed_remote_call();
    let hosted_stop = crate::network_retry::hosted_turn_stop(&message);
    // Only the daemon may send the one policy follow-up. An Error here
    // means it was suppressed or the provider still rejected the turn.
    let policy_stop = crate::network_retry::is_cyber_policy_error(&message);
    // Clamp server hints so a bogus value cannot park the turn for days.
    // Account rotation already ran on the server. A structured offer
    // to switch providers must not become another retry of the spent
    // account just because its reason includes quota/reset timing.
    let is_failover_prompt = crate::provider::parse_failover_prompt_message(&message).is_some();
    let is_permanent_refresh_rejection =
        crate::auth::refresh_state::error_is_permanent_rejection(&message);
    // The serverless client already attempted a vault refresh once.
    let missing_login = message.contains("selected account is missing from the cloud vault")
        || message.contains("No AI provider account is signed in on this machine");
    let rejected = (!is_failover_prompt && hosted_stop.is_none())
        .then(|| hosted_route_rejection(&message))
        .flatten();
    let reset_duration = if hosted_stop.is_some()
        || policy_stop
        || missing_login
        || invalid_tool_calls_exhausted
        || is_failover_prompt
        || is_permanent_refresh_rejection
    {
        None
    } else if let Some(reset) = app_mod::parse_quota_window_reset(&message, chrono::Utc::now()) {
        Some(reset)
    } else if jcode_provider_core::is_definitive_usage_exhaustion(&message)
        && app.subscription_usage_route().is_none()
    {
        None
    } else {
        retry_after_secs
            .map(|secs| Duration::from_secs(secs.min(MAX_TURN_HOLD_SECS)))
            .or_else(|| parse_rate_limit_error(&message))
    };
    let previous_account_limit = app.turn_predates_credentials_change();
    let rate_limit_retry_exhausted = reset_duration.is_some()
        && !previous_account_limit
        && app
            .rate_limit_pending_message
            .as_ref()
            .is_some_and(|pending| pending.retry_attempts >= App::AUTO_RETRY_MAX_ATTEMPTS);
    // A retry keeps its payload, not ownership of this finished request.
    // Otherwise a server wake (id 0) can start but its terminal event
    // gets rejected as unrelated, leaving the last tool running forever.
    // The fork's hold re-keys the retained draft before releasing the id.
    app.hold_current_remote_request();
    app.processing_started = None;
    app.remote_resume_activity = None;
    app.batch_progress = None;
    app.streaming_tool_calls.clear();
    // Snapshot the failed turn's payload before the cleanup below (and
    // the retry-budget bookkeeping) clears it, so a fallback offer
    // armed at a terminal no-retry point can resend it after the user
    // accepts a switch to a working route.
    let failed_fallback_payload =
        app.rate_limit_pending_message
            .as_ref()
            .map(|pending| app_mod::FallbackResendPayload {
                content: pending.content.clone(),
                images: pending.images.clone(),
                is_system: pending.is_system,
                auto_retry: pending.auto_retry,
                retry_attempts: pending.retry_attempts,
                system_reminder: pending.system_reminder.clone(),
                raw_input: app.last_submitted_input.clone(),
            });
    if !is_failover_prompt {
        app.push_turn_notice(
            DisplayMessage::error(
                rejected
                    .map(str::to_owned)
                    .unwrap_or_else(|| App::compact_provider_failure(&message)),
            ),
            &message,
        );
    }
    app.is_processing = false;
    app.status = ProcessingStatus::Idle;
    app.stream_message_ended = false;
    let recovered_local = recover_local_interleave_to_queue(app, "request error");
    crate::tui::mermaid::clear_streaming_preview_diagram();
    app.thought_line_inserted = false;
    app.thinking_prefix_emitted = false;
    app.thinking_buffer.clear();
    if recovered_local || !app.pending_soft_interrupts.is_empty() {
        crate::logging::info(&format!(
            "Preserving {} pending soft interrupt(s) across remote error",
            app.pending_soft_interrupts.len()
        ));
    }
    remote.clear_pending();
    remote.reset_call_output_tokens_seen();
    if hosted_stop.is_some() || missing_login {
        app.stop_hosted_resend(hosted_stop, &message);
        return false;
    }
    // The daemon never runs this continuation, and the prompt is already saved.
    if message == crate::server::SUPERSEDED_CONTINUATION {
        app.last_submitted_input = None;
        app.clear_pending_remote_retry();
        return false;
    }
    if policy_stop {
        app.stop_turn_resend();
        app.set_status_notice("Auto-poke stopped for this turn: cyber_policy");
        return false;
    }
    // Account quota exhaustion (e.g. OpenAI `usage_limit_reached`):
    // the error line above is the whole explanation. Offer the next
    // pool account as one line and skip retry/poke chatter, since
    // resending to the spent account can never succeed.
    if reset_duration.is_none()
        && !is_failover_prompt
        && !previous_account_limit
        && jcode_provider_core::classify_failover_error_message(&message)
            .should_mark_provider_unavailable()
        && !crate::tui::app::commands::is_auto_poke_connectivity_error(&message)
        && app.offer_fallback_after_error_with_payload(&message, failed_fallback_payload.clone())
    {
        let draft = app.last_submitted_draft.take();
        app.clear_pending_remote_retry();
        app.last_submitted_draft = draft;
        crate::tui::app::commands::disable_auto_poke(app);
        app.overnight_auto_poke = None;
        if app.pending_provider_failover.is_none()
            && app.pending_automatic_failover_route.is_none()
            && app.pending_automatic_failover_request_id.is_none()
        {
            app.restore_failed_input_to_box();
        }
        return false;
    }
    if let Some(reset_duration) = reset_duration {
        // The limit was hit by a turn sent before the account changed,
        // so it reports the previous account's reset time (possibly
        // hours away). Resend now on the new credentials instead.
        if !rate_limit_retry_exhausted {
            app.continue_pending_remote_turn();
        }
        if !rate_limit_retry_exhausted
            && let Some(pending) = app.rate_limit_pending_message.as_mut()
        {
            // A stale reset timestamp or repeated 429 must not bypass
            // the normal retry budget forever. Carry this count through
            // begin_remote_send, just like other continuation retries.
            if previous_account_limit {
                pending.retry_attempts = 0;
            }
            pending.retry_attempts = pending.retry_attempts.saturating_add(1);
            let is_system = pending.is_system;
            app.rate_limit_reset = Some(Instant::now() + reset_duration);
            if jcode_provider_core::usage_limit_resume::usage_limit_hint_from_text(
                &message,
                chrono::Utc::now().timestamp(),
            )
            .is_some()
            {
                app.watch_remote_usage_recovery(usage_recovery);
            }
            if previous_account_limit {
                app.arm_account_change_resend(Instant::now());
            } else {
                let (rate_limit_line, nudged) =
                    app.rate_limit_notice_with_nudge(reset_duration.as_secs());
                app.push_display_message(DisplayMessage::system(rate_limit_line));
                if !nudged {
                    if is_system {
                        app.set_status_notice("Rate limited; queued system retry");
                    } else {
                        app.set_status_notice("Rate limited; queued retry");
                    }
                }
            }
            app.is_processing = false;
            app.status = ProcessingStatus::Idle;
            app.stream_message_ended = false;
            app.processing_started = None;
            app.clear_visible_turn_started();
            app.hold_current_remote_request();
            remote.clear_pending();
            remote.reset_call_output_tokens_seen();
            return false;
        }
    }
    if rejected.is_some() {
        app.restore_terminal_remote_retry_input();
        app.clear_pending_remote_retry();
        crate::tui::app::commands::disable_auto_poke(app);
        app.overnight_auto_poke = None;
        app.set_status_notice(
            "Not retrying. Send again after resolving the account or model issue.",
        );
        return false;
    }
    if crate::provider::parse_failover_prompt_message(&message).is_some() {
        // The server already exhausted the same-provider account pool.
        // Decode the control payload instead of printing its JSON, and
        // leave any cross-provider resend behind explicit user consent.
        app.handle_turn_error(message.clone());
        app.offer_fallback_after_error_with_payload(&message, failed_fallback_payload);
        return false;
    }
    // Gateway BYOK failures carry the upstream status inside their
    // error envelope, including older gateways that returned outer
    // 502. Without reset timing, another generic connection retry
    // cannot resolve the upstream limit. Native provider errors and
    // timed rate-limit holds retain their existing handling.
    if reset_duration.is_none()
        && message.contains("turn failed (")
        && message.contains("turn execution or persistence failed:")
        && message.contains("BYOK error (429 ")
    {
        app.pause_exhausted_auto_resume(
                    "Paused automatic retries: the gateway's upstream provider is rate limited without a retry time. Your message is back in the input box. Wait for the provider limit to reset, check the provider account, or switch with /model before sending again.".to_string(),
                    "Paused: upstream provider rate limited",
                );
        return false;
    }
    if rate_limit_retry_exhausted || invalid_tool_calls_exhausted {
        // Do not fall through to generic retry or turn-end auto-poke:
        // either would immediately restart the exhausted hold loop.
        if invalid_tool_calls_exhausted {
            app.pause_exhausted_auto_resume(
                        "Paused because the model kept sending invalid tool arguments. Your progress is saved. Re-send the message or switch with /model.".to_string(),
                        "Paused: invalid tool arguments",
                    );
        } else {
            app.pause_exhausted_auto_resume(
                        format!(
                            "Rate-limit retry limit reached after {} automatic resumes. The provider still reports a limit. Your progress is saved. Wait for a valid reset, check the provider account, or switch with /model.",
                            App::AUTO_RETRY_MAX_ATTEMPTS
                        ),
                        "Paused: provider limit did not clear",
                    );
        }
        app.offer_fallback_after_error_with_payload(&message, failed_fallback_payload);
        return false;
    }
    // A refresh token explicitly rejected or revoked by the provider
    // cannot recover by resending. Stop on the first such error, even
    // with auto-poke off, rather than spending the generic retry budget
    // or scheduling a fresh todo continuation. Preserve the fallback
    // payload so switching auth methods still requires user consent.
    if is_permanent_refresh_rejection {
        app.pause_exhausted_auto_resume(
                    "Stopped automatic retries: the current OAuth refresh token is rejected or revoked. Your message is back in the input box. Run /login to sign in again, or use /model to choose a working route, then send again.".to_string(),
                    "Stopped: OAuth login needs attention",
                );
        app.offer_fallback_after_error_with_payload(&message, failed_fallback_payload);
        return false;
    }
    // Stream-idle failures follow an accepted request. The provider
    // owns transport retries and fallback already. A network probe
    // cannot fix these and must not restart that entire retry budget.
    let is_stream_idle_timeout = crate::network_retry::is_stream_idle_timeout_message(&message);
    if is_stream_idle_timeout {
        app.pause_exhausted_auto_resume(
                    "Stopped automatic retries: the provider stream stalled after the request was accepted. Your message is back in the input box. Retry manually, reduce the conversation with /compact, or choose another route with /model.".to_string(),
                    "Paused: provider stream stopped responding",
                );
        app.offer_fallback_after_error_with_payload(&message, failed_fallback_payload);
        return false;
    }
    // Connection-establishment failures can recover when the network
    // returns. Keep these separate from accepted but stalled streams.
    let is_connectivity_error =
        crate::tui::app::commands::is_auto_poke_connectivity_error(&message)
            || crate::network_retry::classify_message(&message).is_some();
    if is_connectivity_error && app.schedule_pending_remote_network_wait_with_force(&message, true)
    {
        app.note_turn_interrupted_for_subscribe_nudge();
        return false;
    }
    if is_connectivity_error && app.rate_limit_pending_message.is_some() {
        // Generic connectivity can be healthy while this provider's
        // DNS remains broken. Do not let auto-poke reset the budget.
        app.pause_exhausted_auto_resume(
                    format!(
                        "Connection retry limit reached after {} automatic resumes. Your progress is saved. Check the provider endpoint or DNS, then re-send the message or switch with /model.",
                        App::AUTO_RETRY_MAX_ATTEMPTS
                    ),
                    "Paused: provider connection did not recover",
                );
        app.offer_fallback_after_error_with_payload(&message, failed_fallback_payload);
        return false;
    }
    // Provider overload (5xx, 529 "heavy usage, try again in a
    // moment"): the provider answered, so this is not a connectivity
    // problem, but the same request usually succeeds a little later.
    // Hold the turn and resend it, also for turns the user typed,
    // before any path below can fail it or stop auto-poke.
    // A turn that already streamed output or ran tools is continued
    // from the server's saved history instead of resent in full.
    if !is_connectivity_error && crate::tui::app::commands::is_provider_overload_error(&message) {
        if app.schedule_pending_remote_overload_retry(&message) {
            return false;
        }
        // An exhausted overload budget must not fall through to the
        // generic retry path, which would grant the same turn a new
        // budget and let turn-end auto-poke restart it again.
        if app
            .rate_limit_pending_message
            .as_ref()
            .is_some_and(|pending| pending.overload_attempts >= App::OVERLOAD_RETRY_MAX_ATTEMPTS)
        {
            app.pause_exhausted_auto_resume(
                        format!(
                            "Provider overload retry limit reached after {} automatic resumes. Your progress is saved. Re-send the message later or switch with /model.",
                            App::OVERLOAD_RETRY_MAX_ATTEMPTS
                        ),
                        "Paused: provider overload did not recover",
                    );
            app.offer_fallback_after_error_with_payload(&message, failed_fallback_payload);
            return false;
        }
    }
    // Credential-failure circuit breaker: repeated auth failures mean
    // the login/API key is dead. Resending the identical request can
    // never succeed and (before this breaker) produced runaway retry
    // loops logging thousands of 401s per session. Stop every
    // automatic resend path and tell the user to /login or /model.
    if !is_connectivity_error && app.note_error_for_credential_breaker(&message) {
        app.trip_credential_failure_breaker(&message);
        app.offer_fallback_after_error_with_payload(&message, failed_fallback_payload.clone());
        return false;
    }
    // Deterministic model/endpoint-capability failures (e.g. Volcengine
    // Ark's coding-plan endpoint returning 404 UnsupportedModel, or a
    // model-not-found) can never succeed by resending the identical
    // request. Fail fast with an actionable hint instead of burning the
    // auto-retry budget on guaranteed 4xx responses (#387).
    if crate::tui::app::commands::is_fatal_model_endpoint_error(&message) {
        app.restore_terminal_remote_retry_input();
        app.clear_pending_remote_retry();
        if app.auto_poke_incomplete_todos {
            crate::tui::app::commands::stop_auto_poke_for_non_retryable_error(app, &message);
        }
        app.push_display_message(DisplayMessage::system(
                    "🛑 Not retrying: the model is not valid for the configured endpoint (e.g. an Ark coding-plan endpoint rejecting a model without the coding plan feature, or a model-not-found). Check the model name and base URL (the coding endpoint `/api/coding/v3` only accepts coding-plan models; use `/api/v3` otherwise), then send again.".to_string(),
                ));
        app.set_status_notice("Stopped: model/endpoint mismatch");
        app.restore_failed_input_to_box();
        // Switching models is exactly the right fix for a
        // model/endpoint mismatch: offer the next best route.
        app.offer_fallback_after_error_with_payload(&message, failed_fallback_payload.clone());
        return false;
    }
    if app.auto_poke_incomplete_todos
        && crate::tui::app::commands::is_non_retryable_auto_poke_error(&message)
    {
        if app.schedule_pending_remote_retry_with_limit(
            "⚠ The request failed in a way a retry probably won't fix. Trying once more anyway.",
            2,
        ) {
            return false;
        }
        crate::tui::app::commands::stop_auto_poke_for_non_retryable_error(app, &message);
        // Terminal: no retry will fire. Offer a one-keypress switch to
        // the next best model/auth-method (e.g. an expired OAuth login
        // -> a working provider) with the failed payload staged.
        app.offer_fallback_after_error_with_payload(&message, failed_fallback_payload.clone());
        return false;
    }
    if app.stop_overnight_auto_poke_for_non_retryable_error(&message) {
        app.offer_fallback_after_error_with_payload(&message, failed_fallback_payload.clone());
        return false;
    }
    if !app.schedule_pending_remote_retry("⚠ Remote request failed.") {
        app.restore_terminal_remote_retry_input();
        app.clear_pending_remote_retry();
        // No automatic retry will resend this turn, so restore the prompt the
        // user typed back into the input box instead of dropping it.
        app.restore_failed_input_to_box();
        // Offer a one-keypress switch to the next best model/auth-method
        // and resend (e.g. expired OpenAI OAuth session -> a provider
        // that is known to work), instead of leaving the user to run
        // /login or /model manually.
        app.offer_fallback_after_error_with_payload(&message, failed_fallback_payload);
        return app.schedule_turn_end_followups();
    }
    false
}
