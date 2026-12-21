// Purpose: Apply request fingerprints, connection phases, tier reports, rollback and interrupt acknowledgements.
// Invariants: Reset per-call counters at request boundaries and only acknowledge matching pending work.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/remote/server_events/progress.rs
// ├── crates/jcode-app-core/src/network_retry.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/message.rs
// ├── crates/jcode-protocol/src/wire/events.rs
// ├── crates/jcode-tui-messages/src/message.rs
// ├── crates/jcode-tui/src/tui/app/accounting.rs
// ├── crates/jcode-tui/src/tui/app/cache_baseline.rs
// ├── crates/jcode-tui/src/tui/app/conversation_state/notices.rs
// ├── crates/jcode-tui/src/tui/app/helpers.rs
// ├── crates/jcode-tui/src/tui/app/input/streaming.rs
// ├── crates/jcode-tui/src/tui/app/misc_ui/throughput.rs
// ├── crates/jcode-tui/src/tui/app/remote/queue_recovery.rs
// ├── crates/jcode-tui/src/tui/app/runtime_types.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_messages.rs
// ├── crates/jcode-tui/src/tui/app/tui_lifecycle_runtime.rs
// ├── crates/jcode-tui/src/tui/app/turn_fields.rs
// └── crates/jcode-tui/src/tui/backend.rs
use super::*;

pub(super) fn handle(
    app: &mut App,
    event: ServerEvent,
    remote: &mut impl RemoteEventState,
    eager_stream_redraw: bool,
) -> bool {
    match event {
        ServerEvent::KvCacheRequest {
            system_static_hash,
            tools_hash,
            messages_hash,
            message_hashes,
            message_count,
            tool_count,
            system_static_chars,
            tools_json_chars,
            messages_json_chars,
            ephemeral_hash,
            ephemeral_chars,
            ephemeral_message_count,
        } => {
            // An external legacy turn can send its KV boundary before any
            // event that adopts the turn. Do not lose the closed-call fence.
            if app.cost.remote_call.closed && app.current_message_id.is_none() && !app.is_processing
            {
                app.reset_streaming_tps();
            }
            remote.reset_call_output_tokens_seen();
            app.begin_remote_kv_cache_request(app_mod::KvCacheRequestSignature {
                wire: Default::default(),
                system_static_hash,
                tools_hash,
                messages_hash,
                message_hashes,
                message_count,
                tool_count,
                system_static_chars,
                tools_json_chars,
                messages_json_chars,
                ephemeral_hash,
                ephemeral_chars,
                ephemeral_message_count,
            });
            false
        }
        ServerEvent::ConnectionType { connection, cache } => {
            app.note_cache_connection(&connection, cache);
            app.connection_type = Some(connection);
            app.update_terminal_title();
            false
        }
        ServerEvent::Pong { .. } => false,
        ServerEvent::ConnectionPhase { phase } => {
            if let Some(listener) =
                crate::network_retry::parse_waiting_for_network_connection_phase(&phase)
            {
                app.retry_provisional_remote_usage(remote.call_output_tokens_seen());
                app.connection_phase_started = None;
                app.status = ProcessingStatus::WaitingForNetwork { listener };
                return true;
            }
            let cp = match phase.as_str() {
                "authenticating" => crate::message::ConnectionPhase::Authenticating,
                "connecting" => crate::message::ConnectionPhase::Connecting,
                "sending request" => crate::message::ConnectionPhase::SendingRequest,
                "waiting for response" => crate::message::ConnectionPhase::WaitingForResponse,
                "streaming" => crate::message::ConnectionPhase::Streaming,
                _ if phase.starts_with("retrying (") && phase.ends_with(')') => {
                    app.retry_provisional_remote_usage(remote.call_output_tokens_seen());
                    let inner = &phase[10..phase.len() - 1];
                    let (attempt, max) = inner
                        .split_once('/')
                        .and_then(|(a, m)| Some((a.parse::<u32>().ok()?, m.parse::<u32>().ok()?)))
                        .unwrap_or((1, 1));
                    crate::message::ConnectionPhase::Retrying { attempt, max }
                }
                _ => crate::message::ConnectionPhase::Connecting,
            };
            app.stream_message_ended = false;
            app.status = if matches!(cp, crate::message::ConnectionPhase::Streaming) {
                app.resume_streaming_tps();
                app.connection_phase_started = None;
                ProcessingStatus::Streaming
            } else {
                // Start the "suspiciously long" timer when we first enter the
                // connecting group so later round-trips in a turn don't inherit
                // the whole-turn elapsed and immediately render yellow.
                if !matches!(app.status, ProcessingStatus::Connecting(_)) {
                    app.connection_phase_started = Some(Instant::now());
                }
                ProcessingStatus::Connecting(cp)
            };
            eager_stream_redraw
        }
        ServerEvent::StatusDetail { detail } => {
            app.apply_status_detail(detail);
            eager_stream_redraw
        }
        ServerEvent::ServiceTierReported { requested, tier } => {
            // `auto` is an unresolved routing policy, not the tier ultimately
            // used for a response. It can precede a resolved `default` report
            // on every request. Do not turn that into a mismatch, replace a
            // resolved report, or consume an explicit confirmation request.
            if tier == "auto" {
                return false;
            }
            if !app.cost.remote_call.closed {
                app.cost.remote_call.tier = Some(tier.clone());
                if app.cost.remote_call.prior_total.is_some() {
                    app.reprice_remote_call();
                }
            }
            // An older in-flight response must not confirm a newly requested tier.
            if app_mod::service_tier_display_label(requested.as_deref().unwrap_or("default"))
                != app_mod::service_tier_display_label(
                    app.remote_service_tier.as_deref().unwrap_or("default"),
                )
            {
                return false;
            }
            let report = (requested.clone(), tier.clone());
            let pending = std::mem::take(&mut app.remote_service_tier_confirmation_pending);
            if app.remote_reported_service_tier.as_ref() == Some(&report) && !pending {
                return false;
            }
            app.remote_reported_service_tier = Some(report);
            let requested_label = requested.as_deref().unwrap_or("default");
            let matches = requested_label == tier
                || (matches!(requested_label, "priority" | "fast")
                    && matches!(tier.as_str(), "priority" | "fast"))
                || (matches!(requested_label, "off" | "auto" | "default")
                    && matches!(tier.as_str(), "default" | "standard"));
            // Keep the badge current on every report, but only interrupt the
            // transcript when confirming an explicit speed change.
            if pending {
                let message = if matches {
                    format!("Provider reports service tier: {tier}.")
                } else {
                    format!(
                        "Requested {requested_label}, but provider reports {tier}. Requested speed is not confirmed."
                    )
                };
                app.push_display_message(DisplayMessage::system(message.clone()));
                app.set_status_notice(message);
            }
            true
        }
        ServerEvent::TextDone => false,
        ServerEvent::MessageEnd { stop_reason } => {
            // Some providers send their final counters *after* MessageEnd.
            // Until then, never display yesterday's context as this call.
            app.cost.remote_call.message_ended = true;
            if app.cost.remote_call.usage.is_empty() && !app.cost.remote_call.closed {
                app.checkpoint_remote_prompt();
                app.cost.remote_call.missing = true;
                app.withdraw_stream_prompt();
                app.broadcast_stream_usage();
            }
            app.streaming.response_output.finish(stop_reason.as_deref());
            app.pause_streaming_tps(true);
            app.stream_message_ended = true;
            true
        }
        ServerEvent::RetryRollback { attempt, max } => {
            // A transient transport fault interrupted the provider mid-response
            // and the server is retrying the request from the top. The retry is
            // a fresh sample, not a deterministic replay, so all partial output
            // from the aborted attempt must be discarded: the live streaming
            // buffer, in-progress tool calls, and any assistant text already
            // committed to the transcript by a mid-stream ToolStart boundary.
            crate::logging::warn(&format!(
                "Retry rollback (attempt {}/{}): discarding partial streamed output",
                attempt, max
            ));
            app.rollback_streaming_attempt();
            // The partial output is gone, so the retried attempt starts clean.
            app.remote_turn_streamed_output = false;
            remote.clear_pending();
            remote.reset_call_output_tokens_seen();
            app.connection_phase_started = Some(Instant::now());
            app.status = ProcessingStatus::Connecting(crate::message::ConnectionPhase::Retrying {
                attempt,
                max,
            });
            true
        }
        ServerEvent::UpstreamProvider {
            provider,
            model,
            auth_method,
        } => {
            if let Some(model) = model {
                return app.observe_serving_route(provider, &model, auth_method);
            }
            app.upstream_provider = Some(provider);
            true
        }
        ServerEvent::AgentModelsChanged {
            id,
            session_id,
            overrides,
        } => {
            if app.remote_session_id.as_deref().unwrap_or(&app.session.id) != session_id {
                return false;
            }
            app.session.agent_model_overrides = overrides;
            if app.pending_agent_model_request_id == Some(id) {
                app.pending_agent_model_request_id = None;
                app.set_status_notice(if app.agent_models_global_scope {
                    "Agent model saved [global on server]"
                } else {
                    "Agent model saved [session]"
                });
            }
            true
        }
        ServerEvent::BackgroundToolResult { moved, .. } => {
            app.set_status_notice(if moved {
                "Tool signalled to move to background"
            } else {
                "No running tool to move to background"
            });
            true
        }
        ServerEvent::Ack { id } => app.acknowledge_pending_soft_interrupt(id),
        ServerEvent::SoftInterruptsCancelled {
            id,
            cancelled,
            not_queued,
        } => app.finish_soft_interrupt_recovery(id, &cancelled, &not_queued),

        _ => false,
    }
}
