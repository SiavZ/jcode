// Purpose: Compare committed history, rejected rewinds, assistant replies and legacy undo.
// Invariants: Clear stale continuations only after committed history and preserve drafts across stale replies.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/tests/rewind_recovery/remote_reconciliation.rs
// ├── crates/jcode-base/src/protocol.rs
// ├── crates/jcode-base/src/todo.rs
// ├── crates/jcode-tui-messages/src/message.rs
// ├── crates/jcode-tui/src/tui/app/event_wrappers.rs
// ├── crates/jcode-tui/src/tui/app/input/auto_poke.rs
// ├── crates/jcode-tui/src/tui/app/input/paste_completion.rs
// ├── crates/jcode-tui/src/tui/app/input/reasoning_region.rs
// ├── crates/jcode-tui/src/tui/app/input_images/attachment.rs
// ├── crates/jcode-tui/src/tui/app/input_images/draft.rs
// ├── crates/jcode-tui/src/tui/app/input_selection.rs
// ├── crates/jcode-tui/src/tui/app/pending_actions.rs
// ├── crates/jcode-tui/src/tui/app/state_ui.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_messages.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_runtime.rs
// ├── crates/jcode-tui/src/tui/app/tests/rewind_checkpoint.rs
// ├── crates/jcode-tui/src/tui/app/tests/rewind_recovery.rs
// ├── crates/jcode-tui/src/tui/app/tests/support_failover/part_01.rs
// ├── crates/jcode-tui/src/tui/backend.rs
// ├── crates/jcode-tui/src/tui/backend/conversation.rs
// ├── crates/jcode-tui/src/tui/dialog.rs
// ├── crates/jcode-tui/src/tui/dialog_rewind.rs
// └── external: tokio [test]
use super::*;

#[test]
fn rewind_remote_history_then_error_clears_stale_continuation_but_rejection_does_not() {
    let rt = tokio::runtime::Runtime::new().unwrap();
    let _guard = rt.enter();
    for committed in [true, false] {
        let mut app = create_test_app();
        let mut remote = super::super::rewind_checkpoint::checkpoint_remote();
        remote.mark_history_loaded();
        app.remote_session_id = Some("rewind-error-session".to_string());
        app.input = "keep original editor".to_string();
        app.cursor_pos = 3;
        app.dialog = Some(Dialog::rewind_loading());
        app.push_display_message(DisplayMessage::user("removed future"));
        arm_stale_continuation(&mut app);
        let id = rt
            .block_on(remote.rewind_checkpoint("target".to_string(), RewindMode::ConversationOnly))
            .unwrap();
        app.rewind_ui.restore_request = Some((
            id,
            "rewind-error-session".to_string(),
            RewindMode::ConversationOnly,
        ));
        if committed {
            app.handle_server_event(empty_history(id, "rewind-error-session"), &mut remote);
            assert_continuation_cleared(&app);
            assert!(
                !app.display_messages()
                    .iter()
                    .any(|m| m.content == "removed future")
            );
        }
        app.handle_server_event(
            ServerEvent::Error {
                id,
                message: "restore failed".to_string(),
                retry_after_secs: None,
                server_resumes: false,
            },
            &mut remote,
        );
        assert_eq!(app.input, "keep original editor");
        assert_eq!(app.cursor_pos, 3);
        assert!(app.dialog.is_some());
        assert!(app.rewind_ui.restore_request.is_none());
        if committed {
            assert_continuation_cleared(&app);
            app.undo_input_change();
            assert!(app.input.contains("human queued prompt"));
            assert!(app.input.contains("human steering prompt"));
            assert!(!app.input.contains("discarded hidden reminder"));
            assert_eq!(
                app.pending_images,
                vec![("image/png".to_string(), "queued-image".to_string())]
            );
            assert!(!app.pending_turn);
            assert!(!app.has_queued_followups());
        } else {
            assert!(app.rate_limit_pending_message.is_some());
            assert!(app.account_change_resend_at.is_some());
            assert!(app.submit_input_on_startup);
            assert!(app.pending_queued_dispatch);
            assert!(app.has_queued_followups());
        }
    }
}

#[test]
fn rewind_remote_assistant_completion_keeps_composer_and_rejects_stale_replies() {
    let rt = tokio::runtime::Runtime::new().unwrap();
    let _guard = rt.enter();
    let mut app = create_test_app();
    let mut remote = super::super::rewind_checkpoint::checkpoint_remote();
    remote.mark_history_loaded();
    app.remote_session_id = Some("assistant-rewind".to_string());
    app.handle_paste("one\ntwo\nthree\nfour\nfive\nsix".to_string());
    crate::tui::app::input_images::attach_image(
        &mut app,
        "image/png".to_string(),
        "keep-draft-image".to_string(),
    );
    app.set_input_selection(0, 1);
    let before = (
        app.input.clone(),
        app.cursor_pos,
        app.pending_images.clone(),
        app.input_image_markers.clone(),
        app.pasted_contents.clone(),
        app.input_selection_anchor,
    );
    arm_stale_continuation(&mut app);
    app.dialog = Some(Dialog::rewind_loading());
    let id = rt
        .block_on(
            remote.rewind_checkpoint("assistant:reply".to_string(), RewindMode::ConversationOnly),
        )
        .unwrap();
    app.rewind_ui.restore_request = Some((
        id,
        "assistant-rewind".to_string(),
        RewindMode::ConversationOnly,
    ));
    let result = RewindResult {
        target_kind: RewindTargetKind::AssistantMessage,
        mode: RewindMode::ConversationOnly,
        prompt: "assistant text is never a user draft".to_string(),
        images: vec![(
            "image/jpeg".to_string(),
            "ignore-assistant-image".to_string(),
        )],
        removed_messages: 2,
        restored_files: 0,
        skipped_files: Vec::new(),
    };
    for (reply_id, session, mode) in [
        (id + 1, "assistant-rewind", RewindMode::ConversationOnly),
        (id, "other-session", RewindMode::ConversationOnly),
        (id, "assistant-rewind", RewindMode::FilesOnly),
    ] {
        let mut stale = result.clone();
        stale.mode = mode;
        app.handle_server_event(
            ServerEvent::RewindComplete {
                id: reply_id,
                session_id: session.to_string(),
                result: stale,
            },
            &mut remote,
        );
        assert!(app.rewind_ui.restore_request.is_some());
        assert!(app.dialog.is_some());
        assert_eq!(app.input, before.0);
    }
    app.handle_server_event(empty_history(id, "assistant-rewind"), &mut remote);
    assert!(remote.has_loaded_history());
    assert_continuation_cleared(&app);
    assert!(
        app.dialog.is_some(),
        "History alone must not complete the restore"
    );
    app.handle_server_event(
        ServerEvent::RewindComplete {
            id,
            session_id: "assistant-rewind".to_string(),
            result: result.clone(),
        },
        &mut remote,
    );
    assert_eq!(
        (
            app.input.clone(),
            app.cursor_pos,
            app.pending_images.clone(),
            app.input_image_markers.clone(),
            app.pasted_contents.clone(),
            app.input_selection_anchor
        ),
        before
    );
    assert_continuation_cleared(&app);
    assert!(!app.pending_turn);
    assert!(app.dialog.is_none());
    assert!(app.rewind_ui.restore_request.is_none());
    let undo_count = app.input_undo_stack.len();
    app.handle_server_event(
        ServerEvent::RewindComplete {
            id,
            session_id: "assistant-rewind".to_string(),
            result,
        },
        &mut remote,
    );
    assert_eq!(app.input_undo_stack.len(), undo_count);
    assert_eq!(app.input, before.0);
}

#[test]
fn rewind_remote_legacy_numeric_and_undo_history_clear_continuations_without_touching_draft() {
    let rt = tokio::runtime::Runtime::new().unwrap();
    let _guard = rt.enter();
    for undo in [false, true] {
        let mut app = create_test_app();
        let mut remote = super::super::rewind_checkpoint::checkpoint_remote();
        remote.mark_history_loaded();
        app.is_remote = true;
        app.remote_session_id = Some("legacy-rewind-cleanup".to_string());
        app.handle_paste("one\ntwo\nthree\nfour\nfive\nsix".to_string());
        crate::tui::app::input_images::attach_image(
            &mut app,
            "image/png".to_string(),
            "keep-image".to_string(),
        );
        app.set_input_selection(0, 1);
        let before = (
            app.input.clone(),
            app.cursor_pos,
            app.pending_images.clone(),
            app.input_image_markers.clone(),
            app.pasted_contents.clone(),
            app.input_selection_anchor,
        );
        arm_stale_continuation(&mut app);
        let auto_poke = crate::todo::build_auto_poke_message(3);
        app.queued_messages.push(auto_poke.clone());
        app.auto_poke_incomplete_todos = true;
        app.append_streaming_text("discard stale assistant stream");
        let id = if undo {
            rt.block_on(remote.rewind_undo()).unwrap()
        } else {
            rt.block_on(remote.rewind(2)).unwrap()
        };
        app.pending_remote_rewind_notice = Some(PendingRemoteRewindNotice {
            undo,
            message_index: (!undo).then_some(2),
            changed_messages: 1,
        });
        let mut history = empty_history(id, "legacy-rewind-cleanup");
        if let ServerEvent::History { messages, .. } = &mut history {
            messages.push(crate::protocol::HistoryMessage {
                response_stats: None,
                role: "assistant".to_string(),
                content: "retained assistant".to_string(),
                tool_calls: None,
                tool_data: None,
            });
        }
        app.handle_server_event(history, &mut remote);
        assert_continuation_cleared(&app);
        assert!(!app.pending_turn);
        assert!(!app.has_queued_followups());
        assert!(app.streaming_text().is_empty());
        assert!(app.pending_remote_rewind_notice.is_none());
        assert!(remote.has_loaded_history());
        assert_eq!(
            (
                app.input.clone(),
                app.cursor_pos,
                app.pending_images.clone(),
                app.input_image_markers.clone(),
                app.pasted_contents.clone(),
                app.input_selection_anchor
            ),
            before
        );
        app.undo_input_change();
        assert!(app.input.contains("human queued prompt"));
        assert!(app.input.contains("human steering prompt"));
        assert!(!app.input.contains(&auto_poke));
        assert!(!app.submit_input_on_startup);
    }
}
