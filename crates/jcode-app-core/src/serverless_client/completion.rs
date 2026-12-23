// Purpose: Bind native execution and inference, submit the turn and forward progress.
// Invariants: Capture route identity before waiting and restore every unconfirmed interleave on exit.
// Outbound module/file tree:
// crates/jcode-app-core/src/serverless_client/completion.rs
// ├── crates/jcode-app-core/src/jarvis_voice.rs
// ├── crates/jcode-app-core/src/serverless_client.rs
// ├── crates/jcode-app-core/src/serverless_client/conversation.rs
// ├── crates/jcode-app-core/src/serverless_client/credential_lifecycle.rs
// ├── crates/jcode-app-core/src/serverless_client/exact_route.rs
// ├── crates/jcode-app-core/src/serverless_client/exec_worker.rs
// ├── crates/jcode-app-core/src/serverless_client/handoff.rs
// ├── crates/jcode-app-core/src/serverless_client/inference.rs
// ├── crates/jcode-app-core/src/serverless_client/interleaves.rs
// ├── crates/jcode-app-core/src/serverless_client/live_relay.rs
// ├── crates/jcode-app-core/src/serverless_client/mobile_relay.rs
// ├── crates/jcode-app-core/src/serverless_client/routing_catalog.rs
// ├── crates/jcode-app-core/src/serverless_client_helpers_02.rs
// ├── crates/jcode-app-core/src/tool/inline_html.rs
// ├── crates/jcode-app-core/src/tool/sdk.rs
// ├── crates/jcode-base/src/config.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/message.rs
// ├── crates/jcode-base/src/provider/mod.rs
// ├── crates/jcode-base/src/todo.rs
// ├── crates/jcode-provider-core/src/failover.rs
// ├── crates/jcode-serverless/src/gateway.rs
// ├── crates/jcode-telemetry-core/src/lib.rs
// ├── external: anyhow [runtime]
// ├── external: std [runtime]
// └── external: tokio [runtime]
// Inbound consuming file tree:
// crates/jcode-app-core/src/serverless_client/completion.rs
// ├── crates/jcode-app-core/src/serverless_client.rs
// ├── crates/jcode-app-core/src/serverless_client/cancellation.rs
// ├── crates/jcode-app-core/src/serverless_client/conversation/tests.rs
// ├── crates/jcode-app-core/src/serverless_client/gateway_provider.rs
// ├── crates/jcode-app-core/src/serverless_client/handoff/lookup_tests.rs
// ├── crates/jcode-app-core/src/serverless_client/handoff_tests.rs
// ├── crates/jcode-app-core/src/serverless_client/inference/tests.rs
// ├── crates/jcode-app-core/src/serverless_client/interactive.rs
// ├── crates/jcode-app-core/src/serverless_client/progress_tests.rs
// └── crates/jcode-app-core/src/serverless_client_tests.rs
use super::*;

impl ServerlessGatewayProvider {
    pub(super) async fn complete_turn(
        &self,
        messages: &[crate::message::Message],
        tools: &[crate::message::ToolDefinition],
        _system: &str,
    ) -> Result<crate::provider::EventStream> {
        use crate::message::StreamEvent;
        let (prompt, mut context) = conversation::prepare_turn(messages, _system)?;
        if let Some(local) = &self.inference {
            context.route = Some(inference::worker_turn_route(local.as_ref())?);
        }
        // Bind the stream to the selected route before any await. A later call
        // or route switch can invalidate it even during grant/worker setup.
        use live_relay::RelayItem;
        let (tx, rx) = tokio::sync::mpsc::channel::<RelayItem>(128);
        let (mut selection, stream, worker) = {
            let selected = self.lock_selection();
            if let Some(local) = &self.inference {
                let (stream, models, measured) = live_relay::worker_stream(self, rx);
                (selected.clone(), stream, Some((local, models, measured)))
            } else {
                let stream = live_relay::serving_stream(self, &selected.provider, rx);
                (selected.clone(), stream, None)
            }
        };
        context.feedback_enabled = crate::telemetry::is_enabled();
        context.submitting_client_env = Some(self.execution.client_env.to_string());
        context.worker_owns_loop = self.inference.as_ref().is_some_and(|p| p.owns_agent_loop());
        context.worker_handles_tools = self
            .inference
            .as_ref()
            .is_some_and(|p| p.handles_tools_internally());
        let first_turn = !messages
            .iter()
            .any(|m| m.role == crate::message::Role::Assistant);
        context.allow_account_failover = selection.allow_account_failover
            && crate::config::Config::load()
                .provider
                .same_provider_account_failover;
        if self.inference.is_none() && selection.provider == "openai" {
            context.allow_model_fallback = Some(selection.allow_model_fallback);
        }
        context.retry_recoverable_rate_limits = selection.provider == "openai"
            || (selection.provider == "anthropic"
                && crate::config::config()
                    .provider
                    .anthropic_retry_recoverable_rate_limits);
        let grant = self.grant.clone();
        let grant_lifecycle = self.grant_lifecycle.clone();
        // Application affinity is bound by set_session_id. A provider resume token
        // is not a local session id and must never select an execution workspace.
        let execution = self.execution.clone();
        let (sid, generation) = execution.session_binding();
        // The gateway builds its own definitions. Forward only the capability
        // from the issuing task, after the local tool policy has filtered it.
        context.supports_inline_html = crate::tool::inline_html::enabled(&sid)
            && tools
                .iter()
                .any(|tool| tool.name == crate::tool::inline_html::NAME);
        context.jarvis = crate::tool::sdk::config(&sid)
            .as_ref()
            .and_then(crate::jarvis_voice::mode);
        let binding = worker.map(|(local, models, measured)| {
            (inference::Binding::new(&sid, local, models), measured)
        });
        context.inference_binding = binding.as_ref().map(|(b, _)| b.0.clone());
        // Stream turn events, with progress snapshots only for legacy gateways.
        let gateway_url = self.gateway_url.clone();
        let interleaves = self
            .interrupts
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
            .map(InterleaveForwarder::new);
        tokio::spawn(async move {
            let _heartbeat = mobile_relay::heartbeat();
            let interleaves_fwd = interleaves.clone();
            let (progress_tx, mut progress_rx) = live_relay::progress_channel();
            let forward_tx = tx.clone();
            let streamed = std::sync::Arc::new(std::sync::Mutex::new(LiveRelay::default()));
            let streamed_fwd = std::sync::Arc::clone(&streamed);
            let execution_fwd = std::sync::Arc::clone(&execution);
            let local_session = sid.clone();
            let forward = tokio::spawn(async move {
                while let Some(p) = progress_rx.recv().await {
                    execution_fwd.observe_execution(generation, &p);
                    if matches!(p, Progress::Handoff)
                        && forward_tx.send(RelayItem::Reset).await.is_err()
                    {
                        return;
                    }
                    let events = streamed_fwd
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .progress(p, &local_session);
                    for event in events {
                        if let (
                            Some(fwd),
                            StreamEvent::SoftInterruptRelayed {
                                content,
                                display_role,
                                client_ids,
                            },
                        ) = (&interleaves_fwd, &event)
                        {
                            fwd.confirm(content, display_role.as_deref(), client_ids);
                        }
                        if forward_tx.send(RelayItem::Event(Ok(event))).await.is_err() {
                            return;
                        }
                    }
                }
            });
            let outcome = async {
                if context.inference_binding.is_none() {
                    routing_catalog::reconcile_openai_default(&mut selection, first_turn).await;
                    if context.allow_account_failover
                        && !mobile_relay::read_only()
                        && routing_catalog::restrict_model_denials(
                            &mut selection,
                            &Self::vault_provider_keys(),
                        )
                    {
                        context.allow_account_failover = false;
                    }
                    context.route = selection.route.take();
                }
                context.reasoning_effort = selection.reasoning_effort.take();
                let native = NativeTurn {
                    execution: &execution,
                    generation,
                    grant_lifecycle: grant_lifecycle.as_ref(),
                    progress: &progress_tx,
                    interleaves: interleaves.as_ref(),
                };
                let first = send_turn_detailed(
                    &gateway_url,
                    &sid,
                    &grant,
                    &selection.provider,
                    &prompt,
                    Some(context.clone()),
                    Some(&native),
                )
                .await;
                match first {
                    // Another client of the same account replaced the tenant's vault
                    // snapshot. Re-upload this machine's current accounts once and retry,
                    // instead of asking the user to restart `jcode --serverless`.
                    Err(error)
                        if context.inference_binding.is_none()
                            && !mobile_relay::read_only()
                            && is_missing_vault_account(&error) =>
                    {
                        let _ = tx.send(RelayItem::Event(Ok(StreamEvent::StatusDetail {
                            detail:
                                "Message received. Checking the selected account before retrying…"
                                    .into(),
                        }))).await;
                        crate::logging::warn(
                            "serverless: selected account missing from vault; checking local accounts",
                        );
                        reupload_local_vault(&gateway_url, &selection.provider, Some((&context, &grant)))
                            .await
                            .map_err(|reupload| {
                                if reupload.to_string() == NO_LOCAL_PROVIDER_ACCOUNT || is_missing_vault_account(&reupload) {
                                    return reupload;
                                }
                                reupload.context(format!("{MISSING_VAULT_ACCOUNT} Automatic account sync failed. Check /login before sending again."))
                            })?;
                        let _ = tx
                            .send(RelayItem::Event(Ok(StreamEvent::StatusDetail {
                                detail: "Account synced. Retrying your message once…".into(),
                            })))
                            .await;
                        send_turn_detailed(
                            &gateway_url,
                            &sid,
                            &grant,
                            &selection.provider,
                            &prompt,
                            Some(context),
                            Some(&native),
                        )
                        .await
                    }
                    other => other,
                }
            };
            // Dropping the stream (Stop, shutdown) abandons the request, as
            // dropping the old awaited future did.
            let outcome = tokio::select! {
                biased;
                _ = tx.closed() => {
                    forward.abort();
                    if let Some(fwd) = &interleaves {
                        fwd.restore_unconfirmed();
                    }
                    return;
                }
                outcome = outcome => outcome,
            };
            drop(progress_tx);
            if forward.await.is_err() {
                // Never log the panic payload: the task handles private turn text.
                crate::logging::warn("Hosted turn progress task ended unexpectedly");
            }
            // Interleaves the remote loop never reached go back to the local
            // queue and run as the next turn, as before forwarding existed.
            if let Some(fwd) = &interleaves {
                fwd.restore_unconfirmed();
            }
            match outcome {
                Ok(result) => {
                    live_relay::finish(&tx, result, &selection.provider, &streamed, binding).await;
                }
                Err(error) => {
                    if tx.send(RelayItem::Event(Err(error))).await.is_err() {
                        crate::logging::debug("Hosted turn stopped before error delivery");
                    }
                }
            }
        });
        Ok(stream)
    }
}

/// Execute a single turn on `POST /v1/sessions/<session_id>/turn`.
pub async fn send_turn(
    gateway_url: &str,
    session_id: &str,
    grant: &str,
    provider: &str,
    prompt: &str,
) -> Result<String> {
    send_turn_with_context(gateway_url, session_id, grant, provider, prompt, None).await
}

/// Execute a turn with native history, system override, and current attachments.
pub async fn send_turn_with_context(
    gateway_url: &str,
    session_id: &str,
    grant: &str,
    provider: &str,
    prompt: &str,
    context: Option<jcode_serverless::gateway::TurnContext>,
) -> Result<String> {
    // Only the native provider owns a live, session-bound inference worker.
    anyhow::ensure!(
        !provider.trim().eq_ignore_ascii_case("worker"),
        jcode_provider_core::failover::MISSING_PROVIDER
    );
    send_turn_detailed(
        gateway_url,
        session_id,
        grant,
        provider,
        prompt,
        context,
        None,
    )
    .await
    .map(|result| result.response)
}

pub(super) fn turn_plan_title(session_id: &str) -> Option<String> {
    // Session IDs can be supplied by the CLI and the todo store uses them as
    // filenames. Only look up IDs accepted by the gateway.
    if !jcode_serverless::gateway::valid_session_id(session_id) {
        return None;
    }
    bounded_plan_title(
        crate::todo::load_plan(session_id)
            .map_or_else(
                |error| {
                    crate::logging::warn(&format!("Turn plan title unavailable: {error}"));
                    None
                },
                Some,
            )?
            .title
            .as_deref(),
    )
}

/// Like [`send_turn_with_context`], also returning the gateway's display-only
/// serving account and model, when available.
pub(super) async fn send_turn_detailed(
    gateway_url: &str,
    session_id: &str,
    grant: &str,
    provider: &str,
    prompt: &str,
    context: Option<jcode_serverless::gateway::TurnContext>,
    native: Option<&NativeTurn<'_>>,
) -> Result<handoff::FinishedTurn> {
    let request = jcode_serverless::gateway::TurnRequest {
        prompt: prompt.to_string(),
        plan_title: turn_plan_title(session_id),
        provider: provider.to_string(),
        context,
    };
    handoff::submit(gateway_url, session_id, grant, request, native).await
}
