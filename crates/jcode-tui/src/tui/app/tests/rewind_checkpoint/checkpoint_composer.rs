// Purpose: Exercise local restore, undo, pasted content, images and file-only rewind.
// Invariants: Keep literal markers distinct from owned separators and restore the composer without submitting it.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/tests/rewind_checkpoint/checkpoint_composer.rs
// ├── crates/jcode-base/src/protocol.rs
// ├── crates/jcode-tui/src/tui/app/input.rs
// ├── crates/jcode-tui/src/tui/app/input/events.rs
// ├── crates/jcode-tui/src/tui/app/input/paste_completion.rs
// ├── crates/jcode-tui/src/tui/app/input/submission.rs
// ├── crates/jcode-tui/src/tui/app/input_images.rs
// ├── crates/jcode-tui/src/tui/app/input_images/attachment.rs
// ├── crates/jcode-tui/src/tui/app/input_images/draft.rs
// ├── crates/jcode-tui/src/tui/app/input_selection.rs
// ├── crates/jcode-tui/src/tui/app/rewind.rs
// ├── crates/jcode-tui/src/tui/app/rewind/local.rs
// ├── crates/jcode-tui/src/tui/app/tests/rewind_checkpoint.rs
// ├── crates/jcode-tui/src/tui/app/tests/support_failover/part_01.rs
// ├── external: crossterm [test]
// └── external: tokio [test]
use super::*;

#[test]
fn checkpoint_rewind_local_selector_restores_before_first_user_turn() {
    let mut app = create_test_app();
    let before = app.session.messages.len();
    app.input = "original 日本語\nsecond line".to_string();
    app.submit_input();
    assert!(app.session.messages.len() > before);
    assert_eq!(app.session.rewind_checkpoints().unwrap().len(), 1);
    app.is_processing = false;
    app.pending_turn = false;
    app.provider_session_id = Some("old-provider-session".to_string());
    app.session.provider_session_id = app.provider_session_id.clone();
    app.input = "/rewind".to_string();
    app.submit_input();
    app.handle_key(KeyCode::Up, KeyModifiers::empty()).unwrap();
    app.handle_key(KeyCode::Enter, KeyModifiers::empty())
        .unwrap();
    app.handle_key(KeyCode::Enter, KeyModifiers::empty())
        .unwrap();
    assert!(app.rewind_ui.local_restore.is_some());
    tokio::runtime::Runtime::new()
        .unwrap()
        .block_on(app.process_local_rewind());
    assert_eq!(app.session.messages.len(), before);
    assert!(app.provider_session_id.is_none());
    assert!(app.session.provider_session_id.is_none());
    assert_eq!(app.input, "original 日本語\nsecond line");
    assert!(!app.pending_turn);
    assert!(app.dialog.is_none());
    assert!(app.session.rewind_checkpoints().unwrap().is_empty());
}

#[test]
fn checkpoint_rewind_current_closes_without_changing_conversation_or_draft() {
    let mut app = create_test_app();
    app.input = "authentic user prompt".to_string();
    app.submit_input();
    app.is_processing = false;
    app.pending_turn = false;
    let message_ids = app
        .session
        .messages
        .iter()
        .map(|message| message.id.clone())
        .collect::<Vec<_>>();
    app.open_rewind_dialog_local();
    app.handle_key(KeyCode::Enter, KeyModifiers::empty())
        .unwrap();
    assert!(app.dialog.is_none());
    assert!(app.rewind_ui.local_restore.is_none());
    assert!(app.input.is_empty());
    assert_eq!(
        app.session
            .messages
            .iter()
            .map(|message| message.id.clone())
            .collect::<Vec<_>>(),
        message_ids
    );
}

#[test]
fn checkpoint_rewind_restores_images_without_claiming_literal_markers_or_submitting() {
    for prompt in [
        "",
        "caption",
        "caption 日本語",
        "caption ",
        "literal [image 1]\ncaption 日本語\n",
    ] {
        let mut app = create_test_app();
        let images = vec![
            ("image/png".to_string(), "original-image-data".to_string()),
            ("image/jpeg".to_string(), "second-image-data".to_string()),
        ];
        let mut result = rewind_result(RewindMode::ConversationOnly);
        result.prompt = prompt.to_string();
        result.images = images.clone();
        app.finish_checkpoint_rewind(result);
        assert_eq!(app.pending_images, images);
        assert_eq!(app.cursor_pos, app.input.len());
        assert!(!app.pending_turn);
        assert!(!app.submit_input_on_startup);
        app.reconcile_input_images();
        let prepared = crate::tui::app::input::take_prepared_input(&mut app);
        assert_eq!(prepared.expanded, prompt);
        assert_eq!(prepared.images, images);
    }
}

#[test]
fn checkpoint_rewind_image_removal_renumbers_owned_separators_without_changing_caption() {
    let mut app = create_test_app();
    let mut result = rewind_result(RewindMode::ConversationOnly);
    result.prompt = "caption 日本語".to_string();
    result.images = vec![
        ("image/png".to_string(), "first-image".to_string()),
        ("image/jpeg".to_string(), "second-image".to_string()),
    ];
    app.finish_checkpoint_rewind(result);
    // Recovered images are owned prefix markers, so the caption stays exact.
    let start = app.input.find("[image 1]").unwrap();
    app.set_input_selection(start, start + "[image 1]".len());
    app.handle_key(KeyCode::Delete, KeyModifiers::empty())
        .unwrap();
    // The renumbered marker keeps its owned separator; the caption is untouched.
    assert_eq!(app.input, " [image 1]caption 日本語");
    let prepared = crate::tui::app::input::take_prepared_input(&mut app);
    assert_eq!(prepared.expanded, "caption 日本語");
    assert_eq!(
        prepared.images,
        vec![("image/jpeg".to_string(), "second-image".to_string())]
    );
}

#[test]
fn checkpoint_rewind_undo_restores_prior_paste_cursor_and_image_ownership() {
    let mut app = create_test_app();
    app.handle_paste("one\ntwo\nthree\nfour\nfive\nsix".to_string());
    crate::tui::app::input_images::attach_image(
        &mut app,
        "image/png".to_string(),
        "prior-image".to_string(),
    );
    app.cursor_pos = 1;
    let prior_input = app.input.clone();
    let prior_pastes = app.pasted_contents.clone();
    let prior_markers = app.input_image_markers.clone();
    let prior_images = app.pending_images.clone();
    let prior_expanded = crate::tui::app::input::expand_paste_placeholders_with(
        &prior_pastes,
        &app.input_without_owned_image_markers(),
    );
    let mut result = rewind_result(RewindMode::ConversationAndFiles);
    result.images = vec![("image/jpeg".to_string(), "restored-image".to_string())];
    app.finish_checkpoint_rewind(result);
    assert!(app.pasted_contents.is_empty());
    app.undo_input_change();
    assert_eq!(app.input, prior_input);
    assert_eq!(app.cursor_pos, 1);
    assert_eq!(app.pending_images, prior_images);
    assert_eq!(app.input_image_markers, prior_markers);
    assert_eq!(app.pasted_contents, prior_pastes);
    let prepared = crate::tui::app::input::take_prepared_input(&mut app);
    assert_eq!(prepared.expanded, prior_expanded);
    assert_eq!(prepared.images, prior_images);
}

#[test]
fn checkpoint_rewind_files_only_preserves_the_complete_composer() {
    let mut app = create_test_app();
    app.handle_paste("one\ntwo\nthree\nfour\nfive".to_string());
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
    let mut result = rewind_result(RewindMode::FilesOnly);
    result.images = vec![("image/jpeg".to_string(), "ignore-image".to_string())];
    app.finish_checkpoint_rewind(result);
    assert_eq!(
        (
            app.input.clone(),
            app.cursor_pos,
            app.pending_images.clone(),
            app.input_image_markers.clone(),
            app.pasted_contents.clone(),
            app.input_selection_anchor,
            app.input_undo_stack.len(),
        ),
        before
    );
}

#[test]
fn checkpoint_rewind_real_local_submit_restores_paste_and_image_payload() {
    let mut app = create_test_app();
    let before = app.session.messages.len();
    let text = "first\nsecond\nthird\nfourth\nfifth\n";
    app.handle_paste(text.to_string());
    crate::tui::app::input_images::attach_image(
        &mut app,
        "image/png".to_string(),
        "round-trip-image".to_string(),
    );
    app.submit_input();
    assert!(app.session.messages.len() > before);
    app.is_processing = false;
    app.pending_turn = false;
    app.open_rewind_dialog_local();
    app.handle_key(KeyCode::Up, KeyModifiers::empty()).unwrap();
    app.handle_key(KeyCode::Enter, KeyModifiers::empty())
        .unwrap();
    app.handle_key(KeyCode::Enter, KeyModifiers::empty())
        .unwrap();
    tokio::runtime::Runtime::new()
        .unwrap()
        .block_on(app.process_local_rewind());
    assert_eq!(app.session.messages.len(), before);
    assert!(!app.pending_turn);
    assert!(!app.submit_input_on_startup);
    let prepared = crate::tui::app::input::take_prepared_input(&mut app);
    assert_eq!(prepared.expanded, text);
    assert_eq!(
        prepared.images,
        vec![("image/png".to_string(), "round-trip-image".to_string())]
    );
}
