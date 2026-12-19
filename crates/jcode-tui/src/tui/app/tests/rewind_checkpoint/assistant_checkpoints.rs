// Purpose: Check assistant boundaries in local selection, completion and queue cleanup.
// Invariants: Retain the chosen reply and preserve the current draft without copying assistant content into it.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/tests/rewind_checkpoint/assistant_checkpoints.rs
// ├── crates/jcode-base/src/message.rs
// ├── crates/jcode-base/src/protocol.rs
// ├── crates/jcode-base/src/session.rs
// ├── crates/jcode-tui/src/tui/app/input/events.rs
// ├── crates/jcode-tui/src/tui/app/input/paste_completion.rs
// ├── crates/jcode-tui/src/tui/app/input/submission.rs
// ├── crates/jcode-tui/src/tui/app/input_images/attachment.rs
// ├── crates/jcode-tui/src/tui/app/input_images/draft.rs
// ├── crates/jcode-tui/src/tui/app/input_selection.rs
// ├── crates/jcode-tui/src/tui/app/rewind.rs
// ├── crates/jcode-tui/src/tui/app/rewind/local.rs
// ├── crates/jcode-tui/src/tui/app/tests/rewind_checkpoint.rs
// ├── crates/jcode-tui/src/tui/app/tests/support_failover/part_01.rs
// ├── crates/jcode-tui/src/tui/dialog/views.rs
// ├── external: crossterm [test]
// └── external: tokio [test]
use super::*;

#[test]
fn checkpoint_rewind_assistant_local_picker_keeps_reply_and_exact_composer() {
    let mut app = create_test_app();
    app.input = "identical text".to_string();
    app.submit_input();
    app.is_processing = false;
    app.pending_turn = false;
    let assistant_id = app.session.add_message(
        Role::Assistant,
        vec![ContentBlock::Text {
            text: "identical text".to_string(),
            cache_control: None,
        }],
    );
    let retained = app.session.messages.len();
    app.session.add_message(
        Role::User,
        vec![ContentBlock::Text {
            text: "discard later prompt".to_string(),
            cache_control: None,
        }],
    );
    let original_ids = app
        .session
        .messages
        .iter()
        .map(|message| message.id.clone())
        .collect::<Vec<_>>();
    app.handle_paste("first\nsecond\nthird\nfourth\nfifth\nsixth".to_string());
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
        app.input_undo_stack.len(),
    );
    app.open_rewind_dialog_local();
    let checkpoints = app.session.rewind_checkpoints().unwrap();
    let assistant = checkpoints
        .iter()
        .find(|row| row.id == format!("assistant:{assistant_id}"))
        .unwrap();
    assert_eq!(assistant.target_kind, RewindTargetKind::AssistantMessage);
    assert!(!assistant.can_restore_files);
    let rows = app.dialog.as_ref().unwrap().item_summaries();
    assert!(
        rows.iter()
            .any(|row| row.starts_with("identical text · You"))
    );
    assert!(
        rows.iter()
            .any(|row| row.starts_with("identical text · Assistant"))
    );
    for key in [KeyCode::Up, KeyCode::Up, KeyCode::Enter, KeyCode::Enter] {
        app.handle_key(key, KeyModifiers::empty()).unwrap();
    }
    assert_eq!(
        app.rewind_ui.local_restore.as_ref().unwrap().0,
        assistant.id
    );
    tokio::runtime::Runtime::new()
        .unwrap()
        .block_on(app.process_local_rewind());
    assert_eq!(app.session.messages.len(), retained);
    assert_eq!(app.session.messages.last().unwrap().id, assistant_id);
    assert_eq!(
        (
            app.input.clone(),
            app.cursor_pos,
            app.pending_images.clone(),
            app.input_image_markers.clone(),
            app.pasted_contents.clone(),
            app.input_selection_anchor,
            app.input_undo_stack.len()
        ),
        before
    );
    assert!(!app.pending_turn);
    assert!(!app.submit_input_on_startup);
    assert!(app.dialog.is_none());
    assert!(app.rewind_undo_snapshot.is_some());
    app.undo_local_rewind();
    assert_eq!(
        app.session
            .messages
            .iter()
            .map(|message| message.id.clone())
            .collect::<Vec<_>>(),
        original_ids
    );
    let reloaded = crate::session::Session::load(&app.session.id).unwrap();
    assert_eq!(
        reloaded
            .messages
            .iter()
            .map(|message| message.id.clone())
            .collect::<Vec<_>>(),
        original_ids
    );
    assert!(app.provider_session_id.is_none());
    assert!(app.session.provider_session_id.is_none());
    assert!(app.rewind_ui.local_provider_reset_pending);
    assert!(app.rewind_undo_snapshot.is_none());
}

#[test]
fn checkpoint_rewind_assistant_completion_never_uses_assistant_text_or_images_as_draft() {
    let mut app = create_test_app();
    app.handle_paste("one\ntwo\nthree\nfour\nfive\nsix".to_string());
    crate::tui::app::input_images::attach_image(
        &mut app,
        "image/png".to_string(),
        "draft-image".to_string(),
    );
    app.set_input_selection(0, 1);
    let before = (
        app.input.clone(),
        app.cursor_pos,
        app.pending_images.clone(),
        app.input_image_markers.clone(),
        app.pasted_contents.clone(),
        app.input_selection_anchor,
        app.input_undo_stack.len(),
    );
    app.pending_turn = true;
    app.pending_queued_dispatch = true;
    app.submit_input_on_startup = true;
    app.last_submitted_input = Some("discarded continuation".to_string());
    let mut result = rewind_result(RewindMode::ConversationOnly);
    result.target_kind = RewindTargetKind::AssistantMessage;
    result.prompt = "assistant payload must never enter the composer".to_string();
    result.images = vec![("image/jpeg".to_string(), "assistant-image".to_string())];
    app.finish_checkpoint_rewind(result);
    assert_eq!(
        (
            app.input.clone(),
            app.cursor_pos,
            app.pending_images.clone(),
            app.input_image_markers.clone(),
            app.pasted_contents.clone(),
            app.input_selection_anchor,
            app.input_undo_stack.len()
        ),
        before
    );
    assert!(!app.pending_turn);
    assert!(!app.pending_queued_dispatch);
    assert!(!app.submit_input_on_startup);
    assert!(app.last_submitted_input.is_none());
}

#[test]
fn checkpoint_rewind_last_assistant_keeps_current_conversation_and_draft() {
    let mut app = create_test_app();
    app.session.add_message(
        Role::Assistant,
        vec![ContentBlock::Text {
            text: "last assistant reply".to_string(),
            cache_control: None,
        }],
    );
    let ids = app
        .session
        .messages
        .iter()
        .map(|message| message.id.clone())
        .collect::<Vec<_>>();
    app.input = "keep this draft".to_string();
    app.cursor_pos = 3;
    app.open_rewind_dialog_local();
    for key in [KeyCode::Up, KeyCode::Enter, KeyCode::Enter] {
        app.handle_key(key, KeyModifiers::empty()).unwrap();
    }
    tokio::runtime::Runtime::new()
        .unwrap()
        .block_on(app.process_local_rewind());
    assert_eq!(
        app.session
            .messages
            .iter()
            .map(|message| message.id.clone())
            .collect::<Vec<_>>(),
        ids
    );
    assert_eq!(app.input, "keep this draft");
    assert_eq!(app.cursor_pos, 3);
    assert!(!app.pending_turn);
    assert!(!app.submit_input_on_startup);
    assert!(app.dialog.is_none());
}

#[test]
fn checkpoint_rewind_assistant_queue_cleanup_does_not_repair_current_image_markers() {
    let mut app = create_test_app();
    app.input = "literal [image 1]".to_string();
    app.set_input_selection(0, 2);
    let anchor = app.input_selection_anchor;
    app.pending_images
        .push(("image/png".to_string(), "legacy-image".to_string()));
    let before = (app.input.clone(), app.input_image_markers.clone());
    app.queued_messages.push("queued human draft".to_string());
    let mut result = rewind_result(RewindMode::ConversationOnly);
    result.target_kind = RewindTargetKind::AssistantMessage;
    app.finish_checkpoint_rewind(result);
    assert_eq!((app.input.clone(), app.input_image_markers.clone()), before);
    assert_eq!(app.cursor_pos, 2);
    assert_eq!(app.input_selection_anchor, anchor);
    assert_eq!(
        app.pending_images,
        vec![("image/png".to_string(), "legacy-image".to_string())]
    );
    assert!(app.queued_messages.is_empty());
    assert!(!app.pending_turn);
    app.undo_input_change();
    assert_eq!(app.input, "queued human draft");
}
