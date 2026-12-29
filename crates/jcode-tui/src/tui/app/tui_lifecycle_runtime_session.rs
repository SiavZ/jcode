// Purpose: Connect configured MCP tools and resume local sessions and interrupted turns.
// Invariants: Recover saved input first and respect reload directives before queuing a continuation.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/tui_lifecycle_runtime_session.rs
// ├── crates/jcode-app-core/src/tool/mcp.rs
// ├── crates/jcode-app-core/src/tool/selfdev/mod.rs
// ├── crates/jcode-base/src/config/cache.rs
// ├── crates/jcode-base/src/mcp/tool.rs
// ├── crates/jcode-base/src/memory/pending.rs
// ├── crates/jcode-base/src/provider/session_restore.rs
// ├── crates/jcode-base/src/session.rs
// ├── crates/jcode-base/src/session/render.rs
// ├── crates/jcode-base/src/side_panel.rs
// ├── crates/jcode-logging/src/events.rs
// ├── crates/jcode-message-types/src/blocks.rs
// ├── crates/jcode-message-types/src/conversation.rs
// ├── crates/jcode-provider-core/src/provider.rs
// ├── crates/jcode-telemetry-core/src/session.rs
// ├── crates/jcode-tui-messages/src/message.rs
// ├── crates/jcode-tui-messages/src/message/rendered.rs
// ├── crates/jcode-tui/src/tui/app.rs
// ├── crates/jcode-tui/src/tui/app/conversation_state/notices.rs
// ├── crates/jcode-tui/src/tui/app/model_context_budget.rs
// ├── crates/jcode-tui/src/tui/app/rewind.rs
// ├── crates/jcode-tui/src/tui/app/runtime_types.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_messages.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_panels.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_startup_input.rs
// ├── crates/jcode-tui/src/tui/app/tui_lifecycle_reload_input.rs
// └── crates/jcode-tui/src/tui/app/window_account/local.rs
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/app/tui_lifecycle_runtime_session.rs
// ├── crates/jcode-tui/src/tui/app/tests/remote_startup_input_01/spawn_restoration.rs
// ├── crates/jcode-tui/src/tui/app/tests/remote_startup_input_03/part_01.rs
// ├── crates/jcode-tui/src/tui/app/tests/window_accounts_local.rs
// └── crates/jcode-tui/src/tui/app/tui_lifecycle_runtime.rs
use super::*;

impl App {
    /// Initialize MCP servers (call after construction)
    pub async fn init_mcp(&mut self) {
        // Always register the MCP management tool so agent can connect servers
        let mcp_tool = crate::tool::mcp::McpManagementTool::new(Arc::clone(&self.mcp_manager))
            .with_registry(self.registry.clone());
        self.registry
            .register("mcp".to_string(), Arc::new(mcp_tool))
            .await;

        let manager = self.mcp_manager.read().await;
        let server_count = manager.config().servers.len();
        if server_count > 0 {
            drop(manager);

            // Log configured servers
            crate::logging::info(&format!("MCP: Found {} server(s) in config", server_count));

            let (successes, failures) = {
                // `connect_all` uses the manager's internal locks. Keep only a
                // read guard here so MCP management reads are not blocked by a
                // slow initialize handshake.
                let manager = self.mcp_manager.read().await;
                let result = manager.connect_all().await.unwrap_or((0, Vec::new()));
                // Cache server names with tool counts
                let servers = manager.connected_servers().await;
                let all_tools = manager.all_tools().await;
                self.mcp_server_names = servers
                    .into_iter()
                    .map(|name| {
                        let count = all_tools.iter().filter(|(s, _)| s == &name).count();
                        (name, count)
                    })
                    .collect();
                result
            };

            // Show connection results
            if successes > 0 {
                let msg = format!("MCP: Connected to {} server(s)", successes);
                crate::logging::info(&msg);
                self.set_status_notice(format!("mcp: {} connected", successes));
            }

            if !failures.is_empty() {
                for (name, error) in &failures {
                    let msg = format!("MCP '{}' failed: {}", name, error);
                    self.push_display_message(DisplayMessage::error(msg));
                }
                if successes == 0 {
                    self.set_status_notice("MCP: all connections failed");
                }
            }

            // Register MCP server tools
            let tools = crate::mcp::create_mcp_tools(Arc::clone(&self.mcp_manager)).await;
            for (name, tool) in tools {
                self.registry.register(name, tool).await;
            }
        }

        // Register self-dev tools if this is a canary session
        if self.session.is_canary {
            self.registry.register_selfdev_tools().await;
        }
    }

    /// Restore a previous session (for hot-reload)
    pub fn restore_session(&mut self, session_id: &str) {
        if let Some(restored) = Self::restore_input_for_reload(session_id) {
            self.apply_restored_reload_input(restored);
        }
        if let Ok(session) = Session::load(session_id) {
            let checked = session.needs_gateway_check();
            if checked {
                let candidate = self.provider.fork();
                if let Err(error) = session.restore_gateway(candidate.as_ref()) {
                    self.push_display_message(DisplayMessage {
                        role: "system".into(),
                        content: error.to_string(),
                        tool_calls: vec![],
                        duration_secs: None,
                        title: None,
                        tool_data: None,
                    });
                    return;
                }
                self.provider = candidate;
            }
            // Count stats before restoring
            let mut user_turns = 0;
            let mut assistant_turns = 0;
            let mut total_chars = 0;

            for item in jcode_tui_messages::display_messages_from_rendered_messages(
                crate::session::render_messages(&session),
            ) {
                if item.role == "user" {
                    user_turns += 1;
                } else if item.role == "assistant" {
                    assistant_turns += 1;
                }
                total_chars += item.content.len();

                self.push_display_message(item);
            }

            // Don't restore provider_session_id - Claude sessions don't persist across
            // process restarts. The messages are restored, so Claude will get full context.
            self.provider_session_id = None;
            self.invalidate_rewind_ui();
            self.session = session;
            self.restore_local_usage();
            crate::memory::sync_injected_memories(
                &self.session.id,
                &self.session.injected_memory_ids(),
            );
            // Clear the saved provider_session_id since it's no longer valid
            self.session.provider_session_id = None;
            let mut restored_model = checked;
            if !checked && let Some(model) = self.session.model.clone() {
                match crate::provider::restore_session_model(
                    self.provider.as_ref(),
                    &model,
                    self.session.provider_key.as_deref(),
                    self.session.route_api_method.as_deref(),
                    self.session.allow_account_failover,
                ) {
                    Err(e) => {
                        self.push_display_message(DisplayMessage {
                            role: "system".to_string(),
                            content: format!("⚠ Failed to restore model '{}': {}", model, e),
                            tool_calls: vec![],
                            duration_secs: None,
                            title: None,
                            tool_data: None,
                        });
                    }
                    Ok(restore) => {
                        self.session.allow_account_failover =
                            self.provider.automatic_account_failover();
                        if let Some(healed) = restore.healed_route {
                            self.session.provider_key = healed.provider_key;
                            self.session.route_api_method = healed.route_api_method;
                        }
                        restored_model = true;
                    }
                }
            }

            let active_model = self.provider.model();
            if restored_model || self.session.model.is_none() {
                self.session.model = Some(active_model.clone());
            }
            // Per-window accounts and the failover toggle live on the
            // session, but only the provider acts on them.
            self.restore_local_window_accounts();
            self.update_context_limit_for_model(&active_model, None);
            // Mark session as active now that it's being used again
            self.session.mark_active();
            self.set_side_panel_snapshot(
                crate::side_panel::snapshot_for_session(session_id).unwrap_or_default(),
            );
            crate::telemetry::begin_resumed_session(self.provider.name(), &active_model);
            crate::logging::info(&format!("Restored session: {}", session_id));

            // Build stats message
            let total_turns = user_turns + assistant_turns;
            let estimated_tokens = total_chars / 4; // Rough estimate: ~4 chars per token
            let stats = if total_turns > 0 {
                format!(
                    " ({} turns, ~{}k tokens)",
                    total_turns,
                    estimated_tokens / 1000
                )
            } else {
                String::new()
            };

            let has_reload_ctx = ReloadContext::peek_for_session(session_id)
                .ok()
                .flatten()
                .is_some();
            let message = format!("Reload complete - continuing.{}", stats);

            // Add success message with stats (only if there's actual content or a reload happened)
            if total_turns > 0 || has_reload_ctx {
                self.push_display_message(DisplayMessage {
                    role: "system".to_string(),
                    content: message,
                    tool_calls: vec![],
                    duration_secs: None,
                    title: None,
                    tool_data: None,
                });
            }

            // Queue an automatic message to notify the AI that reload completed
            let reload_ctx = ReloadContext::load_for_session(session_id).ok().flatten();
            let background_task_note =
                super::super::reload_persisted_background_tasks_note(session_id);
            let directive = ReloadContext::recovery_directive(
                reload_ctx.as_ref(),
                self.was_interrupted_by_reload(),
                &background_task_note,
                Some(total_turns),
            );
            if let Some(directive) = directive {
                let detail = if reload_ctx.is_some() {
                    "restored initiating session after reload"
                } else {
                    "restored interrupted non-initiator session after reload"
                };

                crate::logging::info(&format!(
                    "Queuing reload continuation message ({} chars)",
                    directive.continuation_message.len()
                ));
                ReloadContext::log_recovery_outcome("local_restore", session_id, "resumed", detail);
                self.hidden_queued_system_messages
                    .push(directive.continuation_message);
                // Trigger processing so the queued message gets sent to the LLM.
                // Without this, the local event loop waits for user input since
                // process_queued_messages only runs inside process_turn_with_input.
                self.is_processing = true;
                self.status = ProcessingStatus::Sending;
                self.processing_started = Some(Instant::now());
                self.pending_turn = true;
            } else {
                ReloadContext::log_recovery_outcome(
                    "local_restore",
                    session_id,
                    "skipped",
                    "restored session did not require reload continuation",
                );
            }
        } else {
            crate::logging::error(&format!("Failed to restore session: {}", session_id));

            // Check if this was a reload that failed - inject failure message if so
            if let Ok(Some(ctx)) = ReloadContext::load_for_session(session_id) {
                ReloadContext::log_recovery_outcome(
                    "local_restore",
                    session_id,
                    "failed",
                    "reload context existed but session restore failed",
                );
                let task_info = ctx
                    .task_context
                    .map(|t| format!(" You were working on: {}", t))
                    .unwrap_or_default();

                self.push_display_message(DisplayMessage {
                    role: "system".to_string(),
                    content: format!(
                        "⚠ Reload failed. Session could not be restored. Previous version: {}, Target version: {}.{}\n\
                         Starting fresh session. You may need to re-examine your changes.",
                        ctx.version_before,
                        ctx.version_after,
                        task_info
                    ),
                    tool_calls: vec![],
                    duration_secs: None,
                    title: None,
                    tool_data: None,
                });
            }
        }
    }

    /// Check if the current session was interrupted by a server reload.
    /// Detects two patterns:
    /// 1. Last message is a User ToolResult containing reload interruption text,
    ///    including the non-error self-dev reload handoff marker
    /// 2. Last assistant message ends with "[generation interrupted - server reloading]"
    pub(in crate::tui::app) fn was_interrupted_by_reload(&self) -> bool {
        use crate::message::{ContentBlock, Role};
        let messages = &self.session.messages;
        if messages.is_empty() {
            return false;
        }
        let last = &messages[messages.len() - 1];
        match last.role {
            Role::User => last.content.iter().any(|block| match block {
                ContentBlock::ToolResult {
                    content, is_error, ..
                } => {
                    content == "Reload initiated. Process restarting..."
                        || (is_error.unwrap_or(false)
                            && (content.contains("interrupted by server reload")
                                || content.contains("Skipped - server reloading")))
                }
                _ => false,
            }),
            Role::Assistant => last.content.iter().any(|block| match block {
                ContentBlock::Text { text, .. } => {
                    text.ends_with("[generation interrupted - server reloading]")
                }
                _ => false,
            }),
        }
    }
}
