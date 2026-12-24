// Purpose: Declare the UI test modules and hold the TestState struct, the render lock helper, the viewport reset and the changelog and scrollbar tests.
// Invariants: Child modules build TestState with its private fields, so the struct stays here and its TuiState impl stays in test_state.rs.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/ui_tests/mod.rs
// ├── crates/jcode-base/src/auth/status_types.rs
// ├── crates/jcode-batch-types/src/lib.rs
// ├── crates/jcode-config-types/src/display_modes.rs
// ├── crates/jcode-message-types/src/blocks.rs
// ├── crates/jcode-protocol/src/swarm_status.rs
// ├── crates/jcode-provider-core/src/tasks.rs
// ├── crates/jcode-session-types/src/lib.rs
// ├── crates/jcode-tui-messages/src/message.rs
// ├── crates/jcode-tui-render/src/chrome.rs
// ├── crates/jcode-tui/src/tui/app/runtime_types.rs
// ├── crates/jcode-tui/src/tui/dialog.rs
// ├── crates/jcode-tui/src/tui/info_widget_data.rs
// ├── crates/jcode-tui/src/tui/inline_picker.rs
// ├── crates/jcode-tui/src/tui/justrust_status.rs
// ├── crates/jcode-tui/src/tui/session_picker.rs
// ├── crates/jcode-tui/src/tui/session_picker/live_chrome_parity_tests.rs
// ├── crates/jcode-tui/src/tui/status_rows.rs
// ├── crates/jcode-tui/src/tui/sync_wait_ratio.rs
// ├── crates/jcode-tui/src/tui/ui/last_frame.rs
// ├── crates/jcode-tui/src/tui/ui/native_scrollbar.rs
// ├── crates/jcode-tui/src/tui/ui/test_render_lock.rs
// ├── crates/jcode-tui/src/tui/ui_changelog.rs
// ├── crates/jcode-tui/src/tui/ui_inline_image/geometry.rs
// ├── crates/jcode-tui/src/tui/ui_tests/agent_footer.rs
// ├── crates/jcode-tui/src/tui/ui_tests/basic.rs
// ├── crates/jcode-tui/src/tui/ui_tests/browser_summary_tests.rs
// ├── crates/jcode-tui/src/tui/ui_tests/cloud_directories.rs
// ├── crates/jcode-tui/src/tui/ui_tests/codemode_preview.rs
// ├── crates/jcode-tui/src/tui/ui_tests/compact_agent_dms.rs
// ├── crates/jcode-tui/src/tui/ui_tests/diagrams.rs
// ├── crates/jcode-tui/src/tui/ui_tests/expanded_diff.rs
// ├── crates/jcode-tui/src/tui/ui_tests/info_dock.rs
// ├── crates/jcode-tui/src/tui/ui_tests/inline_picker.rs
// ├── crates/jcode-tui/src/tui/ui_tests/onboarding.rs
// ├── crates/jcode-tui/src/tui/ui_tests/palette_topology.rs
// ├── crates/jcode-tui/src/tui/ui_tests/pinned_todo_regressions.rs
// ├── crates/jcode-tui/src/tui/ui_tests/prepare.rs
// ├── crates/jcode-tui/src/tui/ui_tests/preview_redraw_schedule.rs
// ├── crates/jcode-tui/src/tui/ui_tests/queued_reminders.rs
// ├── crates/jcode-tui/src/tui/ui_tests/release_screenshots.rs
// ├── crates/jcode-tui/src/tui/ui_tests/rendering.rs
// ├── crates/jcode-tui/src/tui/ui_tests/resume_parity.rs
// ├── crates/jcode-tui/src/tui/ui_tests/scrollbar_overlay.rs
// ├── crates/jcode-tui/src/tui/ui_tests/swarm_buffer.rs
// ├── crates/jcode-tui/src/tui/ui_tests/test_state.rs
// ├── crates/jcode-tui/src/tui/ui_tests/todo_blocker_notes.rs
// ├── crates/jcode-tui/src/tui/ui_tests/tools.rs
// └── external: ratatui [test]
use super::*;

mod agent_footer;
mod browser_summary_tests;
mod cloud_directories;
mod codemode_preview;
mod compact_agent_dms;
mod preview_redraw_schedule;
mod queued_reminders;
mod release_screenshots;
mod resume_parity;
mod test_state;
use crate::tui::session_picker;
use crate::tui::ui::tools_ui;

#[path = "../session_picker/live_chrome_parity_tests.rs"]
mod picker_chrome_parity;

/// Delegates to the single shared render-state lock so viewport-snapshot tests
/// serialize against every other rendering test, not just each other (#593).
fn viewport_snapshot_test_lock() -> crate::tui::ui::RenderStateTestGuard {
    crate::tui::ui::render_state_test_lock()
}

#[test]
fn parse_changelog_from_supports_timestamped_entries() {
    let changelog = concat!(
        "abc123\x1ev1.2.2\x1e1711234500\x1eCut release\x1f",
        "def456\x1e\x1e1711234600\x1eFix follow-up"
    );

    let entries = parse_changelog_from(changelog);
    assert_eq!(entries.len(), 2);
    assert_eq!(entries[0].hash, "abc123");
    assert_eq!(entries[0].tag, "v1.2.2");
    assert_eq!(entries[0].timestamp, Some(1711234500));
    assert_eq!(entries[0].subject, "Cut release");
    assert_eq!(entries[1].timestamp, Some(1711234600));
}

#[test]
fn group_changelog_entries_includes_release_times() {
    let entries = vec![
        ChangelogEntry {
            hash: "aaa111",
            tag: "",
            timestamp: Some(1711235600),
            subject: "Latest unreleased fix",
        },
        ChangelogEntry {
            hash: "bbb222",
            tag: "v1.2.2",
            timestamp: Some(1711234500),
            subject: "Cut release",
        },
        ChangelogEntry {
            hash: "ccc333",
            tag: "",
            timestamp: Some(1711234400),
            subject: "Earlier release commit",
        },
    ];

    let groups = group_changelog_entries(&entries, "v1.2.3 (deadbee)", "2024-03-23 16:46:40 +0000");

    assert_eq!(groups.len(), 2);
    assert_eq!(groups[0].version, "v1.2.3 (unreleased)");
    assert_eq!(
        groups[0].released_at.as_deref(),
        Some("2024-03-23 16:46 UTC")
    );
    assert_eq!(groups[0].entries, vec!["Latest unreleased fix"]);

    assert_eq!(groups[1].version, "v1.2.2");
    assert_eq!(
        groups[1].released_at.as_deref(),
        Some("2024-03-23 22:55 UTC")
    );
    assert_eq!(
        groups[1].entries,
        vec!["Cut release", "Earlier release commit"]
    );
}

#[test]
fn parse_changelog_from_supports_legacy_entries_without_timestamps() {
    let entries = parse_changelog_from("abc123:v1.2.2:Legacy entry");
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0].hash, "abc123");
    assert_eq!(entries[0].tag, "v1.2.2");
    assert_eq!(entries[0].timestamp, None);
    assert_eq!(entries[0].subject, "Legacy entry");
}

#[test]
fn split_native_scrollbar_area_reserves_one_column_when_enabled() {
    let (content, scrollbar) = split_native_scrollbar_area(Rect::new(3, 4, 20, 8), true);
    assert_eq!(content, Rect::new(3, 4, 19, 8));
    assert_eq!(scrollbar, Some(Rect::new(22, 4, 1, 8)));
}

#[test]
fn split_native_scrollbar_area_skips_tiny_regions() {
    let (content, scrollbar) = split_native_scrollbar_area(Rect::new(1, 2, 1, 5), true);
    assert_eq!(content, Rect::new(1, 2, 1, 5));
    assert!(scrollbar.is_none());
}

#[test]
fn left_aligned_content_inset_only_applies_when_not_centered() {
    assert_eq!(left_aligned_content_inset(40, true), 0);
    assert_eq!(left_aligned_content_inset(40, false), 1);
    assert_eq!(left_aligned_content_inset(1, false), 0);
}

#[test]
fn native_scrollbar_visibility_requires_overflow() {
    assert!(!native_scrollbar_visible(false, 20, 5));
    assert!(!native_scrollbar_visible(true, 0, 5));
    assert!(!native_scrollbar_visible(true, 5, 5));
    assert!(!native_scrollbar_visible(true, 4, 5));
    assert!(native_scrollbar_visible(true, 6, 5));
}

#[derive(Clone, Default)]
struct TestState {
    dialog: Option<std::rc::Rc<crate::tui::dialog::Dialog>>,
    auth: Option<crate::auth::AuthStatus>,
    session_picker: Option<std::rc::Rc<std::cell::RefCell<session_picker::SessionPicker>>>,
    unfocused: bool,
    input: String,
    cursor_pos: usize,
    provider_name: Option<String>,
    provider_model: Option<String>,
    working_dir: Option<String>,
    info_widget_data: info_widget::InfoWidgetData,
    suppress_info_widgets: bool,
    display_messages: Vec<DisplayMessage>,
    messages_version: u64,
    streaming_text: String,
    streaming_tools: Vec<ToolCall>,
    batch_progress: Option<crate::bus::BatchProgress>,
    queued_messages: Vec<String>,
    pending_soft_interrupts: Vec<String>,
    interleave_message: Option<String>,
    status: ProcessingStatus,
    queue_mode: bool,
    active_skill: Option<String>,
    centered_mode: bool,
    diff_mode_override: Option<crate::config::DiffDisplayMode>,
    anim_elapsed: f32,
    now_ms: u64,
    time_since_activity: Option<Duration>,
    time_since_last_response: Option<Duration>,
    /// `Some(pending)` overrides the trait's conservative default.
    stream_reveal_pending: Option<bool>,
    remote_startup_phase_active: bool,
    inline_view_state: Option<crate::tui::InlineViewState>,
    inline_interactive_state: Option<crate::tui::InlineInteractiveState>,
    changelog_scroll: Option<usize>,
    help_scroll: Option<usize>,
    chat_native_scrollbar: bool,
    onboarding_preview: bool,
    suggestions: Vec<(String, String)>,
    command_suggestions: Vec<(String, &'static str)>,
    compacted_hidden_user_prompts: usize,
    side_pane_images: Vec<crate::session::RenderedImage>,
    pin_images: bool,
    inline_images_visible: bool,
    image_expand_level: Option<crate::tui::ImageExpandLevel>,
    cache_ttl_status: Option<crate::tui::CacheTtlInfo>,
    openai_reset_hint: Option<&'static str>,
    status_notice: Option<String>,
    time_since_user_interaction: Option<Duration>,
    swarm_members: Vec<crate::protocol::SwarmMemberStatus>,
    native_tasks: Vec<jcode_provider_core::ProviderTask>,
    background_task_rows: Vec<crate::tui::BackgroundTaskRow>,
    transcript_swarm_members: Option<Vec<crate::protocol::SwarmMemberStatus>>,
    swarm_panel_selected: usize,
    swarm_panel_focused: bool,
    pinned_todos_payload: Option<String>,
    justrust_status: Option<crate::tui::justrust_status::StatusRow>,
    sync_wait_ratio_row: Option<crate::tui::sync_wait_ratio::SyncWaitRow>,
    swarm_panel_full_page: bool,
    /// First transcript line shown when scrolled; `Some` pauses auto-follow.
    scroll_top_line: Option<usize>,
}

fn reset_prompt_viewport_state_for_test() {
    TEST_PROMPT_VIEWPORT_STATE.with(|state| {
        *state.borrow_mut() = PromptViewportState::default();
    });
}

#[path = "pinned_todo_regressions.rs"]
mod pinned_todo_regressions;
mod todo_blocker_notes;

#[path = "basic.rs"]
mod basic;
#[path = "diagrams.rs"]
mod diagrams;
#[path = "expanded_diff.rs"]
mod expanded_diff;
#[path = "info_dock.rs"]
mod info_dock;
#[path = "inline_picker.rs"]
mod inline_picker;
#[path = "onboarding.rs"]
mod onboarding;
#[path = "palette_topology.rs"]
mod palette_topology;
#[path = "prepare.rs"]
mod prepared_messages_tests;
#[path = "rendering.rs"]
mod rendering;
#[path = "scrollbar_overlay.rs"]
mod scrollbar_overlay;
#[path = "swarm_buffer.rs"]
mod swarm_buffer;
#[path = "tools.rs"]
mod tools;
