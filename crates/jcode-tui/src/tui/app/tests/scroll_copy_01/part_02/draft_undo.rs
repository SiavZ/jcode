// Purpose: Clear, restore and redirect drafts containing text, pasted images or literal placeholders.
// Invariants: Restore attachments with the corresponding undo step and keep Escape behavior sensitive to pending input.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/tests/scroll_copy_01/part_02/draft_undo.rs
// ├── crates/jcode-tui/src/tui/app/event_wrappers.rs
// ├── crates/jcode-tui/src/tui/app/input/editing.rs
// ├── crates/jcode-tui/src/tui/app/input/events.rs
// ├── crates/jcode-tui/src/tui/app/input/followups.rs
// ├── crates/jcode-tui/src/tui/app/input_images/draft.rs
// ├── crates/jcode-tui/src/tui/app/remote.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_input_helpers.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_runtime.rs
// ├── crates/jcode-tui/src/tui/app/tests/input_image_selection.rs
// ├── crates/jcode-tui/src/tui/app/tests/support_failover/part_01.rs
// ├── crates/jcode-tui/src/tui/app/tui_state.rs
// ├── crates/jcode-tui/src/tui/app/turn_fields.rs
// ├── crates/jcode-tui/src/tui/backend.rs
// ├── external: crossterm [test]
// └── external: tokio [test]
use super::*;

fn seed_image_only_draft(app: &mut App) {
    app.input.clear();
    app.cursor_pos = 0;
    app.pending_images
        .push(("image/png".to_string(), "aW1hZ2U=".to_string()));
}

#[test]
fn test_local_ctrl_c_clears_image_only_draft_then_quits() {
    let mut app = create_test_app();
    seed_image_only_draft(&mut app);

    app.handle_key(KeyCode::Char('c'), KeyModifiers::CONTROL)
        .unwrap();
    assert!(
        app.pending_images.is_empty(),
        "first press must discard the image"
    );
    assert!(app.quit_pending.is_some());
    assert!(!app.should_quit);

    app.handle_key(KeyCode::Char('c'), KeyModifiers::CONTROL)
        .unwrap();
    assert!(app.should_quit, "second press must quit");
}

#[test]
fn test_remote_ctrl_c_clears_image_only_draft_then_quits() {
    let mut app = create_test_app();
    let rt = tokio::runtime::Runtime::new().unwrap();
    let _guard = rt.enter();
    let mut remote = crate::tui::backend::RemoteConnection::dummy();
    seed_image_only_draft(&mut app);

    rt.block_on(app.handle_remote_key(KeyCode::Char('c'), KeyModifiers::CONTROL, &mut remote))
        .unwrap();
    assert!(
        app.pending_images.is_empty(),
        "first press must discard the image"
    );
    assert!(app.quit_pending.is_some());
    assert!(!app.should_quit);
    assert_eq!(
        app.status_notice(),
        Some("Input cleared. Press Ctrl+C again to quit".to_string())
    );

    rt.block_on(app.handle_remote_key(KeyCode::Char('c'), KeyModifiers::CONTROL, &mut remote))
        .unwrap();
    assert!(app.should_quit, "second press must quit");
}

#[test]
fn test_remote_ctrl_c_clears_text_draft_and_resets_completion() {
    let mut app = create_test_app();
    let rt = tokio::runtime::Runtime::new().unwrap();
    let _guard = rt.enter();
    let mut remote = crate::tui::backend::RemoteConnection::dummy();
    app.input = "half-written prompt".to_string();
    app.cursor_pos = app.input.len();

    rt.block_on(app.handle_remote_key(KeyCode::Char('c'), KeyModifiers::CONTROL, &mut remote))
        .unwrap();
    assert!(app.input.is_empty());
    assert_eq!(app.cursor_pos, 0);
    assert!(!app.should_quit);
}

#[test]
fn test_ctrl_z_restores_images_cleared_by_ctrl_c() {
    let mut app = create_test_app();
    // A typed lookalike stays literal beside the attachment's owned marker.
    super::super::input::insert_input_text(&mut app, "describe this [image 1] ");
    let png = paste_selection_test_png(&mut app, 91);
    assert_eq!(app.input, "describe this [image 1] [image 1]");

    app.handle_key(KeyCode::Char('c'), KeyModifiers::CONTROL)
        .unwrap();
    assert!(app.input.is_empty() && app.pending_images.is_empty());

    app.undo_input_change();
    assert_eq!(app.input, "describe this [image 1] [image 1]");
    assert_eq!(app.pending_images, vec![("image/png".to_string(), png)]);

    // Image-only draft round-trips too.
    let mut app = create_test_app();
    let png = paste_selection_test_png(&mut app, 92);
    app.handle_key(KeyCode::Char('c'), KeyModifiers::CONTROL)
        .unwrap();
    assert!(app.input.is_empty() && app.pending_images.is_empty());
    app.undo_input_change();
    assert_eq!(app.input, "[image 1]");
    assert_eq!(app.pending_images, vec![("image/png".to_string(), png)]);
}

#[test]
fn test_disconnected_ctrl_d_forward_deletes_inside_draft() {
    let mut app = create_test_app();
    app.input = "hello".to_string();
    app.cursor_pos = 1;

    remote::handle_disconnected_key(&mut app, KeyCode::Char('d'), KeyModifiers::CONTROL).unwrap();

    assert_eq!(app.input, "hllo");
    assert!(app.quit_pending.is_none());
}

#[test]
fn test_ctrl_z_restores_each_cleared_drafts_own_images() {
    let mut app = create_test_app();
    super::super::input::insert_input_text(&mut app, "first ");
    let png = paste_selection_test_png(&mut app, 93);
    assert_eq!(app.input, "first [image 1]");
    app.handle_key(KeyCode::Char('c'), KeyModifiers::CONTROL)
        .unwrap();
    assert!(app.input.is_empty() && app.pending_images.is_empty());

    super::super::input::insert_input_text(&mut app, "second text only");
    app.handle_key(KeyCode::Char('c'), KeyModifiers::CONTROL)
        .unwrap();

    app.undo_input_change();
    assert_eq!(app.input, "second text only");
    assert!(app.pending_images.is_empty());

    app.undo_input_change();
    app.undo_input_change();
    assert_eq!(app.input, "first [image 1]");
    assert_eq!(app.pending_images, vec![("image/png".to_string(), png)]);
}

#[test]
fn test_undoing_image_paste_after_clear_keeps_attachments_consistent() {
    let mut app = create_test_app();
    app.handle_paste_image_for_test("image/png", "QQ==");
    app.handle_key(KeyCode::Char('c'), KeyModifiers::CONTROL)
        .unwrap();
    app.handle_paste_image_for_test("image/png", "Qg==");
    assert_eq!(app.input, "[image 1]");

    // Undo the second paste: placeholder and attachment go together.
    app.undo_input_change();
    assert_eq!(app.input, "");
    assert!(app.pending_images.is_empty(), "no invisible attachment");

    // Undo the clear: the first draft comes back with its own image.
    app.undo_input_change();
    assert_eq!(app.input, "[image 1]");
    assert_eq!(
        app.pending_images,
        vec![("image/png".to_string(), "QQ==".to_string())]
    );
}

#[test]
fn test_undo_image_paste_detaches_even_with_literal_placeholder_text() {
    let mut app = create_test_app();
    app.set_input_for_test("compare with [image 1]");
    app.handle_paste_image_for_test("image/png", "QQ==");
    assert_eq!(app.pending_images.len(), 1);

    app.undo_input_change();
    assert_eq!(app.input, "compare with [image 1]");
    assert!(
        app.pending_images.is_empty(),
        "undone paste must not stay attached"
    );
}

/// New behavior: typing a second prompt while a turn runs and then pressing
/// Esc stops only the current turn and runs the new prompt next. Previously
/// local Esc threw the second prompt away and turned auto-poke off.
#[test]
fn test_local_escape_with_pending_prompt_redirects_to_it() {
    let mut app = create_test_app();
    app.is_processing = true;
    app.auto_poke_incomplete_todos = true;
    app.interleave_message = Some("do this instead".to_string());
    let image = ("image/png".to_string(), "aGk=".to_string());
    app.interleave_images = vec![image.clone()];

    app.handle_key(KeyCode::Esc, KeyModifiers::empty()).unwrap();

    assert!(app.cancel_requested, "the current turn must stop");
    assert!(
        app.auto_poke_incomplete_todos,
        "a redirect keeps auto-poke on"
    );
    assert_eq!(app.queued_messages(), &["do this instead"]);
    assert!(app.interleave_message.is_none());
    assert!(
        app.pending_images.is_empty(),
        "redirect images are not composer attachments"
    );
    assert_eq!(app.queued_message_images, [image]);
    assert!(app.interleave_images.is_empty());
    assert_eq!(
        app.status_notice(),
        Some("Interrupting... sending your next prompt".to_string())
    );

    // The turn loop's cancel path then schedules queued dispatch.
    app.schedule_queued_dispatch_after_interrupt();
    assert!(app.pending_queued_dispatch);
}

#[test]
fn local_escape_redirect_preserves_mixed_attachment_order() {
    let mut app = create_test_app();
    app.is_processing = true;
    let image = ("image/png".to_string(), "aGk=".to_string());
    let video = ("video/mp4".to_string(), "Y2xpcA==".to_string());
    app.interleave_message = Some("first [image 1]".to_string());
    app.interleave_images.push(image.clone());
    app.queued_messages.push("later [video 1]".to_string());
    app.queued_message_images.push(video.clone());

    app.handle_key(KeyCode::Esc, KeyModifiers::empty()).unwrap();

    // Queued text is transport text without owned markers (44a05e5f73), so
    // these are literals: the prompts and payloads reorder, the text does not.
    assert_eq!(
        app.queued_messages(),
        &["first [image 1]", "later [video 1]"]
    );
    assert_eq!(app.queued_message_images, [image, video]);
    assert!(app.pending_images.is_empty());
}

/// A restored prompt in the composer is a draft, not a pending interrupt.
#[test]
fn test_local_escape_clears_restored_composer_without_stopping_active_turn() {
    let mut app = create_test_app();
    app.is_processing = true;
    app.auto_poke_incomplete_todos = true;
    app.input = "restored prompt".to_string();
    app.cursor_pos = app.input.len();

    app.handle_key(KeyCode::Esc, KeyModifiers::empty()).unwrap();

    assert!(app.is_processing, "the resumed turn must stay active");
    assert!(
        !app.cancel_requested,
        "Esc must not cancel the resumed turn"
    );
    assert!(app.input.is_empty(), "Esc clears the restored draft");
    assert!(
        app.auto_poke_incomplete_todos,
        "clearing a draft must not disable auto-poke"
    );
}

/// Esc with nothing pending still means "stop everything".
#[test]
fn test_local_escape_without_pending_prompt_still_stops_everything() {
    let mut app = create_test_app();
    app.is_processing = true;
    app.auto_poke_incomplete_todos = true;

    app.handle_key(KeyCode::Esc, KeyModifiers::empty()).unwrap();

    assert!(app.cancel_requested);
    assert!(!app.auto_poke_incomplete_todos);
    assert!(app.queued_messages().is_empty());
    assert_eq!(
        app.status_notice(),
        Some("Interrupting... Auto-poke OFF".to_string())
    );
}
