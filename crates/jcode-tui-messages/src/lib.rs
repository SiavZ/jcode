// Purpose: Expose shared display rows, viewport anchors, frame sections, render caching and swarm previews.
// Invariants: Retain the Jarvis namespace and the root exports used by transcript preparation and navigation.
// Outbound module/file tree:
// crates/jcode-tui-messages/src/lib.rs
// ├── crates/jcode-tui-messages/src/anchor.rs
// ├── crates/jcode-tui-messages/src/cache.rs
// ├── crates/jcode-tui-messages/src/jarvis.rs
// ├── crates/jcode-tui-messages/src/message.rs
// ├── crates/jcode-tui-messages/src/prepared.rs
// ├── crates/jcode-tui-messages/src/swarm_collapse.rs
// └── crates/jcode-tui-messages/src/wrapped_line_map.rs
// Inbound consuming file tree:
// crates/jcode-tui-messages/src/lib.rs
// ├── crates/jcode-tui/src/tui/app/auth/completion.rs
// ├── crates/jcode-tui/src/tui/app/auth_progress.rs
// ├── crates/jcode-tui/src/tui/app/cache_baseline.rs
// ├── crates/jcode-tui/src/tui/app/cache_misses.rs
// ├── crates/jcode-tui/src/tui/app/jarvis_listen/dispatch.rs
// ├── crates/jcode-tui/src/tui/app/pending_actions.rs
// ├── crates/jcode-tui/src/tui/app/remote/server_events/history/transcript.rs
// ├── crates/jcode-tui/src/tui/app/remote/server_events/injections.rs
// ├── crates/jcode-tui/src/tui/app/remote/server_events/notifications.rs
// ├── crates/jcode-tui/src/tui/app/remote_notifications.rs
// ├── crates/jcode-tui/src/tui/app/remote_notifications/content.rs
// ├── crates/jcode-tui/src/tui/app/remote_notifications/file_activity_tests.rs
// ├── crates/jcode-tui/src/tui/app/remote_notifications/tests.rs
// ├── crates/jcode-tui/src/tui/app/remote_notifications_presentation.rs
// ├── crates/jcode-tui/src/tui/app/remote_tests/swarm_delivery.rs
// ├── crates/jcode-tui/src/tui/app/remote_tests/swarm_delivery/agent_completion.rs
// ├── crates/jcode-tui/src/tui/app/runtime_types.rs
// ├── crates/jcode-tui/src/tui/app/terminal_setup_command.rs
// ├── crates/jcode-tui/src/tui/app/tests/oauth_login_progress.rs
// ├── crates/jcode-tui/src/tui/app/tests/resize_anchor.rs
// ├── crates/jcode-tui/src/tui/app/tests/scroll_copy_02/part_02/image_clicks.rs
// ├── crates/jcode-tui/src/tui/app/tests/scroll_copy_02/part_02/image_zoom.rs
// ├── crates/jcode-tui/src/tui/app/tests/scroll_copy_03/grouped_dm_badge.rs
// ├── crates/jcode-tui/src/tui/app/tests/scroll_copy_03/transcript_overlays.rs
// ├── crates/jcode-tui/src/tui/app/turn_fields.rs
// ├── crates/jcode-tui/src/tui/core.rs
// ├── crates/jcode-tui/src/tui/memory_profile.rs
// ├── crates/jcode-tui/src/tui/mod_helpers_01.rs
// ├── crates/jcode-tui/src/tui/render_state.rs
// ├── crates/jcode-tui/src/tui/ui_messages/swarm_message.rs
// ├── crates/jcode-tui/src/tui/ui_messages/swarm_message_tests.rs
// ├── crates/jcode-tui/src/tui/ui_messages/swarm_notification.rs
// ├── crates/jcode-tui/src/tui/ui_messages/system_message.rs
// ├── crates/jcode-tui/src/tui/ui_messages/system_row_tests.rs
// └── crates/jcode-tui/src/tui/ui_tools/usage_header.rs
#![deny(unsafe_code)]
mod anchor;
mod cache;
pub mod jarvis;
mod message;
mod prepared;
mod swarm_collapse;
mod wrapped_line_map;

pub use anchor::{
    Anchor, ContentPos, anchor_at_row, content_pos_at_row, message_row_ranges, resolve,
    resolve_content_pos,
};
pub use cache::{
    MessageCacheContext, centered_wrap_width, clear_message_cache, get_cached_message_lines,
    left_pad_lines_for_centered_mode, project_cached_message_lines,
};
pub use message::{
    DisplayMessage, TranscriptPreviewLabels, display_messages_from_rendered_messages,
    latest_user_transcript_preview, normalize_transcript_preview_text, transcript_preview_line,
    transcript_preview_lines, truncate_transcript_preview,
};
pub use prepared::{
    CopyTarget, EditToolRange, ImageRegion, ImageRegionRender, MessageBoundary, PreparedChatFrame,
    PreparedMessages, PreparedSection, PreparedSectionKind,
};
pub use swarm_collapse::{
    CollapsibleSwarmContent, SWARM_INLINE_BODY_MAX_CHARS, collapse_long_swarm_content,
    encode_collapsible_swarm_content, parse_collapsible_swarm_content, swarm_preview_line,
    toggle_collapsible_swarm_content,
};
pub use wrapped_line_map::WrappedLineMap;
