// Purpose: Build typed transcript rows, parse tool timing and hash render inputs.
// Invariants: Read timing only from a leading runner header and include duration in the cache hash only for tool rows.
// Outbound module/file tree:
// crates/jcode-tui-messages/src/message.rs
// ├── crates/jcode-logging/src/lib.rs
// ├── crates/jcode-message-types/src/lib.rs
// ├── crates/jcode-tui-messages/src/message/preview.rs
// ├── crates/jcode-tui-messages/src/message/rendered.rs
// ├── crates/jcode-tui-messages/src/message/tests.rs
// └── external: serde_json [runtime]
// Inbound consuming file tree:
// crates/jcode-tui-messages/src/message.rs
// ├── ./crates/jcode-tui-messages/src/{cache.rs, jarvis.rs, lib.rs} ./crates/jcode-tui-messages/src/message/{rendered.rs}
// ├── ./crates/jcode-tui-messages/src/message/{tests.rs} ./crates/jcode-tui/src/tui/{app.rs, core.rs, mod.rs}
// ├── ./crates/jcode-tui/src/tui/{session_picker.rs} ./crates/jcode-tui/src/tui/app/{agent_profiles.rs}
// ├── ./crates/jcode-tui/src/tui/app/{auth_account_commands.rs, auth_account_picker.rs, auth_account_picker_input.rs}
// ├── ./crates/jcode-tui/src/tui/app/{auth_account_picker_workflow.rs, auth_antigravity_cli.rs, auth_claude_cli.rs}
// ├── ./crates/jcode-tui/src/tui/app/{auth_progress.rs, auth_provider_settings.rs, auth_subscription_status.rs, catchup.rs}
// ├── ./crates/jcode-tui/src/tui/app/{conversation_state.rs, hotkey_feedback.rs, input.rs, input_helpers_01.rs, local.rs}
// ├── ./crates/jcode-tui/src/tui/app/{model_context.rs, model_context_commands.rs, model_context_compaction_retry.rs}
// ├── ./crates/jcode-tui/src/tui/app/{model_context_countdown.rs, model_context_fallback_recovery.rs}
// ├── ./crates/jcode-tui/src/tui/app/{model_context_helpers_01.rs, model_context_offers.rs, model_context_switching.rs}
// ├── ./crates/jcode-tui/src/tui/app/{model_context_turn_error.rs, model_context_usage_cards.rs}
// ├── ./crates/jcode-tui/src/tui/app/{prompt_history_cache_tests.rs, prompt_history_order_tests.rs, prompt_history_peer.rs}
// ├── ./crates/jcode-tui/src/tui/app/{prompt_history_saved_tests.rs, prompt_history_switch.rs, remote.rs, remote_followups.rs}
// ├── ./crates/jcode-tui/src/tui/app/{remote_notifications.rs, remote_notifications_presentation.rs, replay.rs, rewind.rs}
// ├── ./crates/jcode-tui/src/tui/app/{state_ui.rs, state_ui_context_report.rs, state_ui_display_stats.rs}
// ├── ./crates/jcode-tui/src/tui/app/{state_ui_history_marker.rs, state_ui_info.rs, state_ui_info_helpers.rs}
// ├── ./crates/jcode-tui/src/tui/app/{state_ui_maintenance.rs, state_ui_maintenance_cards.rs, state_ui_maintenance_merge.rs}
// ├── ./crates/jcode-tui/src/tui/app/{state_ui_messages.rs, state_ui_messages_clear.rs}
// ├── ./crates/jcode-tui/src/tui/app/{state_ui_messages_compacted_history.rs, state_ui_messages_helpers_01.rs}
// ├── ./crates/jcode-tui/src/tui/app/{state_ui_messages_overnight.rs, state_ui_messages_paging.rs}
// ├── ./crates/jcode-tui/src/tui/app/{state_ui_messages_tool_durations.rs, state_ui_reminder_tests.rs}
// ├── ./crates/jcode-tui/src/tui/app/{state_ui_runtime_turn_stats.rs, state_ui_storage.rs, state_ui_storage_recovery.rs}
// ├── ./crates/jcode-tui/src/tui/app/{subscribe_nudge.rs, tui_lifecycle.rs, tui_lifecycle_history.rs}
// ├── ./crates/jcode-tui/src/tui/app/{tui_lifecycle_reload_input.rs, tui_lifecycle_remote_startup.rs}
// ├── ./crates/jcode-tui/src/tui/app/{tui_lifecycle_runtime_dev.rs, tui_lifecycle_runtime_session.rs, tui_state.rs, turn.rs}
// ├── ./crates/jcode-tui/src/tui/app/{turn_memory.rs, usage_limit_notice.rs, usage_remote_recovery.rs, usage_reset.rs}
// ├── ./crates/jcode-tui/src/tui/app/{window_account.rs} ./crates/jcode-tui/src/tui/app/auth/{auth_copilot.rs, auth_muse.rs}
// ├── ./crates/jcode-tui/src/tui/app/auth/{azure.rs, claude_oauth.rs, completion.rs, external_import.rs, google_oauth.rs}
// ├── ./crates/jcode-tui/src/tui/app/auth/{jcode_account.rs, key_detection.rs, key_prompts.rs, login_input.rs, logout.rs}
// ├── ./crates/jcode-tui/src/tui/app/auth/{openai_oauth.rs, profile_input.rs, providers.rs}
// ├── ./crates/jcode-tui/src/tui/app/auth_account_commands/{settings.rs, ssh.rs}
// ├── ./crates/jcode-tui/src/tui/app/auth_account_management/{actions.rs}
// ├── ./crates/jcode-tui/src/tui/app/auth_account_picker/{account_center.rs, credentials.rs}
// ├── ./crates/jcode-tui/src/tui/app/auth_remote/{onboarding.rs, poll.rs, private_input.rs, start.rs}
// ├── ./crates/jcode-tui/src/tui/app/commands/{agents.rs, display.rs, goals.rs, help.rs, metadata.rs, navigation.rs, poke.rs}
// ├── ./crates/jcode-tui/src/tui/app/commands/{release.rs, session.rs, settings.rs, ssh.rs}
// ├── ./crates/jcode-tui/src/tui/app/commands_cloud/{failure.rs, handoff.rs, request.rs}
// ├── ./crates/jcode-tui/src/tui/app/commands_cloud_tests/{progress.rs}
// ├── ./crates/jcode-tui/src/tui/app/commands_dispatch/{tests.rs} ./crates/jcode-tui/src/tui/app/commands_review/{controls.rs}
// ├── ./crates/jcode-tui/src/tui/app/conversation_state/{recovery.rs, startup_notice.rs}
// ├── ./crates/jcode-tui/src/tui/app/debug/{presentation.rs} ./crates/jcode-tui/src/tui/app/debug_bench/{latency.rs}
// ├── ./crates/jcode-tui/src/tui/app/debug_bench/{scroll.rs} ./crates/jcode-tui/src/tui/app/debug_cmds/{automation.rs}
// ├── ./crates/jcode-tui/src/tui/app/debug_cmds/{cells.rs, debug_fixtures.rs, migration.rs}
// ├── ./crates/jcode-tui/src/tui/app/idle_hibernation/{tests.rs}
// ├── ./crates/jcode-tui/src/tui/app/inline_interactive/{accounts.rs, confirm.rs, effort_step.rs, model_choice.rs}
// ├── ./crates/jcode-tui/src/tui/app/inline_interactive/{picker_cache.rs, resume.rs, session_actions.rs, session_load.rs}
// ├── ./crates/jcode-tui/src/tui/app/input/{auto_poke.rs, events.rs, followups.rs, reasoning_region.rs, session_routing.rs}
// ├── ./crates/jcode-tui/src/tui/app/input/{submission.rs} ./crates/jcode-tui/src/tui/app/jarvis_listen/{poll.rs, tests.rs}
// ├── ./crates/jcode-tui/src/tui/app/local/{background.rs, events.rs} ./crates/jcode-tui/src/tui/app/navigation/{targets.rs}
// ├── ./crates/jcode-tui/src/tui/app/onboarding_flow_control/{navigation.rs, readiness.rs}
// ├── ./crates/jcode-tui/src/tui/app/remote/{dispatch.rs, effort.rs, input_dispatch.rs, kv_cache_miss_tests.rs}
// ├── ./crates/jcode-tui/src/tui/app/remote/{queue_recovery.rs, queued.rs, reconnect.rs, reconnect_helpers_01.rs, retry.rs}
// ├── ./crates/jcode-tui/src/tui/app/remote/{server_event_handlers.rs, server_events.rs, server_events_event_dispatch.rs}
// ├── ./crates/jcode-tui/src/tui/app/remote/{ssh_sessions.rs, terminal.rs, tick.rs, watchdog.rs, workspace.rs}
// ├── ./crates/jcode-tui/src/tui/app/remote/input_dispatch/{transcript.rs}
// ├── ./crates/jcode-tui/src/tui/app/remote/key_handling/{accounts.rs, client_commands.rs, enter.rs, model_commands.rs}
// ├── ./crates/jcode-tui/src/tui/app/remote/key_handling/{planning_commands.rs, review_commands.rs, rewind.rs}
// ├── ./crates/jcode-tui/src/tui/app/remote/key_handling/{session_commands.rs, update.rs, workflow_commands.rs}
// ├── ./crates/jcode-tui/src/tui/app/remote/key_handling/key_events/{overlays.rs, shortcuts.rs}
// ├── ./crates/jcode-tui/src/tui/app/remote/reconnect/{attach.rs, recovery.rs}
// ├── ./crates/jcode-tui/src/tui/app/remote/server_events/{actions.rs, catalog.rs, collaboration.rs, control_replies.rs}
// ├── ./crates/jcode-tui/src/tui/app/remote/server_events/{errors.rs, history.rs, injections.rs, model_changed.rs}
// ├── ./crates/jcode-tui/src/tui/app/remote/server_events/{notifications.rs, progress.rs, session.rs, terminal.rs}
// ├── ./crates/jcode-tui/src/tui/app/remote/server_events/history/{transcript.rs}
// ├── ./crates/jcode-tui/src/tui/app/remote/tick/{idle.rs} ./crates/jcode-tui/src/tui/app/remote_followups/{idle_send.rs}
// ├── ./crates/jcode-tui/src/tui/app/remote_notifications/{file_activity_tests.rs}
// ├── ./crates/jcode-tui/src/tui/app/remote_tests/{history.rs, swarm_delivery.rs}
// ├── ./crates/jcode-tui/src/tui/app/replay/{events.rs, tests.rs} ./crates/jcode-tui/src/tui/app/rewind/{local.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/{cache_usage.rs, input_copy_selection.rs, input_text_selection.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/{onboarding_golden.rs, rewind_checkpoint.rs, scroll_copy_03.rs, todo_card.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/commands_accounts_01/part_01/{panel_commands.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/input_copy_selection/{composer_drag.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/onboarding_flow/{startup_validation.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/reasoning_region/{reasoning_integrity.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/remote_events_reload_01/{history_previews.rs, part_02.rs, remote_rewind.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/remote_events_reload_02/{interrupt_delivery.rs, part_02.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/remote_events_reload_03/{compacted_windows.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/remote_startup_input_02/{local_submission.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/rewind_recovery/{remote_reconciliation.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/scroll_copy_01/{part_01.rs, part_02.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/scroll_copy_01/part_01/{chat_repaint.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/scroll_copy_01/part_02/{clear_view_keys.rs, remote_prompt_keys.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/scroll_copy_02/{part_01.rs, part_02.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/scroll_copy_02/part_01/{edge_autoscroll.rs, selection_bottom.rs, selection_text.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/scroll_copy_02/part_02/{edit_expansion.rs, image_draw.rs, markdown_clicks.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/scroll_copy_02/part_02/{panel_close.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/scroll_copy_03/{history_anchors.rs, transcript_overlays.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/state_model_poke_01/{part_01.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/state_model_poke_01/part_01/{composer_keys.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/state_model_poke_03/{model_routes_ui.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/swarm_plan_graph_inline/{plan_registry.rs, plan_replacement.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/todo_card/{background_rows.rs, pinned_layout.rs, todo_hit_testing.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/todo_card/{todo_snapshots.rs} ./crates/jcode-tui/src/tui/app/todos_view/{panel.rs}
// ├── ./crates/jcode-tui/src/tui/app/turn/{api_wait_input.rs, execute.rs, network.rs, response.rs, stream_input.rs}
// ├── ./crates/jcode-tui/src/tui/app/turn/{tool_events.rs} ./crates/jcode-tui/src/tui/app/window_account/{local.rs, remote.rs}
// ├── ./crates/jcode-tui/src/tui/session_picker/{live_chrome_parity_tests.rs, performance_tests.rs, preview_render.rs}
// ├── ./crates/jcode-tui/src/tui/session_picker/{preview_state.rs, session_view.rs}
// ├── ./crates/jcode-tui/src/tui/session_picker_tests/{resume_canvas.rs} ./crates/jcode-tui/src/tui/ui_tests/{agent_footer.rs}
// ├── ./crates/jcode-tui/src/tui/ui_tests/{codemode_preview.rs, compact_agent_dms.rs, expanded_diff.rs, info_dock.rs}
// ├── ./crates/jcode-tui/src/tui/ui_tests/{inline_picker.rs, palette_topology.rs, prepare.rs, prepare_additional_tests.rs}
// ├── ./crates/jcode-tui/src/tui/ui_tests/{prepare_error_tests.rs, release_screenshots.rs, resume_parity.rs}
// ├── ./crates/jcode-tui/src/tui/ui_tests/{todo_blocker_notes.rs}
// ├── ./crates/jcode-tui/src/tui/ui_tests/basic/{cache_equivalence_tests.rs, image_regions.rs, redraw_cadence.rs}
// ├── ./crates/jcode-tui/src/tui/ui_tests/basic/{reload_render.rs}
// ├── ./crates/jcode-tui/src/tui/ui_tests/prepare/{batch_tools.rs, frame_layout.rs, reasoning_history.rs, swarm.rs}
// └── ./crates/jcode-tui/src/tui/ui_tests/prepare/{thinking.rs}
use jcode_message_types::ToolCall;
use serde_json::Value;
use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};

mod preview;
mod rendered;

pub use preview::{
    TranscriptPreviewLabels, latest_user_transcript_preview, normalize_transcript_preview_text,
    transcript_preview_line, transcript_preview_lines, truncate_transcript_preview,
};
pub use rendered::display_messages_from_rendered_messages;

/// A message in the conversation for TUI display.
#[derive(Clone, Debug)]
pub struct DisplayMessage {
    pub role: String,
    pub content: String,
    pub tool_calls: Vec<String>,
    pub duration_secs: Option<f32>,
    pub title: Option<String>,
    /// Full tool call data for role="tool" messages.
    pub tool_data: Option<ToolCall>,
}

impl DisplayMessage {
    /// Create an error message.
    pub fn error(content: impl Into<String>) -> Self {
        Self {
            role: "error".to_string(),
            content: content.into(),
            tool_calls: Vec::new(),
            duration_secs: None,
            title: None,
            tool_data: None,
        }
    }

    /// Create a system message.
    pub fn system(content: impl Into<String>) -> Self {
        Self {
            role: "system".to_string(),
            content: content.into(),
            tool_calls: Vec::new(),
            duration_secs: None,
            title: None,
            tool_data: None,
        }
    }

    /// Create a background task completion message (dedicated card display).
    pub fn background_task(content: impl Into<String>) -> Self {
        Self {
            role: "background_task".to_string(),
            content: content.into(),
            tool_calls: Vec::new(),
            duration_secs: None,
            title: None,
            tool_data: None,
        }
    }

    /// Create a display-only usage card. This is shown in the transcript UI but
    /// is not part of provider/model context.
    pub fn usage(content: impl Into<String>) -> Self {
        Self {
            role: "usage".to_string(),
            content: content.into(),
            tool_calls: Vec::new(),
            duration_secs: None,
            title: Some("Usage".to_string()),
            tool_data: None,
        }
    }

    /// Create a display-only overnight progress card. This is shown in the
    /// transcript UI but is not part of provider/model context.
    pub fn overnight(content: impl Into<String>) -> Self {
        Self {
            role: "overnight".to_string(),
            content: content.into(),
            tool_calls: Vec::new(),
            duration_secs: None,
            title: Some("Overnight".to_string()),
            tool_data: None,
        }
    }

    /// Create a display-only inline todo-list card. The content is either the
    /// legacy JSON array of todo items or an object containing `todos` and
    /// goal-level assessments in `goals`. Shown in the transcript UI but not
    /// part of provider/model context.
    pub fn todos(content: impl Into<String>) -> Self {
        Self {
            role: "todos".to_string(),
            content: content.into(),
            tool_calls: Vec::new(),
            duration_secs: None,
            title: Some("Todos".to_string()),
            tool_data: None,
        }
    }

    /// Create a memory injection message (bordered box display).
    pub fn memory(title: impl Into<String>, content: impl Into<String>) -> Self {
        Self {
            role: "memory".to_string(),
            content: content.into(),
            tool_calls: Vec::new(),
            duration_secs: None,
            title: Some(title.into()),
            tool_data: None,
        }
    }

    /// Create a swarm notification message (DM/channel/broadcast/shared context).
    pub fn swarm(title: impl Into<String>, content: impl Into<String>) -> Self {
        Self {
            role: "swarm".to_string(),
            content: content.into(),
            tool_calls: Vec::new(),
            duration_secs: None,
            title: Some(title.into()),
            tool_data: None,
        }
    }

    /// Create a user message.
    pub fn user(content: impl Into<String>) -> Self {
        Self {
            role: "user".to_string(),
            content: content.into(),
            tool_calls: Vec::new(),
            duration_secs: None,
            title: None,
            tool_data: None,
        }
    }

    /// Create an assistant message.
    pub fn assistant(content: impl Into<String>) -> Self {
        Self {
            role: "assistant".to_string(),
            content: content.into(),
            tool_calls: Vec::new(),
            duration_secs: None,
            title: None,
            tool_data: None,
        }
    }

    /// Create an assistant message with duration.
    pub fn assistant_with_duration(content: impl Into<String>, duration_secs: f32) -> Self {
        Self {
            role: "assistant".to_string(),
            content: content.into(),
            tool_calls: Vec::new(),
            duration_secs: Some(duration_secs),
            title: None,
            tool_data: None,
        }
    }

    /// Create a tool message.
    pub fn tool(content: impl Into<String>, tool_data: ToolCall) -> Self {
        Self {
            role: "tool".to_string(),
            content: content.into(),
            tool_calls: Vec::new(),
            duration_secs: None,
            title: None,
            tool_data: Some(tool_data),
        }
    }

    /// Create a tool transcript message when the caller only has rendered text.
    pub fn tool_text(content: impl Into<String>) -> Self {
        Self {
            role: "tool".to_string(),
            content: content.into(),
            tool_calls: Vec::new(),
            duration_secs: None,
            title: None,
            tool_data: None,
        }
    }

    /// Create a display-only metadata transcript message.
    pub fn meta(content: impl Into<String>) -> Self {
        Self {
            role: "meta".to_string(),
            content: content.into(),
            tool_calls: Vec::new(),
            duration_secs: None,
            title: None,
            tool_data: None,
        }
    }

    /// Create a display-only spacer used by the terminal-style clear (Ctrl+L):
    /// renders as `rows` blank lines so the prior transcript sits just above
    /// the viewport, exactly like a terminal's clear-with-scrollback. Not part
    /// of provider/model context.
    pub fn spacer(rows: usize) -> Self {
        Self {
            role: "spacer".to_string(),
            content: rows.to_string(),
            tool_calls: Vec::new(),
            duration_secs: None,
            title: None,
            tool_data: None,
        }
    }

    /// Create a display-only collapsing reasoning trace ("current" mode). The
    /// content is sentinel-wrapped dim/italic markup; this message height-collapses
    /// toward a one-line summary and is excluded from provider/model context.
    pub fn reasoning(content: impl Into<String>) -> Self {
        Self {
            role: "reasoning".to_string(),
            content: content.into(),
            tool_calls: Vec::new(),
            duration_secs: None,
            title: None,
            tool_data: None,
        }
    }

    /// Create a tool message with title.
    pub fn tool_with_title(
        content: impl Into<String>,
        tool_data: ToolCall,
        title: impl Into<String>,
    ) -> Self {
        Self {
            role: "tool".to_string(),
            content: content.into(),
            tool_calls: Vec::new(),
            duration_secs: None,
            title: Some(title.into()),
            tool_data: Some(tool_data),
        }
    }

    /// Add tool calls to message (builder pattern).
    pub fn with_tool_calls(mut self, tool_calls: Vec<String>) -> Self {
        self.tool_calls = tool_calls;
        self
    }

    /// Add title to message (builder pattern).
    pub fn with_title(mut self, title: impl Into<String>) -> Self {
        self.title = Some(title.into());
        self
    }

    /// Read only the runner's leading timing header, not timing text in tool output.
    /// Some display paths prefix the header with `[tool_name]`.
    pub fn tool_duration_from_output(output: &str) -> Option<f32> {
        let mut prefix = output.trim_start();
        if !prefix.starts_with("[tool timing:") {
            let (label, rest) = prefix.strip_prefix('[')?.split_once(']')?;
            if label.is_empty() || label.chars().any(char::is_whitespace) {
                return None;
            }
            prefix = rest.trim_start();
        }
        let header = prefix.strip_prefix("[tool timing:")?.split_once(']')?.0;
        let value = header.split_once("duration=")?.1.trim();
        let seconds = if let Some(ms) = value.strip_suffix("ms") {
            parse_timing_number::<u64>(ms)? as f64 / 1000.0
        } else if let Some((minutes, seconds)) = value.split_once("m ") {
            parse_timing_number::<u64>(minutes)? as f64 * 60.0
                + parse_timing_number::<u64>(seconds.strip_suffix('s')?)? as f64
        } else if let Some(minutes) = value.strip_suffix('m') {
            parse_timing_number::<u64>(minutes)? as f64 * 60.0
        } else {
            parse_timing_number::<f64>(value.strip_suffix('s')?)?
        };
        (seconds.is_finite() && seconds >= 0.0 && seconds <= f32::MAX as f64)
            .then_some(seconds as f32)
    }

    pub fn stable_cache_hash(&self) -> u64 {
        let mut hasher = DefaultHasher::new();
        self.role.hash(&mut hasher);
        self.content.hash(&mut hasher);
        if self.role == "tool" {
            self.duration_secs.map(f32::to_bits).hash(&mut hasher);
        }
        self.tool_calls.hash(&mut hasher);
        self.title.hash(&mut hasher);
        if let Some(tool) = &self.tool_data {
            tool.id.hash(&mut hasher);
            tool.name.hash(&mut hasher);
            hash_json_value(&tool.input, &mut hasher);
        }
        hasher.finish()
    }
}

fn hash_json_value(value: &Value, hasher: &mut DefaultHasher) {
    match value {
        Value::Null => 0u8.hash(hasher),
        Value::Bool(b) => {
            1u8.hash(hasher);
            b.hash(hasher);
        }
        Value::Number(n) => {
            2u8.hash(hasher);
            n.hash(hasher);
        }
        Value::String(s) => {
            3u8.hash(hasher);
            s.hash(hasher);
        }
        Value::Array(arr) => {
            4u8.hash(hasher);
            arr.len().hash(hasher);
            for item in arr {
                hash_json_value(item, hasher);
            }
        }
        Value::Object(map) => {
            5u8.hash(hasher);
            map.len().hash(hasher);
            for (k, v) in map {
                k.hash(hasher);
                hash_json_value(v, hasher);
            }
        }
    }
}

/// Reject malformed or partial timing fields without dropping their diagnostics.
fn parse_timing_number<T: std::str::FromStr>(value: &str) -> Option<T>
where
    T::Err: std::fmt::Display,
{
    match value.parse() {
        Ok(number) => Some(number),
        Err(error) => {
            jcode_logging::debug(&format!("Ignoring malformed tool timing number: {error}"));
            None
        }
    }
}

#[cfg(test)]
mod tests;
