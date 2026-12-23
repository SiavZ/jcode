// Purpose: Declare the message renderer modules and expose the functions the TUI frame calls.
// Invariants: Submodules see each other only through the imports listed here.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/ui_messages.rs
// ├── crates/jcode-base/src/util.rs
// ├── crates/jcode-tui/src/tui/ui_messages/agent_color_tests.rs
// ├── crates/jcode-tui/src/tui/ui_messages/assistant_message.rs
// ├── crates/jcode-tui/src/tui/ui_messages/background_progress.rs
// ├── crates/jcode-tui/src/tui/ui_messages/background_task.rs
// ├── crates/jcode-tui/src/tui/ui_messages/connection.rs
// ├── crates/jcode-tui/src/tui/ui_messages/gmail_drafts.rs
// ├── crates/jcode-tui/src/tui/ui_messages/inline_diff.rs
// ├── crates/jcode-tui/src/tui/ui_messages/kv_cache_footer.rs
// ├── crates/jcode-tui/src/tui/ui_messages/kv_cache_footer_tests.rs
// ├── crates/jcode-tui/src/tui/ui_messages/markdown_text.rs
// ├── crates/jcode-tui/src/tui/ui_messages/mcp_announcement.rs
// ├── crates/jcode-tui/src/tui/ui_messages/message_kinds.rs
// ├── crates/jcode-tui/src/tui/ui_messages/overnight.rs
// ├── crates/jcode-tui/src/tui/ui_messages/pinned_card.rs
// ├── crates/jcode-tui/src/tui/ui_messages/plain_output.rs
// ├── crates/jcode-tui/src/tui/ui_messages/plan_card.rs
// ├── crates/jcode-tui/src/tui/ui_messages/scheduled.rs
// ├── crates/jcode-tui/src/tui/ui_messages/swarm_await.rs
// ├── crates/jcode-tui/src/tui/ui_messages/swarm_completion_lanes.rs
// ├── crates/jcode-tui/src/tui/ui_messages/swarm_message.rs
// ├── crates/jcode-tui/src/tui/ui_messages/swarm_notification.rs
// ├── crates/jcode-tui/src/tui/ui_messages/system_message.rs
// ├── crates/jcode-tui/src/tui/ui_messages/system_notice.rs
// ├── crates/jcode-tui/src/tui/ui_messages/tests.rs
// ├── crates/jcode-tui/src/tui/ui_messages/todo_assessment_updates.rs
// ├── crates/jcode-tui/src/tui/ui_messages/todo_card.rs
// ├── crates/jcode-tui/src/tui/ui_messages/todo_card_details.rs
// ├── crates/jcode-tui/src/tui/ui_messages/todo_card_status.rs
// ├── crates/jcode-tui/src/tui/ui_messages/todo_completion.rs
// ├── crates/jcode-tui/src/tui/ui_messages/todo_items.rs
// ├── crates/jcode-tui/src/tui/ui_messages/todo_palette.rs
// ├── crates/jcode-tui/src/tui/ui_messages/todo_payload.rs
// ├── crates/jcode-tui/src/tui/ui_messages/todo_payload_cache.rs
// ├── crates/jcode-tui/src/tui/ui_messages/usage.rs
// ├── crates/jcode-tui/src/tui/ui_messages_cache.rs
// ├── crates/jcode-tui/src/tui/ui_messages_helpers_01.rs
// ├── crates/jcode-tui/src/tui/ui_messages_overnight_progress.rs
// ├── crates/jcode-tui/src/tui/ui_messages_todo_summary.rs
// ├── crates/jcode-tui/src/tui/ui_messages_tool_rendering.rs
// └── crates/jcode-tui/src/tui/ui_todo_stages.rs
use crate::tui::reload_notice::reload_build_transition;
#[path = "ui_messages/todo_payload_cache.rs"]
mod todo_payload_cache;
pub(super) use todo_payload_cache::clear_todo_payload_cache;
use todo_payload_cache::{TODO_PAYLOAD_CACHE, cached_todo_payload, render_todo_blocker_footer};
#[path = "ui_messages_overnight_progress.rs"]
mod overnight_progress;
use overnight_progress::{
    format_overnight_task_counts, push_wrapped_kv_line, render_overnight_progress_line,
};

#[path = "ui_messages_todo_summary.rs"]
mod todo_summary;
use todo_summary::{render_finished_todo_summary, todo_card_goal_for_group, todo_card_line};

#[path = "ui_messages/gmail_drafts.rs"]
mod gmail_drafts;
use gmail_drafts::*;
#[path = "ui_messages_tool_rendering.rs"]
mod tool_rendering;
#[cfg(test)]
pub(crate) use tool_rendering::render_tool_message;
pub(super) use tool_rendering::render_tool_message_with_status;

#[path = "ui_messages/mcp_announcement.rs"]
mod mcp_announcement;
#[path = "ui_messages/pinned_card.rs"]
mod pinned_card;
#[path = "ui_messages/todo_completion.rs"]
pub(crate) mod todo_completion;
pub(super) use pinned_card::project_pinned_todo_card;
#[path = "ui_todo_stages.rs"]
mod todo_stages;
pub(crate) use todo_stages::TodoCardAgent;
pub(crate) use todo_stages::animate_lane_spinners;
use todo_stages::{agent_roster_spans, render_todo_item_line_with_background};

use super::*;
#[path = "ui_messages_cache.rs"]
mod cache_support;
use crate::message::{
    ParsedBackgroundTaskNotification, ParsedBackgroundTaskProgressNotification,
    hosted_swarm_wait_outcome, parse_background_task_notification_markdown,
    parse_background_task_progress_notification_markdown, strip_ansi_escape_sequences,
};
pub(super) use cache_support::get_cached_message_lines;
use cache_support::{centered_wrap_width, left_pad_lines_for_centered_mode};
use jcode_tui_style::theme::{error_color, warning_color};
use std::borrow::Cow;
use unicode_width::UnicodeWidthStr;

#[path = "ui_messages/assistant_message.rs"]
mod assistant_message;
#[path = "ui_messages/background_progress.rs"]
mod background_progress;
#[path = "ui_messages/background_task.rs"]
mod background_task;
#[path = "ui_messages/inline_diff.rs"]
mod inline_diff;
#[path = "ui_messages/markdown_text.rs"]
mod markdown_text;
#[path = "ui_messages/message_kinds.rs"]
mod message_kinds;
#[path = "ui_messages/overnight.rs"]
mod overnight;
#[path = "ui_messages/plain_output.rs"]
mod plain_output;
#[path = "ui_messages/scheduled.rs"]
mod scheduled;
#[path = "ui_messages/swarm_await.rs"]
mod swarm_await;
#[path = "ui_messages/swarm_completion_lanes.rs"]
mod swarm_completion_lanes;
#[path = "ui_messages/swarm_message.rs"]
mod swarm_message;
#[path = "ui_messages/swarm_notification.rs"]
mod swarm_notification;
#[path = "ui_messages/system_message.rs"]
mod system_message;
#[path = "ui_messages/system_notice.rs"]
mod system_notice;
#[path = "ui_messages/todo_assessment_updates.rs"]
mod todo_assessment_updates;
#[path = "ui_messages/todo_card.rs"]
mod todo_card;
#[path = "ui_messages/todo_card_details.rs"]
mod todo_card_details;
#[path = "ui_messages/todo_card_status.rs"]
mod todo_card_status;
#[path = "ui_messages/todo_items.rs"]
mod todo_items;
#[path = "ui_messages/todo_palette.rs"]
mod todo_palette;
#[path = "ui_messages/todo_payload.rs"]
mod todo_payload;
use assistant_message::AssistantSegment;
pub(crate) use assistant_message::{render_assistant_message, render_reasoning_message};
use background_progress::{
    render_background_task_progress_message, render_compact_swarm_background_completion,
    render_compact_swarm_background_progress,
};
pub(crate) use background_task::render_background_task_message;
use inline_diff::{
    MAX_INLINE_DIFF_LINES, edit_tool_inline_diff_lines, expanded_diff_row, inline_diff_header,
};
pub(super) use inline_diff::{edit_tool_has_inline_diff, edit_tool_inline_diff_is_expandable};
use markdown_text::{content_has_markdown_formatting, preserve_hard_line_breaks_for_markdown};
pub(crate) use message_kinds::{is_routine_swarm_await_result, is_swarm_await_started};
pub(super) use message_kinds::{needs_message_separator, starts_with_reasoning};
pub(crate) use overnight::render_overnight_message;
use plain_output::{render_agentgrep_output_body, render_plaintext_lines};
use scheduled::{render_scheduled_session_message, render_scheduled_tool_message};
pub(crate) use swarm_await::compact_swarm_await_summary;
use swarm_await::render_compact_swarm_await;
use swarm_completion_lanes::{render_completion_lane_body, render_completion_lanes};
pub(crate) use swarm_message::render_swarm_message;
use swarm_notification::{
    SWARM_AGENT_SNAPSHOT_TITLE, render_compact_agent_notification, swarm_notification_style,
};
pub(crate) use swarm_notification::{
    SWARM_COLLAPSE_BADGE, SWARM_DIFF_COLLAPSE_BADGE, SWARM_DIFF_EXPAND_BADGE, SWARM_EXPAND_BADGE,
    is_collapsed_agent_dm, render_agent_dm_run,
};
#[cfg(test)]
use swarm_notification::{
    compact_swarm_notification, swarm_agent_color, swarm_notification_token_count,
};
pub(crate) use system_message::{
    OAUTH_LOGIN_DETAILS_MARKER, is_oauth_login_progress_card, parse_oauth_sign_in_link,
    render_system_message,
};
#[cfg(test)]
use system_notice::token_cost_color;
use system_notice::{
    normalize_system_content_for_display, render_single_line_system_notice,
    width_stable_system_title,
};
use todo_assessment_updates::render_todo_assessment_updates;
#[cfg(test)]
use todo_assessment_updates::render_todo_goal_updates;
#[cfg(test)]
pub(crate) use todo_card::render_pinned_todos_message;
use todo_card::render_todo_card;
pub(crate) use todo_card::render_todos_message;
pub(super) use todo_card::{todo_blocker_footer, todo_blocker_notes};
use todo_card_details::{
    push_todo_goal_details, push_todo_outcome_states, push_todo_plan_details, wrap_todo_detail,
};
use todo_card_status::{
    push_todo_count_pips, push_todo_item_lines, push_todo_status_pips,
    render_todo_stage_status_header,
};
pub(super) use todo_items::todo_complete_blocker_detail;
use todo_items::{
    render_todo_card_item_line, todo_card_item_spans, todo_dependency_progress,
    todo_running_dependencies,
};
pub(crate) use todo_palette::todo_border_color;
use todo_palette::{
    delivery_color, todo_confidence_color, todo_failure_color, todo_group_color, todo_label_color,
    todo_meta_color, todo_score_color, todo_warning_color,
};
pub(crate) use todo_payload::{
    TodoCardBackgroundTask, strip_todo_tool_output_headers, todo_payload_counts,
};
use todo_payload::{TodoCardPayload, parse_todo_tool_output, todo_counts};

/// Split assistant content into markdown/plan segments when it contains at
/// least one ```plan fenced block. Returns `None` when there is no plan block
/// so the common path stays on the plain markdown renderer.
#[path = "ui_messages/plan_card.rs"]
mod plan_card;
use plan_card::{render_assistant_segments, split_plan_segments};

#[path = "ui_messages/kv_cache_footer.rs"]
mod kv_cache_footer;
#[cfg(test)]
use kv_cache_footer::kv_cache_footer_summary;
use kv_cache_footer::{kv_cache_footer_body, render_kv_cache_footer};

#[path = "ui_messages/usage.rs"]
mod usage;
pub(crate) use usage::render_usage_message;

#[path = "ui_messages/connection.rs"]
mod connection;
use connection::render_connection_system_message;

struct ToolOutputTokenBadge {
    label: String,
    color: Color,
}

fn tool_output_token_badge(content: &str) -> ToolOutputTokenBadge {
    let tokens = crate::util::estimate_tokens(content);
    token_badge_for_count(tokens)
}

#[cfg(test)]
#[path = "ui_messages/agent_color_tests.rs"]
mod agent_color_tests;

#[cfg(test)]
#[path = "ui_messages/tests.rs"]
mod tests;

#[cfg(test)]
#[path = "ui_messages/kv_cache_footer_tests.rs"]
mod kv_cache_footer_tests;

include!("ui_messages_helpers_01.rs");
