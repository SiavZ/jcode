// Purpose: Scan provider history for missing tool results and recover a session without broken tool exchanges.
// Invariants: Reset the scan cursor when history shrinks and exclude work still in flight from repair.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/conversation_state/recovery.rs
// ├── crates/jcode-app-core/src/tool/inflight.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/session.rs
// ├── crates/jcode-base/src/session/messages.rs
// ├── crates/jcode-base/src/side_panel.rs
// ├── crates/jcode-message-types/src/blocks.rs
// ├── crates/jcode-message-types/src/conversation.rs
// ├── crates/jcode-session-types/src/lib.rs
// ├── crates/jcode-tui-messages/src/message.rs
// ├── crates/jcode-tui/src/tui/app.rs
// ├── crates/jcode-tui/src/tui/app/conversation_state.rs
// ├── crates/jcode-tui/src/tui/app/conversation_state/notices.rs
// ├── crates/jcode-tui/src/tui/app/input/streaming.rs
// ├── crates/jcode-tui/src/tui/app/rewind.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_messages.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_messages_clear.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_panels.rs
// └── external: chrono [runtime]
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/app/conversation_state/recovery.rs
// ├── crates/jcode-tui/src/tui/app/conversation_state.rs
// ├── crates/jcode-tui/src/tui/app/model_context_helpers_01.rs
// ├── crates/jcode-tui/src/tui/app/tests/attachment_redirect.rs
// ├── crates/jcode-tui/src/tui/app/tests/remote_startup_input_03/part_01.rs
// ├── crates/jcode-tui/src/tui/app/tests/swarm_plan_graph_inline/plan_clear.rs
// ├── crates/jcode-tui/src/tui/app/tests/swarm_plan_graph_inline/plan_preview.rs
// ├── crates/jcode-tui/src/tui/app/turn.rs
// └── crates/jcode-tui/src/tui/app/turn/execute.rs
use super::*;

impl App {
    pub(in crate::tui::app) fn ensure_turn_tool_outputs(&mut self) -> bool {
        let repaired = self.repair_missing_tool_outputs();
        if repaired > 0 {
            let message = format!(
                "Recovered {} missing tool output(s) from an interrupted turn.",
                repaired
            );
            self.push_display_message(DisplayMessage::system(message));
            self.set_status_notice("Recovered missing tool outputs");
        }
        if let Some(summary) = self.summarize_tool_results_missing() {
            let message = format!(
                "Tool outputs are missing for this turn. {}\n\nRun /fix to recover into a new session with context copied.",
                summary
            );
            self.push_display_message(DisplayMessage::error(message));
            self.set_status_notice("Recovery needed");
            return false;
        }
        true
    }

    fn collect_missing_tool_outputs_since_last_scan(&mut self) -> Vec<(usize, Vec<String>)> {
        let message_len = self.local_transcript_message_count();
        if self.tool_output_scan_index > message_len {
            self.reset_tool_output_tracking();
        }

        let scan_start = self.tool_output_scan_index;
        let mut new_result_ids = Vec::new();
        let mut assistant_tool_uses: Vec<(usize, Vec<String>)> = Vec::new();

        if self.is_remote {
            for (index, msg) in self.messages.iter().enumerate().skip(scan_start) {
                match msg.role {
                    Role::User => {
                        for block in &msg.content {
                            if let ContentBlock::ToolResult { tool_use_id, .. } = block {
                                new_result_ids.push(tool_use_id.clone());
                            }
                        }
                    }
                    Role::Assistant => {
                        let tool_uses = msg
                            .content
                            .iter()
                            .filter_map(|block| match block {
                                ContentBlock::ToolUse { id, .. } => Some(id.clone()),
                                _ => None,
                            })
                            .collect::<Vec<_>>();
                        if !tool_uses.is_empty() {
                            assistant_tool_uses.push((index, tool_uses));
                        }
                    }
                }
            }
        } else {
            for (index, msg) in self.session.messages.iter().enumerate().skip(scan_start) {
                match msg.role {
                    Role::User => {
                        for block in &msg.content {
                            if let ContentBlock::ToolResult { tool_use_id, .. } = block {
                                new_result_ids.push(tool_use_id.clone());
                            }
                        }
                    }
                    Role::Assistant => {
                        let tool_uses = msg
                            .content
                            .iter()
                            .filter_map(|block| match block {
                                ContentBlock::ToolUse { id, .. } => Some(id.clone()),
                                _ => None,
                            })
                            .collect::<Vec<_>>();
                        if !tool_uses.is_empty() {
                            assistant_tool_uses.push((index, tool_uses));
                        }
                    }
                }
            }
        }

        self.tool_result_ids.extend(new_result_ids);

        let mut missing_repairs = Vec::new();
        for (index, tool_uses) in assistant_tool_uses {
            let mut missing_for_message = Vec::new();
            for id in tool_uses {
                self.tool_call_ids.insert(id.clone());
                if self.tool_result_ids.contains(&id) {
                    continue;
                }
                // Still-executing tools will deliver their own result; a
                // placeholder here becomes a duplicate tool_result that
                // Anthropic rejects. See `jcode_app_core::tool::inflight`.
                if crate::tool::inflight::is_tool_in_flight(&self.session.id, &id) {
                    crate::logging::info(&format!(
                        "Skipping missing tool-output repair for {id}: tool is still executing"
                    ));
                    continue;
                }
                missing_for_message.push(id);
            }
            if !missing_for_message.is_empty() {
                missing_repairs.push((index, missing_for_message));
            }
        }

        self.tool_output_scan_index = message_len;
        missing_repairs
    }

    pub(in crate::tui::app) fn missing_tool_result_ids(&mut self) -> Vec<String> {
        self.collect_missing_tool_outputs_since_last_scan();
        self.tool_call_ids
            .difference(&self.tool_result_ids)
            .cloned()
            .collect::<Vec<_>>()
    }

    pub(in crate::tui::app) fn summarize_tool_results_missing(&mut self) -> Option<String> {
        let missing = self.missing_tool_result_ids();
        if missing.is_empty() {
            return None;
        }
        let sample = missing
            .iter()
            .take(3)
            .map(|id| id.to_string())
            .collect::<Vec<_>>()
            .join(", ");
        let count = missing.len();
        let suffix = if count > 3 { "..." } else { "" };
        Some(format!(
            "Missing tool outputs for {} call(s): {}{}",
            count, sample, suffix
        ))
    }

    pub(in crate::tui::app) fn repair_missing_tool_outputs(&mut self) -> usize {
        let missing_repairs = self.collect_missing_tool_outputs_since_last_scan();
        let mut repaired = 0usize;
        let mut inserted = 0usize;
        for (index, missing_for_message) in missing_repairs {
            for (offset, id) in missing_for_message.iter().enumerate() {
                let tool_block = ContentBlock::ToolResult {
                    tool_use_id: id.clone(),
                    content: TOOL_OUTPUT_MISSING_TEXT.to_string(),
                    is_error: Some(true),
                };
                let inserted_message = Message {
                    role: Role::User,
                    content: vec![tool_block.clone()].into(),
                    timestamp: None,
                    tool_duration_ms: None,
                };
                let stored_message = crate::session::StoredMessage {
                    id: id::new_id("message"),
                    role: Role::User,
                    content: vec![tool_block].into(),
                    display_role: None,
                    timestamp: Some(chrono::Utc::now()),
                    tool_duration_ms: None,
                    token_usage: None,
                };
                if self.is_remote || !self.messages.is_empty() {
                    self.messages
                        .insert(index + 1 + inserted + offset, inserted_message);
                }
                self.session
                    .insert_message(index + 1 + inserted + offset, stored_message);
                self.tool_result_ids.insert(id.clone());
                repaired += 1;
            }
            inserted += missing_for_message.len();
        }

        self.tool_output_scan_index = self.local_transcript_message_count();

        if repaired > 0 {
            self.reseed_compaction_from_provider_messages();
            let _ = self.session.save();
        }

        repaired
    }

    /// Rebuild current session into a new one without tool calls
    pub(in crate::tui::app) fn recover_session_without_tools(&mut self) {
        let old_session = self.session.clone();

        let new_session_id = format!("session_recovery_{}", id::new_id("rec"));
        let mut new_session =
            Session::create_with_id(new_session_id, Some(old_session.id.clone()), None);
        new_session.title = old_session.title.clone();
        new_session.custom_title = old_session.custom_title.clone();
        new_session.provider_session_id = old_session.provider_session_id.clone();
        new_session.model = old_session.model.clone();
        new_session.is_canary = old_session.is_canary;
        new_session.testing_build = old_session.testing_build.clone();
        new_session.is_debug = old_session.is_debug;
        new_session.saved = old_session.saved;
        new_session.save_label = old_session.save_label.clone();
        new_session.working_dir = old_session.working_dir.clone();

        self.clear_provider_messages();
        self.clear_display_messages();
        // Ctrl+R is reachable mid-stream (turn.rs key handling); drop the
        // in-flight streaming render state (including the ephemeral mermaid
        // preview slot) so it cannot leak into the recovered session's
        // transcript. ACTIVE_DIAGRAMS deliberately survives: recovery keeps
        // every text block, so registered diagrams still back retained
        // messages, and body-cache prefix reuse (ui_prepare.rs) would skip
        // re-registering them if we cleared the registry here.
        self.clear_streaming_render_state();
        self.queued_messages.clear();
        self.queued_message_images.clear();
        self.pasted_contents.clear();
        self.pending_images.clear();
        self.active_skill = None;
        self.provider_session_id = None;
        self.invalidate_rewind_ui();
        self.session = new_session;
        self.set_side_panel_snapshot(
            crate::side_panel::snapshot_for_session(&self.session.id).unwrap_or_default(),
        );

        for mut msg in old_session.messages.iter().cloned() {
            msg.content
                .retain(|block| matches!(block, ContentBlock::Text { .. }));
            if msg.content.is_empty() {
                continue;
            }
            self.add_provider_message(Message {
                role: msg.role.clone(),
                content: msg.content.clone(),
                timestamp: None,
                tool_duration_ms: None,
            });
            self.push_display_message(DisplayMessage {
                role: match msg.role {
                    Role::User => "user".to_string(),
                    Role::Assistant => "assistant".to_string(),
                },
                content: msg
                    .content
                    .iter()
                    .filter_map(|b| match b {
                        ContentBlock::Text { text, .. } => Some(text.clone()),
                        _ => None,
                    })
                    .collect::<Vec<_>>()
                    .join("\n"),
                tool_calls: vec![],
                duration_secs: None,
                title: None,
                tool_data: None,
            });
            self.session.add_recovered_message(&old_session, msg);
        }
        self.restore_local_usage();
        let _ = self.session.save();

        self.push_display_message(DisplayMessage::system(format!(
            "Recovery complete. New session: {}. Tool calls stripped; context preserved.",
            self.session.id
        )));
        self.set_status_notice("Recovered session");
    }
}
