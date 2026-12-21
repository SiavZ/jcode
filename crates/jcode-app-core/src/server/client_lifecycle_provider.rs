//! Purpose: Dispatch model, account, routing, usage and generation setting requests.
//! Invariants: Respect explicit session targets, busy guards and the negotiated account event capability.
//! Outbound module/file tree:
//! crates/jcode-app-core/src/server/client_lifecycle_provider.rs
//! ├── crates/jcode-app-core/src/server/account_usage.rs
//! ├── crates/jcode-app-core/src/server/client_actions.rs
//! ├── crates/jcode-app-core/src/server/client_lifecycle.rs
//! ├── crates/jcode-app-core/src/server/provider_control.rs
//! ├── crates/jcode-app-core/src/server/request_watchdog.rs
//! ├── crates/jcode-base/src/logging.rs
//! ├── external: anyhow [runtime]
//! └── external: std [runtime]
use super::*;

impl Connection<'_> {
    pub(super) async fn dispatch_provider(&mut self, request: Request) -> Result<Dispatch> {
        match request {
            Request::CycleModel { id, direction } => {
                handle_cycle_model(id, direction, &self.agent, &self.client_event_tx).await;
            }
            Request::RefreshModels { id } => {
                handle_refresh_models(id, &self.provider, &self.agent, &self.client_event_tx).await;
            }
            Request::SetPremiumMode { id, mode } => {
                handle_set_premium_mode(id, mode, &self.agent, &self.client_event_tx).await;
            }
            Request::SetModel { id, model } => {
                self.account_retry = Default::default();
                handle_set_model(id, model, &self.agent, &self.client_event_tx).await;
            }
            Request::SetRoute {
                id,
                selection,
                automatic_failover,
            } => {
                self.account_retry.select(&selection, automatic_failover);
                handle_set_route(
                    id,
                    selection,
                    automatic_failover,
                    &self.agent,
                    &self.client_event_tx,
                )
                .await;
            }
            Request::SetAgentModel {
                id,
                target,
                model,
                global,
            } => {
                let result = if global {
                    crate::server::client_actions::set_global_agent_model(
                        &self.agent,
                        &self.client_session_id,
                        &target,
                        model,
                    )
                    .await
                } else {
                    crate::server::client_actions::set_session_agent_model(
                        &self.agent,
                        &self.client_session_id,
                        &target,
                        model,
                    )
                    .await
                };
                let event = match result {
                    Ok(overrides) => ServerEvent::AgentModelsChanged {
                        id,
                        session_id: self.client_session_id.clone(),
                        overrides,
                    },
                    Err(error) => ServerEvent::Error {
                        id,
                        message: error.to_string(),
                        retry_after_secs: None,
                        server_resumes: false,
                    },
                };
                self.send_event(event);
            }
            Request::SetSubagentModel { id, model } => {
                if reject_if_agent_busy_for_request(
                    id,
                    "set_subagent_model",
                    &self.client_session_id,
                    self.client_is_processing,
                    &self.agent,
                    &self.client_event_tx,
                ) {
                    return Ok(Dispatch::Next);
                }
                handle_set_subagent_model(id, model, &self.agent, &self.client_event_tx).await;
            }
            Request::RunSubagent {
                id,
                prompt,
                subagent_type,
                model,
                session_id,
            } => {
                handle_run_subagent(
                    id,
                    prompt,
                    subagent_type,
                    model,
                    session_id,
                    &self.agent,
                    &self.client_event_tx,
                );
            }
            Request::SetContextCap {
                id,
                max_context_tokens,
                session_id,
            } => {
                let target_agent = self.control.sessions.read().await.get(&session_id).cloned();
                if let Some(target_agent) = target_agent {
                    handle_set_context_cap(
                        id,
                        session_id,
                        max_context_tokens,
                        &target_agent,
                        &self.client_event_tx,
                    )
                    .await;
                } else {
                    if self
                        .client_event_tx
                        .send(ServerEvent::Error {
                            server_resumes: false,
                            id,
                            message: "target session not found".to_string(),
                            retry_after_secs: None,
                        })
                        .is_err()
                    {
                        crate::logging::debug("Client control response receiver disconnected");
                    }
                }
            }
            Request::SetReasoningEffort {
                id,
                effort,
                target_session_id,
            } => {
                if let Some(target_session_id) = target_session_id {
                    let target_agent = {
                        self.control
                            .sessions
                            .read()
                            .await
                            .get(&target_session_id)
                            .cloned()
                    };
                    if let Some(target_agent) = target_agent {
                        handle_set_reasoning_effort(
                            id,
                            effort,
                            &target_agent,
                            &self.client_event_tx,
                        )
                        .await;
                    } else {
                        if self
                            .client_event_tx
                            .send(ServerEvent::ReasoningEffortChanged {
                                id,
                                effort: None,
                                model: None,
                                error: Some(format!(
                                    "target session not found: {target_session_id}"
                                )),
                            })
                            .is_err()
                        {
                            crate::logging::debug("Client control response receiver disconnected");
                        }
                    }
                } else {
                    handle_set_reasoning_effort(id, effort, &self.agent, &self.client_event_tx)
                        .await;
                }
            }
            Request::SetServiceTier { id, service_tier } => {
                handle_set_service_tier(
                    id,
                    service_tier,
                    &self.agent,
                    self.session_control.provider_handle(),
                    &self.client_event_tx,
                )
                .await;
            }
            Request::SetTransport { id, transport } => {
                handle_set_transport(id, transport, &self.agent, &self.client_event_tx).await;
            }
            Request::SetPlanningMode { id, enabled } => {
                if reject_if_agent_busy_for_request(
                    id,
                    "set_planning_mode",
                    &self.client_session_id,
                    self.client_is_processing,
                    &self.agent,
                    &self.client_event_tx,
                ) {
                    return Ok(Dispatch::Next);
                }
                let result = match self.agent.try_lock() {
                    Ok(mut guard) if self.client_session_id.as_str() == guard.session_id() => {
                        guard.set_planning_mode(enabled)
                    }
                    Ok(_) => Err(anyhow::anyhow!(
                        "Planning mode requires the current attached session"
                    )),
                    Err(_) => Err(anyhow::anyhow!(
                        "Session is busy. Cancel the active turn before changing planning mode"
                    )),
                };
                if self
                    .client_event_tx
                    .send(match result {
                        Ok(()) => ServerEvent::Done { id },
                        Err(error) => ServerEvent::Error {
                            id,
                            message: error.to_string(),
                            retry_after_secs: None,
                            server_resumes: false,
                        },
                    })
                    .is_err()
                {
                    crate::logging::debug("Client control response receiver disconnected");
                }
            }
            Request::SetCompactionMode { id, mode } => {
                handle_set_compaction_mode(id, mode, &self.agent, &self.client_event_tx).await;
            }
            Request::NotifyAuthChanged {
                id,
                provider: provider_hint,
                auth,
                prefer_strongest,
            } => {
                handle_notify_auth_changed(
                    id,
                    provider_hint,
                    auth,
                    prefer_strongest,
                    &self.provider,
                    self.control.provider_template,
                    self.control.sessions,
                    &self.client_session_id,
                    &self.agent,
                    &self.client_event_tx,
                )
                .await;
            }
            Request::SwitchAnthropicAccount { id, label } => {
                handle_switch_anthropic_account(
                    id,
                    label,
                    &self.agent,
                    &self.client_event_tx,
                    self.supports_session_accounts
                        .load(std::sync::atomic::Ordering::Relaxed),
                )
                .await;
            }
            Request::SwitchOpenAiAccount { id, label } => {
                handle_switch_openai_account(
                    id,
                    label,
                    &self.agent,
                    &self.client_event_tx,
                    self.supports_session_accounts
                        .load(std::sync::atomic::Ordering::Relaxed),
                )
                .await;
            }
            Request::SetSessionAccount {
                id,
                provider,
                label,
            } => {
                handle_set_session_account_request(
                    id,
                    provider,
                    label,
                    &self.agent,
                    &self.client_event_tx,
                    self.supports_session_accounts
                        .load(std::sync::atomic::Ordering::Relaxed),
                )
                .await;
            }
            Request::SetDefaultAccount {
                id,
                provider,
                label,
            } => {
                handle_set_default_account(
                    id,
                    provider,
                    label,
                    &self.agent,
                    &self.client_event_tx,
                    self.supports_session_accounts
                        .load(std::sync::atomic::Ordering::Relaxed),
                )
                .await;
            }
            Request::SetAccountFailover { id, enabled } => {
                handle_set_account_failover(id, enabled, &self.agent, &self.client_event_tx).await;
            }
            Request::ReplaceSessionAccountIdentity {
                id,
                provider,
                label,
                old_identity,
                new_identity,
            } => {
                handle_replace_session_account_identity(
                    id,
                    provider,
                    label,
                    old_identity,
                    new_identity,
                    &self.agent,
                    &self.client_event_tx,
                    self.supports_session_accounts
                        .load(std::sync::atomic::Ordering::Relaxed),
                )
                .await;
            }
            Request::AccountUsage { id, recovery } => {
                crate::server::account_usage::request_for_session(
                    id,
                    self.client_event_tx.clone(),
                    &self.agent,
                    recovery,
                );
            }
            Request::InvalidateOpenAiUsage { id, account_label } => {
                handle_invalidate_openai_usage(id, account_label, &self.client_event_tx).await;
            }
            Request::InvalidateAnthropicUsage { id, account_label } => {
                handle_invalidate_anthropic_usage(id, account_label, &self.client_event_tx).await;
            }

            _ => unreachable!("only provider requests are dispatched here"),
        }
        Ok(Dispatch::Handled)
    }
}
