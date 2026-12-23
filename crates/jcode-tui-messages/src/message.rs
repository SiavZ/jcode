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
// ├── ./crates/jcode-tui/src/tui/{session_picker.rs, ui_messages_tool_rendering.rs, ui_prepare.rs}
// ├── ./crates/jcode-tui/src/tui/app/{agent_profiles.rs, auth_account_commands.rs, auth_account_picker.rs}
// ├── ./crates/jcode-tui/src/tui/app/{auth_account_picker_input.rs, auth_account_picker_workflow.rs, auth_antigravity_cli.rs}
// ├── ./crates/jcode-tui/src/tui/app/{auth_claude_cli.rs, auth_progress.rs, auth_provider_settings.rs}
// ├── ./crates/jcode-tui/src/tui/app/{auth_subscription_status.rs, catchup.rs, commands.rs, commands_cloud.rs}
// ├── ./crates/jcode-tui/src/tui/app/{commands_cloud_completion.rs, commands_cloud_tests.rs, commands_colors.rs}
// ├── ./crates/jcode-tui/src/tui/app/{commands_compact.rs, commands_desktop.rs, commands_feedback.rs, commands_improve.rs}
// ├── ./crates/jcode-tui/src/tui/app/{commands_manual_subagent.rs, commands_overnight.rs, commands_plan.rs}
// ├── ./crates/jcode-tui/src/tui/app/{commands_remote.rs, commands_review.rs, conversation_state.rs, debug_bench.rs}
// ├── ./crates/jcode-tui/src/tui/app/{debug_dm_fixture.rs, dialog_actions.rs, hotkey_feedback.rs, input.rs}
// ├── ./crates/jcode-tui/src/tui/app/{input_helpers_01.rs, jarvis.rs, jarvis_listen.rs, local.rs, model_context.rs}
// ├── ./crates/jcode-tui/src/tui/app/{model_context_commands.rs, model_context_compaction_retry.rs}
// ├── ./crates/jcode-tui/src/tui/app/{model_context_countdown.rs, model_context_failover_notices.rs}
// ├── ./crates/jcode-tui/src/tui/app/{model_context_fallback_recovery.rs, model_context_helpers_01.rs}
// ├── ./crates/jcode-tui/src/tui/app/{model_context_offers.rs, model_context_switching.rs, model_context_turn_error.rs}
// ├── ./crates/jcode-tui/src/tui/app/{model_context_usage_cards.rs, productivity.rs, prompt_history_cache_tests.rs}
// ├── ./crates/jcode-tui/src/tui/app/{prompt_history_order_tests.rs, prompt_history_peer.rs, prompt_history_saved_tests.rs}
// ├── ./crates/jcode-tui/src/tui/app/{prompt_history_switch.rs, remote.rs, remote_followups.rs, remote_notifications.rs}
// ├── ./crates/jcode-tui/src/tui/app/{remote_notifications_presentation.rs, replay.rs, rewind.rs, split_view.rs, state_ui.rs}
// ├── ./crates/jcode-tui/src/tui/app/{state_ui_context_report.rs, state_ui_display_stats.rs, state_ui_history_marker.rs}
// ├── ./crates/jcode-tui/src/tui/app/{state_ui_info.rs, state_ui_info_helpers.rs, state_ui_maintenance.rs}
// ├── ./crates/jcode-tui/src/tui/app/{state_ui_maintenance_cards.rs, state_ui_maintenance_merge.rs, state_ui_messages.rs}
// ├── ./crates/jcode-tui/src/tui/app/{state_ui_messages_clear.rs, state_ui_messages_compacted_history.rs}
// ├── ./crates/jcode-tui/src/tui/app/{state_ui_messages_helpers_01.rs, state_ui_messages_overnight.rs}
// ├── ./crates/jcode-tui/src/tui/app/{state_ui_messages_paging.rs, state_ui_messages_tool_durations.rs}
// ├── ./crates/jcode-tui/src/tui/app/{state_ui_reminder_tests.rs, state_ui_runtime_turn_stats.rs, state_ui_storage.rs}
// ├── ./crates/jcode-tui/src/tui/app/{state_ui_storage_recovery.rs, subscribe_nudge.rs, support.rs, terminal_setup_command.rs}
// ├── ./crates/jcode-tui/src/tui/app/{terminal_title.rs, tui_lifecycle.rs, tui_lifecycle_history.rs}
// ├── ./crates/jcode-tui/src/tui/app/{tui_lifecycle_reload_input.rs, tui_lifecycle_remote_startup.rs}
// ├── ./crates/jcode-tui/src/tui/app/{tui_lifecycle_runtime_dev.rs, tui_lifecycle_runtime_session.rs, tui_state.rs}
// ├── ./crates/jcode-tui/src/tui/app/{turn_memory.rs, update_rehearsal.rs, usage_limit_notice.rs, usage_remote_recovery.rs}
// ├── ./crates/jcode-tui/src/tui/app/{usage_reset.rs, window_account.rs} ./crates/jcode-tui/src/tui/app/auth/{auth_copilot.rs}
// ├── ./crates/jcode-tui/src/tui/app/auth/{auth_muse.rs, azure.rs, claude_oauth.rs, completion.rs, external_import.rs}
// ├── ./crates/jcode-tui/src/tui/app/auth/{google_oauth.rs, jcode_account.rs, key_detection.rs, key_prompts.rs}
// ├── ./crates/jcode-tui/src/tui/app/auth/{login_input.rs, logout.rs, openai_oauth.rs, profile_input.rs, providers.rs}
// ├── ./crates/jcode-tui/src/tui/app/auth_account_commands/{settings.rs, ssh.rs}
// ├── ./crates/jcode-tui/src/tui/app/auth_account_management/{actions.rs}
// ├── ./crates/jcode-tui/src/tui/app/auth_account_picker/{account_center.rs, credentials.rs}
// ├── ./crates/jcode-tui/src/tui/app/auth_remote/{onboarding.rs, poll.rs, private_input.rs, start.rs}
// ├── ./crates/jcode-tui/src/tui/app/commands/{agents.rs, display.rs, goals.rs, help.rs, metadata.rs, navigation.rs, poke.rs}
// ├── ./crates/jcode-tui/src/tui/app/commands/{release.rs, session.rs, settings.rs, ssh.rs}
// ├── ./crates/jcode-tui/src/tui/app/commands_cloud/{execution.rs, failure.rs, handoff.rs, request.rs}
// ├── ./crates/jcode-tui/src/tui/app/commands_cloud_tests/{progress.rs}
// ├── ./crates/jcode-tui/src/tui/app/commands_dispatch/{tests.rs} ./crates/jcode-tui/src/tui/app/commands_review/{controls.rs}
// ├── ./crates/jcode-tui/src/tui/app/conversation_state/{recovery.rs, startup_notice.rs}
// ├── ./crates/jcode-tui/src/tui/app/debug/{presentation.rs, scroll_state.rs}
// ├── ./crates/jcode-tui/src/tui/app/debug_bench/{latency.rs, scroll.rs}
// ├── ./crates/jcode-tui/src/tui/app/debug_cmds/{automation.rs, cells.rs, debug_fixtures.rs, migration.rs}
// ├── ./crates/jcode-tui/src/tui/app/idle_hibernation/{tests.rs}
// ├── ./crates/jcode-tui/src/tui/app/inline_interactive/{accounts.rs, confirm.rs, effort_step.rs, model_choice.rs}
// ├── ./crates/jcode-tui/src/tui/app/inline_interactive/{picker_cache.rs, resume.rs, session_actions.rs, session_load.rs}
// ├── ./crates/jcode-tui/src/tui/app/input/{auto_poke.rs, events.rs, followups.rs, reasoning_region.rs, session_routing.rs}
// ├── ./crates/jcode-tui/src/tui/app/input/{submission.rs} ./crates/jcode-tui/src/tui/app/jarvis_listen/{controls.rs, poll.rs}
// ├── ./crates/jcode-tui/src/tui/app/jarvis_listen/{tests.rs} ./crates/jcode-tui/src/tui/app/jarvis_listen/dispatch/{send.rs}
// ├── ./crates/jcode-tui/src/tui/app/local/{background.rs, events.rs} ./crates/jcode-tui/src/tui/app/navigation/{targets.rs}
// ├── ./crates/jcode-tui/src/tui/app/observe/{events.rs}
// ├── ./crates/jcode-tui/src/tui/app/onboarding_flow_control/{navigation.rs, readiness.rs}
// ├── ./crates/jcode-tui/src/tui/app/remote/{dispatch.rs, effort.rs, input_dispatch.rs, kv_cache_miss_tests.rs}
// ├── ./crates/jcode-tui/src/tui/app/remote/{queue_recovery.rs, queued.rs, reconnect.rs, reconnect_helpers_01.rs, retry.rs}
// ├── ./crates/jcode-tui/src/tui/app/remote/{server_event_handlers.rs, server_events.rs, server_events_event_dispatch.rs}
// ├── ./crates/jcode-tui/src/tui/app/remote/{ssh_sessions.rs, terminal.rs, tick.rs, watchdog.rs, workspace.rs}
// ├── ./crates/jcode-tui/src/tui/app/remote/input_dispatch/{restore.rs, transcript.rs}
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
// ├── ./crates/jcode-tui/src/tui/app/split_view/{command.rs} ./crates/jcode-tui/src/tui/app/tests/{cache_usage.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/{input_copy_selection.rs, input_text_selection.rs, onboarding_golden.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/{rewind_checkpoint.rs, scroll_copy_03.rs, todo_card.rs}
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
// ├── ./crates/jcode-tui/src/tui/app/tests/todo_card/{todo_snapshots.rs}
// ├── ./crates/jcode-tui/src/tui/app/timed_loop/{commands.rs} ./crates/jcode-tui/src/tui/app/todo_completion/{report.rs}
// ├── ./crates/jcode-tui/src/tui/app/todos_view/{panel.rs} ./crates/jcode-tui/src/tui/app/turn/{response.rs, tool_events.rs}
// ├── ./crates/jcode-tui/src/tui/app/update_sim/{progress.rs} ./crates/jcode-tui/src/tui/app/window_account/{local.rs}
// ├── ./crates/jcode-tui/src/tui/app/window_account/{remote.rs}
// ├── ./crates/jcode-tui/src/tui/session_picker/{live_chrome_parity_tests.rs, performance_tests.rs, preview_render.rs}
// ├── ./crates/jcode-tui/src/tui/session_picker/{preview_state.rs, session_view.rs}
// ├── ./crates/jcode-tui/src/tui/session_picker_tests/{resume_canvas.rs}
// ├── ./crates/jcode-tui/src/tui/ui_inline_image/{anchor_buckets.rs}
// ├── ./crates/jcode-tui/src/tui/ui_inline_image_tests/{anchors.rs}
// ├── ./crates/jcode-tui/src/tui/ui_messages/{assistant_message.rs, assistant_message_tests.rs, background_task.rs}
// ├── ./crates/jcode-tui/src/tui/ui_messages/{background_task_tests.rs, edit_tool_diff_tests.rs, inline_diff_tests.rs}
// ├── ./crates/jcode-tui/src/tui/ui_messages/{message_kinds.rs, overnight.rs, scheduled.rs, scheduled_run_tests.rs}
// ├── ./crates/jcode-tui/src/tui/ui_messages/{swarm_message.rs, swarm_message_tests.rs, swarm_notification.rs}
// ├── ./crates/jcode-tui/src/tui/ui_messages/{system_message.rs, system_message_tests.rs, system_notice.rs}
// ├── ./crates/jcode-tui/src/tui/ui_messages/{system_row_tests.rs, todo_assessment_update_tests.rs, todo_card.rs}
// ├── ./crates/jcode-tui/src/tui/ui_messages/{todo_card_tests.rs, todo_completion.rs, todo_completion_tests.rs}
// ├── ./crates/jcode-tui/src/tui/ui_messages/{todo_dependency_tests.rs, todo_outcome_tests.rs, todo_tool_output_tests.rs}
// ├── ./crates/jcode-tui/src/tui/ui_messages/{tool_batch_children.rs, tool_card_tests.rs, tool_failure_row_tests.rs}
// ├── ./crates/jcode-tui/src/tui/ui_messages/{tool_memory_cards.rs, tool_render_tests.rs, tool_row_tests.rs, usage.rs}
// ├── ./crates/jcode-tui/src/tui/ui_messages/{usage_card_tests.rs} ./crates/jcode-tui/src/tui/ui_prepare/{body_builder.rs}
// ├── ./crates/jcode-tui/src/tui/ui_prepare/{body_incremental.rs, history_preview.rs}
// ├── ./crates/jcode-tui/src/tui/ui_tests/{agent_footer.rs, codemode_preview.rs, compact_agent_dms.rs, expanded_diff.rs}
// ├── ./crates/jcode-tui/src/tui/ui_tests/{info_dock.rs, inline_picker.rs, palette_topology.rs, prepare.rs}
// ├── ./crates/jcode-tui/src/tui/ui_tests/{prepare_additional_tests.rs, prepare_error_tests.rs, release_screenshots.rs}
// ├── ./crates/jcode-tui/src/tui/ui_tests/{resume_parity.rs, todo_blocker_notes.rs}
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
