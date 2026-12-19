// Purpose: Exercise catchup briefs, next-session resumes and return navigation.
// Invariants: Mark displayed briefs seen and avoid a second brief on back navigation.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/tests/commands_accounts_01/part_01/session_catchup.rs
// ├── crates/jcode-app-core/src/catchup.rs
// ├── crates/jcode-base/src/session.rs
// ├── crates/jcode-message-types/src/blocks.rs
// ├── crates/jcode-message-types/src/conversation.rs
// ├── crates/jcode-tui/src/tui/app/catchup.rs
// ├── crates/jcode-tui/src/tui/app/input/submission.rs
// ├── crates/jcode-tui/src/tui/app/panel_controls.rs
// ├── crates/jcode-tui/src/tui/app/runtime_types.rs
// ├── crates/jcode-tui/src/tui/app/state_ui.rs
// └── crates/jcode-tui/src/tui/app/tests/support_failover/part_01.rs
use super::*;

#[test]
fn test_help_topic_shows_catchup_command_details() {
    let mut app = create_test_app();
    app.input = "/help catchup".to_string();
    app.submit_input();

    let msg = app
        .display_messages()
        .last()
        .expect("missing help response");
    assert_eq!(msg.role, "system");
    assert!(msg.content.contains("/catchup"));
    assert!(msg.content.contains("side panel"));
    assert!(msg.content.contains("/catchup next"));
}

#[test]
fn test_help_topic_shows_back_command_details() {
    let mut app = create_test_app();
    app.input = "/help back".to_string();
    app.submit_input();

    let msg = app
        .display_messages()
        .last()
        .expect("missing help response");
    assert_eq!(msg.role, "system");
    assert!(msg.content.contains("/back"));
    assert!(msg.content.contains("Catch Up"));
}

#[test]
fn test_catchup_next_queues_resume_for_attention_session() {
    with_temp_jcode_home(|| {
        let mut app = create_test_app();
        app.is_remote = true;
        app.remote_session_id = Some(app.session.id.clone());

        let mut target = Session::create(None, Some("catchup target".to_string()));
        target.add_message(
            crate::message::Role::User,
            vec![crate::message::ContentBlock::Text {
                text: "Review the implementation and summarize what changed.".to_string(),
                cache_control: None,
            }],
        );
        target.add_message(
            crate::message::Role::Assistant,
            vec![crate::message::ContentBlock::Text {
                text: "I finished the work and need your decision on the next step.".to_string(),
                cache_control: None,
            }],
        );
        target.mark_closed();
        target.save().expect("save catchup target");

        app.input = "/catchup next".to_string();
        app.submit_input();

        let pending = app
            .pending_catchup_resume
            .clone()
            .expect("missing pending catchup resume");
        assert_eq!(pending.target_session_id, target.id);
        assert_eq!(pending.source_session_id, app.remote_session_id);
        assert_eq!(pending.queue_position, Some((1, 1)));
        assert!(pending.show_brief);

        let msg = app
            .display_messages()
            .last()
            .expect("missing catchup queued message");
        assert_eq!(msg.role, "system");
        assert!(msg.content.contains("Queued Catch Up"));
    });
}

#[test]
fn test_back_command_queues_return_without_showing_brief() {
    let mut app = create_test_app();
    app.is_remote = true;
    app.catchup_return_stack.push("session_prev".to_string());

    app.input = "/back".to_string();
    app.submit_input();

    let pending = app
        .pending_catchup_resume
        .clone()
        .expect("missing pending back resume");
    assert_eq!(pending.target_session_id, "session_prev");
    assert_eq!(pending.source_session_id, None);
    assert_eq!(pending.queue_position, None);
    assert!(!pending.show_brief);
}

#[test]
fn test_maybe_show_catchup_after_history_adds_brief_page_and_marks_seen() {
    with_temp_jcode_home(|| {
        let mut app = create_test_app();
        app.side_panel = test_side_panel_snapshot("plan", "Plan");

        let source_session_id = app.session.id.clone();
        let mut target = Session::create(None, Some("catchup brief".to_string()));
        target.add_message(
            crate::message::Role::User,
            vec![crate::message::ContentBlock::Text {
                text: "Please review the final diff.".to_string(),
                cache_control: None,
            }],
        );
        target.add_message(
            crate::message::Role::Assistant,
            vec![crate::message::ContentBlock::Text {
                text: "The implementation is complete and needs your approval.".to_string(),
                cache_control: None,
            }],
        );
        target.mark_closed();
        target.save().expect("save catchup brief session");
        let target_id = target.id.clone();

        app.begin_in_flight_catchup_resume(PendingCatchupResume {
            target_session_id: target_id.clone(),
            source_session_id: Some(source_session_id),
            queue_position: Some((1, 1)),
            show_brief: true,
        });
        app.maybe_show_catchup_after_history(&target_id);

        assert!(app.in_flight_catchup_resume.is_none());
        assert_eq!(app.side_panel.focused_page_id.as_deref(), Some("catchup"));
        assert_eq!(app.side_panel.pages.len(), 2);
        assert!(app.side_panel.pages.iter().any(|page| page.id == "plan"));

        let page = app.side_panel.focused_page().expect("missing catchup page");
        assert_eq!(page.id, "catchup");
        assert_eq!(page.file_path, format!("catchup://{}", target_id));
        assert!(page.content.contains("# Catch Up"));
        assert!(page.content.contains("Please review the final diff."));
        assert!(page.content.contains("needs your approval"));

        let persisted = Session::load(&target_id).expect("reload catchup target");
        assert!(!crate::catchup::needs_catchup(
            &target_id,
            persisted.updated_at,
            &persisted.status
        ));
    });
}

#[test]
fn test_catchup_brief_reveals_side_panel_the_user_hid() {
    with_temp_jcode_home(|| {
        let mut app = create_test_app();
        app.side_panel = test_side_panel_snapshot("plan", "Plan");
        // The user dismissed the panel before opening Catch Up.
        app.dismiss_side_panel();
        assert!(app.side_panel.focused_page_id.is_none());

        let mut target = Session::create(None, Some("hidden catchup".to_string()));
        target.add_message(
            crate::message::Role::User,
            vec![crate::message::ContentBlock::Text {
                text: "Check the release notes.".to_string(),
                cache_control: None,
            }],
        );
        target.mark_closed();
        target.save().expect("save catchup session");
        let target_id = target.id.clone();

        app.begin_in_flight_catchup_resume(PendingCatchupResume {
            target_session_id: target_id.clone(),
            source_session_id: Some(app.session.id.clone()),
            queue_position: None,
            show_brief: true,
        });
        app.maybe_show_catchup_after_history(&target_id);

        assert_eq!(
            app.side_panel.focused_page_id.as_deref(),
            Some("catchup"),
            "an explicit Catch Up must show its brief"
        );
        assert!(!app.side_panel_user_hidden);
    });
}
