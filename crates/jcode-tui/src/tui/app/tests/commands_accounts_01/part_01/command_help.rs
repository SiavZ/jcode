// Purpose: Check command topics, log markers, provider coverage and synthetic commit and triage prompts.
// Invariants: Help stays descriptive and only explicit actions start turns or write markers.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/tests/commands_accounts_01/part_01/command_help.rs
// ├── crates/jcode-tui/src/tui/app/commands/release.rs
// ├── crates/jcode-tui/src/tui/app/input/submission.rs
// ├── crates/jcode-tui/src/tui/app/navigation/mouse.rs
// ├── crates/jcode-tui/src/tui/app/state_ui.rs
// ├── crates/jcode-tui/src/tui/app/tests/support_failover/part_01.rs
// └── external: crossterm [test]
use super::*;

#[test]
fn test_help_topic_shows_command_details() {
    let mut app = create_test_app();
    app.input = "/help compact".to_string();
    app.submit_input();

    let msg = app
        .display_messages()
        .last()
        .expect("missing help response");
    assert_eq!(msg.role, "system");
    assert!(msg.content.contains("/compact"));
    assert!(msg.content.contains("background"));
    assert!(msg.content.contains("/compact mode"));
}

#[test]
fn test_help_topic_shows_provider_test_coverage_command_details() {
    let mut app = create_test_app();
    app.input = "/help provider-test-coverage".to_string();
    app.submit_input();

    let msg = app
        .display_messages()
        .last()
        .expect("missing help response");
    assert_eq!(msg.role, "system");
    assert!(msg.content.contains("/provider-test-coverage"));
    assert!(msg.content.contains("live verification evidence"));
    assert!(msg.content.contains("readiness gaps"));
}

#[test]
fn test_help_topic_shows_log_command_details() {
    let mut app = create_test_app();
    app.input = "/help log".to_string();
    app.submit_input();

    let msg = app
        .display_messages()
        .last()
        .expect("missing help response");
    assert_eq!(msg.role, "system");
    assert!(msg.content.contains("/log mark [note]"));
    assert!(msg.content.contains("JCODE_LOG_MARK"));
}

#[test]
fn slash_log_mark_reports_marker_and_note() {
    let mut app = create_test_app();
    app.input = "/log mark before repro".to_string();
    app.submit_input();

    let msg = app
        .display_messages()
        .last()
        .expect("missing log mark response");
    assert_eq!(msg.role, "system");
    assert!(msg.content.contains("Log mark written: logmark-"));
    assert!(msg.content.contains("JCODE_LOG_MARK"));
    assert!(msg.content.contains("Note: before repro"));
}

#[test]
fn slash_log_without_mark_shows_usage() {
    let mut app = create_test_app();
    app.input = "/log".to_string();
    app.submit_input();

    let msg = app
        .display_messages()
        .last()
        .expect("missing log usage response");
    assert_eq!(msg.role, "error");
    assert!(msg.content.contains("Usage: /log mark [note]"));
}

#[test]
fn slash_provider_test_coverage_without_args_shows_cli_style_summary() {
    let mut app = create_test_app();
    app.input = "/provider-test-coverage".to_string();
    app.submit_input();

    assert!(app.model_status_scroll.is_some());
    assert!(
        app.model_status_content
            .starts_with("Live provider/model E2E coverage"),
        "unexpected content: {}",
        app.model_status_content
    );
    assert!(
        app.model_status_content.contains("Coverage:")
            || app
                .model_status_content
                .contains("Status: no verification ledger found"),
        "unexpected content: {}",
        app.model_status_content
    );
}

#[test]
fn slash_provider_test_coverage_with_args_shows_provider_detail() {
    let mut app = create_test_app();
    app.input = "/provider-test-coverage fpt FPT.AI-KIE-v1.7".to_string();
    app.submit_input();

    assert!(app.model_status_scroll.is_some());
    assert!(
        app.model_status_content
            .starts_with("# Provider test coverage")
    );
    assert!(app.model_status_content.contains("Provider: fpt"));
    assert!(app.model_status_content.contains("Model: FPT.AI-KIE-v1.7"));
}

#[test]
fn slash_provider_test_coverage_overlay_scrolls_with_mouse_wheel() {
    let mut app = create_test_app();
    app.input = "/provider-test-coverage".to_string();
    app.submit_input();

    assert_eq!(app.model_status_scroll, Some(0));

    let scroll_only = app.handle_mouse_event(crossterm::event::MouseEvent {
        kind: crossterm::event::MouseEventKind::ScrollDown,
        column: 10,
        row: 10,
        modifiers: crossterm::event::KeyModifiers::empty(),
    });
    assert!(scroll_only);
    assert!(app.model_status_scroll.unwrap_or(0) > 0);

    let before = app.model_status_scroll.unwrap_or(0);
    let scroll_only = app.handle_mouse_event(crossterm::event::MouseEvent {
        kind: crossterm::event::MouseEventKind::ScrollUp,
        column: 10,
        row: 10,
        modifiers: crossterm::event::KeyModifiers::empty(),
    });
    assert!(scroll_only);
    assert!(app.model_status_scroll.unwrap_or(usize::MAX) < before);
}

#[test]
fn test_help_topic_shows_btw_command_details() {
    let mut app = create_test_app();
    app.input = "/help btw".to_string();
    app.submit_input();

    let msg = app
        .display_messages()
        .last()
        .expect("missing help response");
    assert_eq!(msg.role, "system");
    assert!(msg.content.contains("/btw <question>"));
    assert!(msg.content.contains("Forks (splits) the session"));
}

#[test]
fn test_help_topic_shows_fork_command_details() {
    let mut app = create_test_app();
    app.input = "/help fork".to_string();
    app.submit_input();

    let msg = app
        .display_messages()
        .last()
        .expect("missing help response");
    assert_eq!(msg.role, "system");
    assert!(msg.content.contains("/fork <prompt>"));
    assert!(msg.content.contains("Alias for /fork"));
}

#[test]
fn test_help_topic_shows_git_command_details() {
    let mut app = create_test_app();
    app.input = "/help git".to_string();
    app.submit_input();

    let msg = app
        .display_messages()
        .last()
        .expect("missing help response");
    assert_eq!(msg.role, "system");
    assert!(msg.content.contains("/git"));
    assert!(msg.content.contains("git status --short --branch"));
    assert!(msg.content.contains("/git status"));
}

#[test]
fn test_help_topic_shows_commit_command_details() {
    let mut app = create_test_app();
    app.input = "/help commit".to_string();
    app.submit_input();

    let msg = app
        .display_messages()
        .last()
        .expect("missing help response");
    assert_eq!(msg.role, "system");
    assert!(msg.content.contains("/commit"));
    assert!(msg.content.contains("logical commits"));
    assert!(msg.content.contains("preserve unrelated work"));
}

#[test]
fn test_commit_command_starts_synthetic_user_turn() {
    let mut app = create_test_app();
    app.input = "/commit".to_string();
    app.submit_input();

    assert!(app.is_processing);
    assert!(app.pending_turn);
    let notice = app
        .display_messages()
        .last()
        .expect("missing launch notice");
    assert_eq!(notice.role, "system");
    assert!(notice.content.contains("Starting logical commits"));
}

#[test]
fn test_commit_push_command_starts_synthetic_user_turn() {
    let mut app = create_test_app();
    app.input = "/commit-push".to_string();
    app.submit_input();

    assert!(app.is_processing);
    assert!(app.pending_turn);
    let notice = app
        .display_messages()
        .last()
        .expect("missing launch notice");
    assert_eq!(notice.role, "system");
    assert!(notice.content.contains("Starting logical commits + push"));
}

#[test]
fn test_help_topic_shows_commit_push_command_details() {
    let mut app = create_test_app();
    app.input = "/help commit-push".to_string();
    app.submit_input();

    let msg = app
        .display_messages()
        .last()
        .expect("missing help response");
    assert_eq!(msg.role, "system");
    assert!(msg.content.contains("/commit-push"));
    assert!(msg.content.contains("push"));
}

#[test]
fn test_triage_command_starts_synthetic_user_turn() {
    let mut app = create_test_app();
    app.input = "/triage".to_string();
    app.submit_input();

    assert!(app.is_processing);
    assert!(app.pending_turn);
    let notice = app
        .display_messages()
        .last()
        .expect("missing launch notice");
    assert_eq!(notice.role, "system");
    assert!(notice.content.contains("Starting GitHub issue triage"));
}

#[test]
fn test_triage_command_includes_focus_in_prompt() {
    let prompt = crate::tui::app::commands::build_triage_prompt(" only crash reports");
    assert!(prompt.contains("Triage the open GitHub issues"));
    assert!(prompt.contains("Additional focus from the user: only crash reports"));
}

#[test]
fn test_help_topic_shows_observe_command_details() {
    let mut app = create_test_app();
    app.input = "/help observe".to_string();
    app.submit_input();

    let msg = app
        .display_messages()
        .last()
        .expect("missing help response");
    assert_eq!(msg.role, "system");
    assert!(msg.content.contains("/observe"));
    assert!(msg.content.contains("latest tool call or tool result"));
}

#[test]
fn test_help_topic_shows_splitview_command_details() {
    let mut app = create_test_app();
    app.input = "/help splitview".to_string();
    app.submit_input();

    let msg = app
        .display_messages()
        .last()
        .expect("missing help response");
    assert_eq!(msg.role, "system");
    assert!(msg.content.contains("/splitview"));
    assert!(
        msg.content
            .contains("mirrors the current chat in the side panel")
    );
}

#[test]
fn test_help_topic_shows_refactor_command_details() {
    let mut app = create_test_app();
    app.input = "/help refactor".to_string();
    app.submit_input();

    let msg = app
        .display_messages()
        .last()
        .expect("missing help response");
    assert_eq!(msg.role, "system");
    assert!(msg.content.contains("/refactor [focus]"));
    assert!(msg.content.contains("independent read-only subagent"));
}
