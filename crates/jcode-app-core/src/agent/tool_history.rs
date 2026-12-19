// Purpose: Track client cache requests when enabled and insert placeholder results for tool calls whose outputs are missing from history.
// Invariants: Tools still in flight never get a synthesized result, so history never holds duplicate tool_result blocks.
// Outbound module/file tree:
// crates/jcode-app-core/src/agent/tool_history.rs
// ├── crates/jcode-app-core/src/agent.rs
// ├── crates/jcode-app-core/src/tool/inflight.rs
// ├── crates/jcode-base/src/id.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-env/src/lib.rs
// └── external: chrono [runtime]
use super::*;

impl Agent {
    pub(super) fn should_track_client_cache(&self) -> bool {
        match jcode_env::var("JCODE_TRACK_CLIENT_CACHE") {
            Ok(value) => {
                let value = value.trim();
                !value.is_empty() && value != "0" && !value.eq_ignore_ascii_case("false")
            }
            Err(_) => false,
        }
    }

    pub(super) fn record_client_cache_request(&mut self, messages: &[Message]) {
        if !self.should_track_client_cache() {
            return;
        }

        let fast_snapshot =
            if !self.provider.uses_jcode_compaction() && self.session.compaction.is_none() {
                let previous_count = self.cache_tracker.previous_message_count();
                let prefix_hashes = self.session.provider_message_prefix_hashes();
                let current_count = prefix_hashes.len();
                let current_full_hash = prefix_hashes.last().copied();
                let prefix_hash_at_previous_count =
                    if previous_count == 0 || previous_count > current_count {
                        None
                    } else {
                        Some(prefix_hashes[previous_count - 1])
                    };
                Some((
                    current_count,
                    prefix_hash_at_previous_count,
                    current_full_hash,
                ))
            } else {
                None
            };

        let violation =
            if let Some((current_count, prefix_hash_at_previous_count, current_full_hash)) =
                fast_snapshot
            {
                self.cache_tracker.record_prefix_hash_snapshot(
                    current_count,
                    prefix_hash_at_previous_count,
                    current_full_hash,
                )
            } else {
                self.cache_tracker.record_request(messages)
            };

        if let Some(violation) = violation {
            logging::warn(&format!(
                "CLIENT_CACHE_VIOLATION: {} | turn={} messages={}",
                violation.reason, violation.turn, violation.message_count
            ));
        }
    }

    pub(super) fn repair_missing_tool_outputs(&mut self) -> usize {
        if self.tool_output_scan_index > self.session.messages.len() {
            self.reset_tool_output_tracking();
        }

        let scan_start = self.tool_output_scan_index;
        let mut new_result_ids = Vec::new();
        let mut assistant_tool_uses: Vec<(usize, Vec<String>)> = Vec::new();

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

        self.tool_result_ids.extend(new_result_ids);

        let mut missing_repairs: Vec<(usize, Vec<String>)> = Vec::new();
        for (index, tool_uses) in assistant_tool_uses {
            let mut missing_for_message = Vec::new();
            for id in tool_uses {
                self.tool_call_ids.insert(id.clone());
                if self.tool_result_ids.contains(&id) {
                    continue;
                }
                // A tool that is still executing is not an interrupted tool:
                // its real result is on the way, and synthesizing a
                // placeholder now produces a duplicate tool_result that
                // Anthropic rejects outright. See `tool::inflight`.
                if crate::tool::inflight::is_tool_in_flight(&id) {
                    logging::info(&format!(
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

        self.tool_output_scan_index = self.session.messages.len();

        let mut repaired = 0usize;
        let mut inserted = 0usize;
        for (index, missing_for_message) in missing_repairs {
            for (offset, id) in missing_for_message.iter().enumerate() {
                let tool_block = ContentBlock::ToolResult {
                    tool_use_id: id.clone(),
                    content: TOOL_OUTPUT_MISSING_TEXT.to_string(),
                    is_error: Some(true),
                };
                let stored_message = StoredMessage {
                    id: id::new_id("message"),
                    role: Role::User,
                    content: vec![tool_block].into(),
                    display_role: None,
                    timestamp: Some(chrono::Utc::now()),
                    tool_duration_ms: None,
                    token_usage: None,
                };
                self.session
                    .insert_message(index + 1 + inserted + offset, stored_message);
                self.tool_result_ids.insert(id.clone());
                repaired += 1;
            }
            inserted += missing_for_message.len();
        }

        self.tool_output_scan_index = self.session.messages.len();

        if repaired > 0 {
            self.persist_session_best_effort("missing tool-output repair");
            self.cache_tracker.reset();
            self.kv_cache_monitor.reset();
            self.locked_tools = None;
            self.mcp_late_register_resolved = false;
        }

        repaired
    }

    pub(super) fn reset_tool_output_tracking(&mut self) {
        self.tool_call_ids.clear();
        self.tool_result_ids.clear();
        self.tool_output_scan_index = 0;
    }
}
