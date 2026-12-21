// Purpose: Assemble model, cache, account, workspace and swarm information for the sidebar.
// Invariants: Keep replay facts historical and avoid duplicating task rows already rendered in the pinned band.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/tui_state_widget.rs
// ├── crates/jcode-base/src/background.rs
// ├── crates/jcode-base/src/config/cache.rs
// ├── crates/jcode-base/src/usage/remote_accounts.rs
// ├── crates/jcode-config-types/src/display_modes.rs
// ├── crates/jcode-protocol/src/swarm_status.rs
// ├── crates/jcode-provider-core/src/provider.rs
// ├── crates/jcode-tui-mermaid/src/mermaid_active.rs
// ├── crates/jcode-tui-render/src/swarm_gallery/member.rs
// ├── crates/jcode-tui/src/tui/app.rs
// ├── crates/jcode-tui/src/tui/app/helpers.rs
// ├── crates/jcode-tui/src/tui/app/helpers/git_cache.rs
// ├── crates/jcode-tui/src/tui/app/helpers/widget_cache.rs
// ├── crates/jcode-tui/src/tui/app/misc_ui/throughput.rs
// ├── crates/jcode-tui/src/tui/app/model_context_budget.rs
// ├── crates/jcode-tui/src/tui/app/observe.rs
// ├── crates/jcode-tui/src/tui/app/replay/events.rs
// ├── crates/jcode-tui/src/tui/app/runtime_types.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_messages_tasks.rs
// ├── crates/jcode-tui/src/tui/app/tui_lifecycle_runtime.rs
// ├── crates/jcode-tui/src/tui/app/tui_state_context.rs
// ├── crates/jcode-tui/src/tui/app/tui_state_identity.rs
// ├── crates/jcode-tui/src/tui/app/tui_state_inline_swarm.rs
// ├── crates/jcode-tui/src/tui/app/tui_state_session.rs
// ├── crates/jcode-tui/src/tui/app/tui_state_snapshot_policy.rs
// ├── crates/jcode-tui/src/tui/app/tui_state_widget_usage.rs
// ├── crates/jcode-tui/src/tui/app/window_account.rs
// ├── crates/jcode-tui/src/tui/cloud_git.rs
// ├── crates/jcode-tui/src/tui/cloud_status.rs
// ├── crates/jcode-tui/src/tui/info_widget_data.rs
// └── crates/jcode-tui/src/tui/info_widget_snapshots.rs
use super::*;

impl App {
    pub(super) fn widget_usage_info(
        &self,
        route: WidgetRouteInfo,
        auth_method: crate::tui::info_widget::AuthMethod,
    ) -> Option<crate::tui::info_widget::UsageInfo> {
        let mut info = self.widget_usage_info_inner(route, auth_method)?;
        if self.is_remote && !self.is_replay && !info.available && !info.limit_reached {
            use crate::tui::info_widget::UsageProvider;
            let provider = match info.provider {
                UsageProvider::OpenAI => Some("openai"),
                UsageProvider::Anthropic => Some("claude"),
                _ => None,
            };
            if let Some(provider) = provider
                && let Some(label) = remote_oauth_account_label(
                    self.remote_provider_oauth_account_label.as_deref(),
                    self.remote_credential_route_hint(),
                )
                && let Some(snapshot) = crate::tui::ui::header::startup_limits::for_overview(
                    provider,
                    label,
                    self.remote_provider_oauth_email
                        .as_ref()
                        .map(|email| email.as_str()),
                )
            {
                info = remote_oauth_widget_usage(
                    info.provider,
                    Some(&snapshot),
                    false,
                    info.output_tps,
                );
                info.account_hint = Some("cached".into());
                return Some(info);
            }
        }
        if matches!(
            info.provider,
            crate::tui::info_widget::UsageProvider::OpenAI
                | crate::tui::info_widget::UsageProvider::Anthropic
        ) && let Some(hint) = self.widget_account_hint(route.provider)
        {
            info.account_hint = Some(hint);
        }
        Some(info)
    }
    pub(super) fn view_info_widget_data(&self) -> crate::tui::info_widget::InfoWidgetData {
        if self.is_replay {
            // Replay has no historical snapshots for account quotas, repository
            // status, cloud status, or prompt sizing. Unknown is not today's
            // value, and cumulative token totals are not the current context.
            // Exporter-recorded cumulative cost is a historical fact, unlike
            // quotas or context size, so it may be shown.
            let usage_info = self
                .replay_facts()
                .and_then(|f| f.cost_usd)
                .filter(|c| c.is_finite() && *c >= 0.0)
                .map(|cost| crate::tui::info_widget::UsageInfo {
                    provider: crate::tui::info_widget::UsageProvider::CostBased,
                    available: true,
                    total_cost: cost as f32,
                    tokens_partial: self
                        .replay_facts()
                        .is_none_or(|f| f.input_tokens.is_none() || f.output_tokens.is_none()),
                    input_tokens: self
                        .replay_facts()
                        .and_then(|f| f.input_tokens)
                        .unwrap_or(0),
                    output_tokens: self
                        .replay_facts()
                        .and_then(|f| f.output_tokens)
                        .unwrap_or(0),
                    ..Default::default()
                })
                .or_else(|| {
                    let (input_tokens, output_tokens) = self.observed_session_tokens();
                    (self.cost.priced
                        || input_tokens > 0
                        || output_tokens > 0
                        || self.session_tokens_partial())
                    .then(|| crate::tui::info_widget::UsageInfo {
                        provider: crate::tui::info_widget::UsageProvider::CostBased,
                        available: self.cost.priced && self.cost.price_available(),
                        total_cost: self.cost.total_cost as f32,
                        tokens_partial: self.session_tokens_partial(),
                        input_tokens,
                        output_tokens,
                        ..Default::default()
                    })
                });
            return crate::tui::info_widget::InfoWidgetData {
                model: self.session.model.clone(),
                provider_name: self.remote_provider_name.clone(),
                session_name: self.session.short_name.clone(),
                working_dir: self.session.working_dir.clone(),
                reasoning_effort: self.session.reasoning_effort.clone(),
                usage_info,
                historical_context: true,
                ..Default::default()
            };
        }
        let context_snapshot = self.view_context_snapshot();
        let context_info = if let Some(context_info) = context_snapshot.info.clone() {
            (context_info.total_chars > 0).then_some(context_info)
        } else {
            None
        };

        let uses_remote_widget_metadata = self.is_remote || self.is_replay_runtime();
        let (
            model,
            reasoning_effort,
            service_tier,
            native_compaction_mode,
            native_compaction_threshold_tokens,
        ) = if uses_remote_widget_metadata {
            (
                self.remote_provider_model.clone(),
                self.remote_reasoning_effort.clone(),
                self.remote_service_tier.clone(),
                None,
                None,
            )
        } else {
            (
                Some(self.provider.model()),
                self.provider.reasoning_effort(),
                self.provider.service_tier(),
                self.provider.native_compaction_mode(),
                self.provider.native_compaction_threshold_tokens(),
            )
        };

        let (session_count, client_count) = if self.is_remote {
            (Some(self.remote_sessions.len()), None)
        } else {
            (None, None)
        };
        let session_name = self.view_session_display_name().map(|name| {
            if let Some(ref srv) = self.remote_server_short_name {
                format!("{} {}", srv, name)
            } else {
                name
            }
        });

        // Gather swarm info
        let swarm_info = if self.swarm_enabled {
            let subagent_status = self.subagent_status.clone();
            let mut members: Vec<crate::protocol::SwarmMemberStatus> = Vec::new();
            let (session_count, client_count, session_names, has_activity) = if self.is_remote {
                // The compact swarm widget renders at most three rows. Keep the
                // complete snapshot in `remote_swarm_members`, but do not clone
                // every historical member (including large detail/todo payloads)
                // on every frame just to discard almost all of them below.
                let has_members = !self.remote_swarm_members.is_empty();
                let session_names = if has_members {
                    Vec::new()
                } else {
                    self.remote_sessions.iter().take(3).cloned().collect()
                };
                members = self.remote_swarm_members.iter().take(3).cloned().collect();
                let session_count = if has_members {
                    self.remote_swarm_members.len()
                } else {
                    self.remote_sessions.len()
                };
                let has_activity = self
                    .remote_swarm_members
                    .iter()
                    .any(|m| m.status != "ready" || m.detail.is_some());
                (
                    session_count,
                    self.remote_client_count,
                    session_names,
                    has_activity,
                )
            } else {
                let (status, detail) = match &self.status {
                    ProcessingStatus::Idle => ("ready".to_string(), None),
                    ProcessingStatus::Sending => {
                        ("running".to_string(), Some("sending".to_string()))
                    }
                    ProcessingStatus::Connecting(phase) => {
                        ("running".to_string(), Some(phase.to_string()))
                    }
                    ProcessingStatus::Thinking(_) => ("thinking".to_string(), None),
                    ProcessingStatus::Streaming => {
                        ("running".to_string(), Some("streaming".to_string()))
                    }
                    ProcessingStatus::WaitingForNetwork { listener } => {
                        ("waiting_network".to_string(), Some(listener.clone()))
                    }
                    ProcessingStatus::RunningTool(name) => {
                        ("running".to_string(), Some(format!("tool: {}", name)))
                    }
                };
                let detail = subagent_status.clone().or(detail);
                let has_activity = status != "ready" || detail.is_some();
                if has_activity {
                    members.push(crate::protocol::SwarmMemberStatus {
                        session_id: self.session.id.clone(),
                        friendly_name: Some(self.session.display_name().to_string()),
                        status,
                        detail,
                        task_label: None,
                        role: None,
                        is_headless: Some(false),
                        live_attachments: Some(1),
                        status_age_secs: Some(0),
                        output_tail: None,
                        report_back_to_session_id: None,
                        todo_progress: None,
                        todo_items: Vec::new(),
                        runtime: crate::protocol::SwarmMemberRuntime::default(),
                    });
                }
                (
                    1,
                    None,
                    vec![self.session.display_name().to_string()],
                    has_activity,
                )
            };

            // Dock data: the agents this session actually manages (spawn
            // subtree) and the shared panel selection/focus.
            // This is what the SwarmStatus widget renders. Computed outside
            // the activity gate: managing agents is itself "interesting".
            let managed_members = self.view_inline_swarm_members();

            // Only show if there's something interesting
            if has_activity
                || session_count > 1
                || client_count.is_some()
                || !managed_members.is_empty()
            {
                Some(crate::tui::info_widget::SwarmInfo {
                    session_count,
                    subagent_status,
                    client_count,
                    session_names,
                    members,
                    selected: if managed_members.is_empty() {
                        0
                    } else {
                        self.swarm_panel_selected
                            .min(managed_members.len().saturating_sub(1))
                    },
                    focused: self.swarm_panel_focused,
                    spinner_frame: (self.view_animation_elapsed()
                        * jcode_tui_render::swarm_gallery::STRIP_SPINNER_FPS)
                        as usize,
                    managed_members,
                })
            } else {
                None
            }
        } else {
            None
        };

        // Session-scoped task rows already have compact rows in the pinned
        // band. Keep the overview fallback for local tasks that have not yet
        // produced session events, without showing the same tasks twice.
        let background_info = if !self.background_task_rows_ref().is_empty() {
            None
        } else {
            let bg_manager = crate::background::global();
            let (running_count, running_tasks, progress) = bg_manager.running_snapshot();
            let rows = self.background_task_rows_ref().to_vec();

            if running_count > 0 || !rows.is_empty() {
                Some(crate::tui::info_widget::BackgroundInfo {
                    running_count,
                    running_tasks,
                    progress_summary: progress.as_ref().map(|progress| progress.label.clone()),
                    progress_detail: progress
                        .as_ref()
                        .and_then(|progress| progress.detail.clone()),
                    memory_agent_active: false,
                    memory_agent_turns: 0,
                    rows,
                })
            } else {
                None
            }
        };

        let route = self.widget_route_info(model.as_deref());
        let auth_method = self.widget_auth_method(route);
        let usage_info = self.widget_usage_info(route, auth_method);
        let window_account = self.widget_window_account(auth_method);

        let tokens_per_second = if matches!(self.status, ProcessingStatus::Streaming) {
            self.compute_streaming_tps()
        } else {
            None
        };

        let history_cache = self.remote_token_usage_totals;
        let history_prompt = history_cache
            .map_or(Some(0), |usage| usage.cache_prompt_tokens)
            .filter(|_| !self.token_accounting.cache_prompt_incomplete);
        let history_read = history_cache.map_or(0, |usage| usage.cache_read_input_tokens);
        let history_write = history_cache.map_or(0, |usage| usage.cache_creation_input_tokens);
        let history_input = history_cache.map_or(0, |usage| usage.cache_reported_input_tokens);
        let cache_hit_info = (self.token_accounting.total_cache_prompt_tokens > 0
            || history_cache.is_some())
        .then_some(())
        .and_then(|()| {
            Some(crate::tui::info_widget::CacheHitInfo {
                prompt_tokens: history_prompt.and_then(|prompt| {
                    prompt.checked_add(self.token_accounting.total_cache_prompt_tokens)
                }),
                last_prompt_tokens: self.token_accounting.last_cache_prompt_tokens,
                reported_input_tokens: history_input
                    .checked_add(self.token_accounting.total_cache_reported_input_tokens)?,
                read_tokens: history_read
                    .checked_add(self.token_accounting.total_cache_read_tokens)?,
                creation_tokens: history_write
                    .checked_add(self.token_accounting.total_cache_creation_tokens)?,
                // History has no optimal denominator, so the yield uses live-only
                // reads against live-only optimal input. An incomplete prompt
                // total hides it, as it hides the hit rate (upstream).
                optimal_input_tokens: if history_prompt.is_some() {
                    self.token_accounting.total_cache_optimal_input_tokens
                } else {
                    0
                },
                optimal_read_tokens: Some(self.token_accounting.total_cache_optimal_read_tokens),
                last_reported_input_tokens: self.token_accounting.last_cache_reported_input_tokens,
                last_read_tokens: self.token_accounting.last_cache_read_tokens,
                last_creation_tokens: self.token_accounting.last_cache_creation_tokens,
                last_optimal_input_tokens: self.token_accounting.last_cache_optimal_input_tokens,
                miss_attributions: self
                    .kv_cache
                    .kv_cache_miss_samples
                    .iter()
                    .rev()
                    .map(|sample| crate::tui::info_widget::CacheMissAttribution {
                        turn_number: sample.turn_number,
                        call_index: sample.call_index,
                        missed_tokens: sample.missed_tokens,
                        reason: sample.reason.label().to_string(),
                    })
                    .collect(),
            })
        });

        // Get active mermaid diagrams - only for margin mode (pinned mode uses dedicated pane)
        let diagrams = if self.diagram_mode == crate::config::DiagramDisplayMode::Margin {
            crate::tui::mermaid::get_active_diagrams()
        } else {
            Vec::new()
        };

        let workspace_rows = if self.workspace_client.is_enabled() {
            let session_id = if self.is_remote {
                self.remote_session_id.as_deref()
            } else {
                Some(self.session.id.as_str())
            };
            self.workspace_client
                .visible_rows(5, session_id, self.is_processing)
        } else {
            Vec::new()
        };

        let workspace_animation_tick = self.app_started.elapsed().as_millis() as u64 / 180;

        let compaction_info = if !self.is_remote && self.provider.uses_jcode_compaction() {
            let compaction = self.registry.compaction();
            compaction.try_read().ok().and_then(|manager| {
                let compacted_messages = manager.compacted_count();
                let summary_chars = manager.summary_chars();
                let is_compacting = manager.is_compacting();
                (is_compacting || compacted_messages > 0 || summary_chars > 0).then(|| {
                    crate::tui::info_widget::CompactionInfo {
                        is_compacting,
                        compacted_messages,
                        active_messages: manager.active_messages_count(),
                        summary_chars,
                        mode: manager.mode().as_str().to_string(),
                    }
                })
            })
        } else {
            None
        };

        crate::tui::info_widget::InfoWidgetData {
            startup_runtime_pending: self.is_remote && self.remote_startup_phase.is_some(),
            startup_usage_pending: startup_usage_slot_pending(
                self.is_remote,
                self.remote_startup_phase.is_some(),
                crate::usage::remote_account_usage_received(),
            ),
            context_info,
            context_info_stale: !context_snapshot.fresh,
            historical_context: false,
            queue_mode: Some(self.queue_mode),
            context_limit: Some(self.context_limit as usize),
            model,
            reasoning_effort,
            service_tier: if !self.is_remote {
                service_tier
            } else {
                service_tier
                    .or_else(|| {
                        (self.remote_service_tier_confirmation_pending
                            || self.remote_reported_service_tier.as_ref().is_some_and(
                                |(sent, tier)| {
                                    sent.is_none()
                                        && super::super::service_tier_display_label(tier)
                                            != "Standard"
                                },
                            ))
                        .then(|| "default".to_string())
                    })
                    .map(|requested| {
                        let label = super::super::service_tier_display_label(&requested);
                        match self.remote_reported_service_tier.as_ref() {
                            Some((sent, reported))
                                if super::super::service_tier_display_label(
                                    sent.as_deref().unwrap_or("default"),
                                ) == label =>
                            {
                                if super::super::service_tier_display_label(reported) == label {
                                    requested
                                } else {
                                    // Keep the raw report: a generic `default`
                                    // response tier is not a throughput measurement.
                                    format!("{reported} ← {label}")
                                }
                            }
                            _ => format!("{label} ?"),
                        }
                    })
            },
            native_compaction_mode,
            native_compaction_threshold_tokens,
            session_count,
            session_name,
            working_dir: self.session.working_dir.clone(),
            original_working_dir: self.session.original_working_dir.clone(),
            client_count,
            // Memory remains available through commands and tools, but no longer
            // occupies a dedicated info widget.
            memory_info: None,
            swarm_info,
            background_info,
            usage_info,
            usage_display_used: crate::config::config().display.usage_display_used(),
            tokens_per_second,
            provider_name: if uses_remote_widget_metadata {
                self.remote_provider_name
                    .clone()
                    .or_else(|| Some(self.provider.display_name()))
            } else {
                Some(self.provider.display_name())
            },
            auth_method,
            upstream_provider: self.upstream_provider.clone(),
            connection_type: self.connection_type.clone(),
            diagrams,
            workspace_rows,
            workspace_animation_tick,
            ambient_info: gather_ambient_info(crate::config::config().ambient.enabled),
            observed_context_tokens: self.current_stream_context_tokens(),
            cache_hit_info,
            compaction_info,
            is_compacting: if !self.is_remote && self.provider.uses_jcode_compaction() {
                let compaction = self.registry.compaction();
                compaction
                    .try_read()
                    .map(|m| m.is_compacting())
                    .unwrap_or(false)
            } else {
                false
            },
            git_info: gather_git_info(),
            cloud_info: crate::tui::cloud_status::gather(self.view_current_session_id()),
            cloud_connection: self.remote_startup_phase.as_ref().map(|phase| match phase {
                super::super::RemoteStartupPhase::Reconnecting { .. } => "Reconnecting".to_string(),
                _ => "Connecting".to_string(),
            }),
            cloud_working: self.is_processing,
            dual_git_info: crate::tui::cloud_git::gather(),
            agent_edited: self.agent_edited_paths(),
            window_account,
        }
    }
}
