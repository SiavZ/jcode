// Purpose: Estimate memory held by app-owned buffers, overlays, pending prompts and string state for the debug memory profile.
// Invariants: Estimates read field capacities through a shared reference and never mutate app state.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/debug_profile/owned.rs
// ├── crates/jcode-base/src/process_memory.rs
// ├── crates/jcode-base/src/session.rs
// ├── crates/jcode-tui/src/tui/app.rs
// ├── crates/jcode-tui/src/tui/app/debug_profile/summary.rs
// ├── crates/jcode-tui/src/tui/app/pending_actions.rs
// ├── crates/jcode-tui/src/tui/app/runtime_types.rs
// └── external: serde_json [runtime]
use super::summary::nested_usize;
use super::*;

impl App {
    pub(super) fn debug_app_owned_memory_profile(&self) -> serde_json::Value {
        let streaming_markdown_renderer =
            self.streaming_md_renderer.borrow().debug_memory_profile();
        let inline_view = self
            .inline_view_state
            .as_ref()
            .map(|state| state.debug_memory_profile())
            .unwrap_or_else(|| serde_json::json!({"present": false, "total_estimate_bytes": 0}));
        let inline_interactive = self
            .inline_interactive_state
            .as_ref()
            .map(|state| state.debug_memory_profile())
            .unwrap_or_else(|| serde_json::json!({"present": false, "total_estimate_bytes": 0}));
        let pending_remote_message_bytes = self
            .rate_limit_pending_message
            .as_ref()
            .map(estimate_pending_remote_message_bytes)
            .unwrap_or(0);
        let pending_split_prompt_bytes = self
            .pending_split_prompt
            .as_ref()
            .map(estimate_pending_split_prompt_bytes)
            .unwrap_or(0);
        let pending_catchup_resume_bytes = self
            .pending_catchup_resume
            .as_ref()
            .map(estimate_pending_catchup_resume_bytes)
            .unwrap_or(0);
        let in_flight_catchup_resume_bytes = self
            .in_flight_catchup_resume
            .as_ref()
            .map(estimate_pending_catchup_resume_bytes)
            .unwrap_or(0);
        let input_undo_stack_bytes: usize = self
            .input_undo_stack
            .iter()
            .map(|(text, _, _, _, _)| text.capacity())
            .sum();
        let stashed_input_bytes = self
            .stashed_input
            .as_ref()
            .map(|(text, _, _, _, _)| text.capacity())
            .unwrap_or(0);
        let pending_soft_interrupts_bytes: usize = self
            .pending_soft_interrupts
            .iter()
            .map(|value| value.capacity())
            .sum();
        let pending_soft_interrupt_requests_bytes: usize = self
            .pending_soft_interrupt_requests
            .iter()
            .map(|(_, value)| value.capacity())
            .sum();
        let reload_info_bytes: usize = self.reload_info.iter().map(|value| value.capacity()).sum();
        let catchup_return_stack_bytes: usize = self
            .catchup_return_stack
            .iter()
            .map(|value| value.capacity())
            .sum();
        let tool_tracking_bytes: usize = self
            .tool_call_ids
            .iter()
            .map(|value| value.capacity())
            .sum::<usize>()
            + self
                .tool_result_ids
                .iter()
                .map(|value| value.capacity())
                .sum::<usize>();
        let remote_sessions_bytes: usize = self
            .remote_sessions
            .iter()
            .map(|value| value.capacity())
            .sum();
        let remote_swarm_members_json_bytes =
            crate::process_memory::estimate_json_bytes(&self.remote_swarm_members);
        let swarm_plan_items_json_bytes =
            crate::process_memory::estimate_json_bytes(&self.swarm_plan_items);
        let remote_side_pane_images_bytes =
            estimate_rendered_images_bytes(&self.remote_side_pane_images);
        let session_picker = self
            .session_picker_overlay
            .as_ref()
            .map(|overlay| overlay.borrow().debug_memory_profile())
            .unwrap_or_else(|| serde_json::json!({"present": false, "total_estimate_bytes": 0}));
        let login_picker = self
            .login_picker_overlay
            .as_ref()
            .map(|overlay| overlay.borrow().debug_memory_profile())
            .unwrap_or_else(|| serde_json::json!({"present": false, "total_estimate_bytes": 0}));
        let account_picker = self
            .account_picker_overlay
            .as_ref()
            .map(|overlay| overlay.borrow().debug_memory_profile())
            .unwrap_or_else(|| serde_json::json!({"present": false, "total_estimate_bytes": 0}));
        let usage_overlay = self
            .usage_overlay
            .as_ref()
            .map(|overlay| overlay.borrow().debug_memory_profile())
            .unwrap_or_else(|| serde_json::json!({"present": false, "total_estimate_bytes": 0}));
        let debug_trace_events_bytes: usize = self
            .debug_trace
            .events
            .iter()
            .map(|event| event.kind.capacity() + event.detail.capacity())
            .sum();
        let string_state_bytes = self.observe_page_markdown.capacity()
            + self.split_view_markdown.capacity()
            + self
                .status_notice
                .as_ref()
                .map(|(value, _)| value.capacity())
                .unwrap_or(0)
            + self
                .interleave_message
                .as_ref()
                .map(|value| value.capacity())
                .unwrap_or(0)
            + self
                .pending_split_startup_message
                .as_ref()
                .map(|value| value.capacity())
                .unwrap_or(0)
            + self
                .pending_split_parent_session_id
                .as_ref()
                .map(|value| value.capacity())
                .unwrap_or(0)
            + self
                .pending_split_model_override
                .as_ref()
                .map(|value| value.capacity())
                .unwrap_or(0)
            + self
                .pending_split_provider_key_override
                .as_ref()
                .map(|value| value.capacity())
                .unwrap_or(0)
            + self
                .pending_split_label
                .as_ref()
                .map(|value| value.capacity())
                .unwrap_or(0)
            + self
                .rate_limit_pending_message
                .as_ref()
                .and_then(|message| message.system_reminder.as_ref())
                .map(|value| value.capacity())
                .unwrap_or(0)
            + self
                .ambient_system_prompt
                .as_ref()
                .map(|value| value.capacity())
                .unwrap_or(0)
            + self
                .last_stream_error
                .as_ref()
                .map(|value| value.capacity())
                .unwrap_or(0)
            + self
                .active_skill
                .as_ref()
                .map(|value| value.capacity())
                .unwrap_or(0)
            + self
                .provider_session_id
                .as_ref()
                .map(|value| value.capacity())
                .unwrap_or(0)
            + self
                .upstream_provider
                .as_ref()
                .map(|value| value.capacity())
                .unwrap_or(0)
            + self
                .connection_type
                .as_ref()
                .map(|value| value.capacity())
                .unwrap_or(0)
            + self
                .status_detail
                .as_ref()
                .map(|value| value.capacity())
                .unwrap_or(0)
            + self
                .remote_provider_name
                .as_ref()
                .map(|value| value.capacity())
                .unwrap_or(0)
            + self
                .remote_provider_model
                .as_ref()
                .map(|value| value.capacity())
                .unwrap_or(0)
            + self
                .remote_reasoning_effort
                .as_ref()
                .map(|value| value.capacity())
                .unwrap_or(0)
            + self
                .remote_service_tier
                .as_ref()
                .map(|value| value.capacity())
                .unwrap_or(0)
            + self
                .remote_transport
                .as_ref()
                .map(|value| value.capacity())
                .unwrap_or(0)
            + self
                .remote_server_version
                .as_ref()
                .map(|value| value.capacity())
                .unwrap_or(0)
            + self
                .remote_server_short_name
                .as_ref()
                .map(|value| value.capacity())
                .unwrap_or(0)
            + self
                .remote_server_icon
                .as_ref()
                .map(|value| value.capacity())
                .unwrap_or(0)
            + self
                .remote_session_id
                .as_ref()
                .map(|value| value.capacity())
                .unwrap_or(0)
            + self
                .pending_migration
                .as_ref()
                .map(|value| value.capacity())
                .unwrap_or(0)
            + self
                .resume_session_id
                .as_ref()
                .map(|value| value.capacity())
                .unwrap_or(0);

        let totals = serde_json::json!({
            "pending_remote_message_bytes": pending_remote_message_bytes,
            "pending_split_prompt_bytes": pending_split_prompt_bytes,
            "pending_catchup_resume_bytes": pending_catchup_resume_bytes,
            "in_flight_catchup_resume_bytes": in_flight_catchup_resume_bytes,
            "input_undo_stack_bytes": input_undo_stack_bytes,
            "stashed_input_bytes": stashed_input_bytes,
            "pending_soft_interrupts_bytes": pending_soft_interrupts_bytes,
            "pending_soft_interrupt_requests_bytes": pending_soft_interrupt_requests_bytes,
            "reload_info_bytes": reload_info_bytes,
            "catchup_return_stack_bytes": catchup_return_stack_bytes,
            "tool_tracking_bytes": tool_tracking_bytes,
            "remote_sessions_bytes": remote_sessions_bytes,
            "remote_swarm_members_json_bytes": remote_swarm_members_json_bytes,
            "swarm_plan_items_json_bytes": swarm_plan_items_json_bytes,
            "remote_side_pane_images_bytes": remote_side_pane_images_bytes,
            "debug_trace_events_bytes": debug_trace_events_bytes,
            "string_state_bytes": string_state_bytes,
            "session_picker_bytes": nested_usize(&session_picker, &["total_estimate_bytes"]),
            "login_picker_bytes": nested_usize(&login_picker, &["total_estimate_bytes"]),
            "account_picker_bytes": nested_usize(&account_picker, &["total_estimate_bytes"]),
            "usage_overlay_bytes": nested_usize(&usage_overlay, &["total_estimate_bytes"]),
            "inline_view_bytes": nested_usize(&inline_view, &["total_estimate_bytes"]),
            "inline_interactive_bytes": nested_usize(&inline_interactive, &["total_estimate_bytes"]),
            "streaming_markdown_renderer_bytes": nested_usize(&streaming_markdown_renderer, &["total_estimate_bytes"]),
        });

        let total_estimate_bytes = totals
            .as_object()
            .map(|map| map.values().filter_map(|value| value.as_u64()).sum::<u64>())
            .unwrap_or(0);

        serde_json::json!({
            "pending_remote_message": {
                "present": self.rate_limit_pending_message.is_some(),
                "estimate_bytes": pending_remote_message_bytes,
            },
            "pending_split_prompt": {
                "present": self.pending_split_prompt.is_some(),
                "estimate_bytes": pending_split_prompt_bytes,
            },
            "catchup": {
                "pending_estimate_bytes": pending_catchup_resume_bytes,
                "in_flight_estimate_bytes": in_flight_catchup_resume_bytes,
                "return_stack_bytes": catchup_return_stack_bytes,
            },
            "pending_interrupts": {
                "soft_interrupts_count": self.pending_soft_interrupts.len(),
                "soft_interrupts_bytes": pending_soft_interrupts_bytes,
                "requests_count": self.pending_soft_interrupt_requests.len(),
                "requests_bytes": pending_soft_interrupt_requests_bytes,
            },
            "input_history": {
                "undo_entries": self.input_undo_stack.len(),
                "undo_stack_bytes": input_undo_stack_bytes,
                "stashed_input_bytes": stashed_input_bytes,
            },
            "remote_state_extra": {
                "remote_sessions_count": self.remote_sessions.len(),
                "remote_sessions_bytes": remote_sessions_bytes,
                "remote_swarm_members_count": self.remote_swarm_members.len(),
                "remote_swarm_members_json_bytes": remote_swarm_members_json_bytes,
                "swarm_plan_items_count": self.swarm_plan_items.len(),
                "swarm_plan_items_json_bytes": swarm_plan_items_json_bytes,
            },
            "images_and_views": {
                "remote_side_pane_images_count": self.remote_side_pane_images.len(),
                "remote_side_pane_images_bytes": remote_side_pane_images_bytes,
                "observe_page_markdown_bytes": self.observe_page_markdown.capacity(),
                "split_view_markdown_bytes": self.split_view_markdown.capacity(),
            },
            "tool_tracking": {
                "tool_call_ids_count": self.tool_call_ids.len(),
                "tool_result_ids_count": self.tool_result_ids.len(),
                "estimate_bytes": tool_tracking_bytes,
            },
            "debug": {
                "trace_enabled": self.debug_trace.enabled,
                "trace_event_count": self.debug_trace.events.len(),
                "trace_event_bytes": debug_trace_events_bytes,
                "reload_info_bytes": reload_info_bytes,
            },
            "string_state": {
                "estimate_bytes": string_state_bytes,
            },
            "overlays": {
                "session_picker": session_picker,
                "login_picker": login_picker,
                "account_picker": account_picker,
                "usage_overlay": usage_overlay,
            },
            "inline": {
                "view": inline_view,
                "interactive": inline_interactive,
            },
            "streaming_markdown_renderer": streaming_markdown_renderer,
            "totals": totals,
            "total_estimate_bytes": total_estimate_bytes,
        })
    }
}

fn estimate_pending_remote_message_bytes(value: &PendingRemoteMessage) -> usize {
    value.content.capacity()
        + estimate_pending_images_bytes(&value.images)
        + value
            .system_reminder
            .as_ref()
            .map(|text| text.capacity())
            .unwrap_or(0)
}

fn estimate_pending_split_prompt_bytes(value: &PendingSplitPrompt) -> usize {
    value.content.capacity() + estimate_pending_images_bytes(&value.images)
}

fn estimate_pending_catchup_resume_bytes(value: &PendingCatchupResume) -> usize {
    value.target_session_id.capacity()
        + value
            .source_session_id
            .as_ref()
            .map(|text| text.capacity())
            .unwrap_or(0)
}

pub(super) fn estimate_pending_images_bytes(values: &[(String, String)]) -> usize {
    values
        .iter()
        .map(|(media_type, data)| media_type.capacity() + data.capacity())
        .sum()
}

pub(super) fn estimate_rendered_images_bytes(images: &[crate::session::RenderedImage]) -> usize {
    images
        .iter()
        .map(|image| {
            image.media_type.capacity()
                + image.data.capacity()
                + image
                    .label
                    .as_ref()
                    .map(|label| label.capacity())
                    .unwrap_or(0)
        })
        .sum()
}
