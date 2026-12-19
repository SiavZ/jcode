// Purpose: Follow literal image labels and owned markers through edits, history, reload and submission.
// Invariants: Never claim a literal marker without matching metadata. Preserve quota reset timing in the remote error fixture.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/tests/input_image_provenance.rs
// ├── crates/jcode-message-types/src/blocks.rs
// ├── crates/jcode-protocol/src/wire/events.rs
// ├── crates/jcode-tui/src/tui/app.rs
// ├── crates/jcode-tui/src/tui/app/event_wrappers.rs
// ├── crates/jcode-tui/src/tui/app/input.rs
// ├── crates/jcode-tui/src/tui/app/input/editing.rs
// ├── crates/jcode-tui/src/tui/app/input/events.rs
// ├── crates/jcode-tui/src/tui/app/input/history.rs
// ├── crates/jcode-tui/src/tui/app/input/modal.rs
// ├── crates/jcode-tui/src/tui/app/input/paste_dispatch.rs
// ├── crates/jcode-tui/src/tui/app/input/queue.rs
// ├── crates/jcode-tui/src/tui/app/input/submission.rs
// ├── crates/jcode-tui/src/tui/app/input_images.rs
// ├── crates/jcode-tui/src/tui/app/input_images/attachment.rs
// ├── crates/jcode-tui/src/tui/app/input_images/draft.rs
// ├── crates/jcode-tui/src/tui/app/input_selection.rs
// ├── crates/jcode-tui/src/tui/app/pending_actions.rs
// ├── crates/jcode-tui/src/tui/app/prompt_history.rs
// ├── crates/jcode-tui/src/tui/app/prompt_history/search.rs
// ├── crates/jcode-tui/src/tui/app/remote/input_dispatch.rs
// ├── crates/jcode-tui/src/tui/app/remote/input_dispatch/transcript.rs
// ├── crates/jcode-tui/src/tui/app/runtime_types.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_reload_input.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_runtime.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_startup_input.rs
// ├── crates/jcode-tui/src/tui/app/tests/input_image_provenance/image_dispatch.rs
// ├── crates/jcode-tui/src/tui/app/tests/input_image_selection.rs
// ├── crates/jcode-tui/src/tui/app/tests/support_failover/part_01.rs
// ├── crates/jcode-tui/src/tui/app/tui_lifecycle_reload_input.rs
// ├── crates/jcode-tui/src/tui/backend.rs
// ├── crates/jcode-tui/src/tui/backend/connection_state.rs
// ├── external: chrono [test]
// ├── external: crossterm [test]
// ├── external: serde_json [test]
// ├── external: std [test]
// └── external: tokio [test]
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/app/tests/input_image_provenance.rs
// ├── crates/jcode-tui/src/tui/app/tests/input_image_provenance/image_dispatch.rs
// └── crates/jcode-tui/src/tui/app/tests/input_image_selection.rs
// Literal marker-looking text is never an attachment ownership token.
#[test]
fn image_provenance_stash_and_escape_undo_preserve_exact_association() {
    for before in [true, false] {
        let (mut app, png, owned, literal) = provenance_collision_draft(before);
        app.toggle_input_stash();
        assert!(app.input.is_empty());
        assert!(app.pending_images.is_empty());
        super::input::insert_input_text(&mut app, "temporary");
        app.toggle_input_stash();
        super::input::clear_input_for_escape(&mut app);
        assert!(app.pending_images.is_empty());
        app.undo_input_change();
        assert_provenance_collision_edit(app, png, owned, literal);
    }
}

#[test]
fn image_provenance_literal_partial_edits_do_not_damage_owned_png() {
    for key in [KeyCode::Backspace, KeyCode::Delete, KeyCode::Char('x')] {
        let (mut app, png, owned, literal) = provenance_collision_draft(true);
        let original = app.input.clone();
        app.cursor_pos = literal + 4;
        app.handle_key(key, KeyModifiers::empty()).unwrap();
        assert_eq!(app.pending_images, vec![("image/png".into(), png.clone())]);
        app.undo_input_change();
        assert_eq!(app.input, original);
        app.cursor_pos = owned + 4;
        app.handle_key(key, KeyModifiers::empty()).unwrap();
        assert!(app.pending_images.is_empty());
        app.undo_input_change();
        assert_provenance_collision_edit(app, png, owned, literal);
    }
}

#[test]
fn image_provenance_content_only_startup_and_interleave_keep_literals() {
    with_temp_jcode_home(|| {
        for disk in [true, false] {
            let (mut app, png, _, _) = provenance_collision_draft(true);
            let prepared = super::input::take_prepared_input(&mut app);
            assert_eq!(prepared.expanded.matches("[image 1]").count(), 1);
            if disk {
                App::save_startup_submission_for_session(
                    "literal-transfer",
                    prepared.expanded,
                    prepared.images,
                );
                let restored = App::restore_input_for_reload("literal-transfer").unwrap();
                app.apply_restored_reload_input(restored);
            } else {
                super::input::stage_local_interleave(&mut app, prepared.expanded, prepared.images);
                assert!(super::input::retrieve_pending_message_for_edit(&mut app));
            }
            let owned = app.input.rfind("[image 1]").unwrap();
            assert_provenance_collision_edit(app, png, owned, 0);
        }
    });
}
#[test]
fn image_provenance_history_roundtrip_keeps_literal_and_payload_association() {
    let (mut app, png, owned, literal) = provenance_collision_draft(true);
    app.persisted_prompt_history = Some(vec!["older prompt".into()]);
    assert!(super::input::handle_prompt_history_navigation(
        &mut app,
        KeyCode::Up,
        KeyModifiers::CONTROL
    ));
    assert!(app.pending_images.is_empty());
    assert!(super::input::handle_prompt_history_navigation(
        &mut app,
        KeyCode::Down,
        KeyModifiers::CONTROL
    ));
    assert_provenance_collision_edit(app, png, owned, literal);
}

#[test]
fn image_provenance_malformed_metadata_is_not_used_to_claim_literals() {
    let (mut app, png, _, _) = provenance_collision_draft(true);
    app.input_image_markers = serde_json::from_value(serde_json::json!({
        "text": app.input,
        "spans": [[0, 9, 1], [0, 9, 1]]
    }))
    .unwrap();
    app.ensure_input_image_markers();
    assert_eq!(app.input.matches("[image 1]").count(), 3);
    app.set_input_selection(0, 9);
    app.handle_key(KeyCode::Delete, KeyModifiers::empty())
        .unwrap();
    assert_eq!(app.pending_images, vec![("image/png".into(), png)]);
}

#[test]
fn image_provenance_backslash_newline_preserves_owned_marker() {
    let (mut app, png, owned, literal) = provenance_collision_draft(true);
    super::input::insert_input_text(&mut app, "\\");
    app.handle_key(KeyCode::Enter, KeyModifiers::empty())
        .unwrap();
    assert_eq!(app.input.matches("[image 1]").count(), 2);
    assert_provenance_collision_edit(app, png, owned, literal);
}

#[test]
fn image_provenance_voice_roundtrip_preserves_literal_association() {
    let (mut app, png, owned, literal) = provenance_collision_draft(true);
    super::remote::submit_voice_transcript(&mut app, "voice message");
    assert_provenance_collision_edit(app, png, owned, literal);
}

#[test]
fn image_provenance_direct_submit_transports_literal_but_not_owned_marker() {
    let (mut app, png, _, _) = provenance_collision_draft(true);
    app.submit_input();
    let message = app.session.messages.last().unwrap();
    let text: String = message
        .content
        .iter()
        .filter_map(|block| match block {
            crate::message::ContentBlock::Text { text, .. } => Some(text.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(text.matches("[image 1]").count(), 1);
    assert!(message.content.iter().any(|block| matches!(block,
        crate::message::ContentBlock::Image { data, .. } if data == &png)));
}

#[test]
fn image_provenance_owned_prefix_does_not_expose_slash_command_to_dispatch() {
    let mut app = create_test_app();
    paste_selection_test_png(&mut app, 83);
    super::input::insert_input_text(&mut app, "/help");
    app.submit_input();
    assert!(app.is_processing);
    assert!(app.help_scroll.is_none());
}

fn provenance_collision_draft(literal_before: bool) -> (App, String, usize, usize) {
    let mut app = create_test_app();
    if literal_before {
        super::input::insert_input_text(&mut app, "[image 1] ");
    }
    let owned = app.cursor_pos;
    let png = paste_selection_test_png(&mut app, 81);
    let literal = if literal_before {
        0
    } else {
        super::input::insert_input_text(&mut app, " [image 1]");
        "[image 1] ".len()
    };
    (app, png, owned, literal)
}

fn assert_provenance_collision_edit(mut app: App, png: String, owned: usize, literal: usize) {
    let original = app.input.clone();
    app.set_input_selection(literal, literal + "[image 1]".len());
    app.handle_key(KeyCode::Delete, KeyModifiers::empty())
        .unwrap();
    assert_eq!(app.pending_images, vec![("image/png".into(), png.clone())]);
    app.undo_input_change();
    assert_eq!(app.input, original);
    assert_eq!(app.pending_images, vec![("image/png".into(), png.clone())]);
    app.set_input_selection(owned, owned + "[image 1]".len());
    app.handle_key(KeyCode::Backspace, KeyModifiers::empty())
        .unwrap();
    assert!(app.pending_images.is_empty());
    assert!(app.input.contains("[image 1]"), "literal text was removed");
    app.undo_input_change();
    assert_eq!(app.input, original);
    assert_eq!(app.pending_images, vec![("image/png".into(), png)]);
}

#[test]
fn image_provenance_literals_before_and_after_owned_marker_survive_edit_and_undo() {
    for before in [true, false] {
        let (app, png, owned, literal) = provenance_collision_draft(before);
        assert_provenance_collision_edit(app, png, owned, literal);
    }
}

#[test]
fn image_provenance_prepared_and_queued_draft_restores_keep_literal_distinct() {
    for before in [true, false] {
        let (mut app, png, owned, literal) = provenance_collision_draft(before);
        let prepared = super::input::take_prepared_input(&mut app);
        super::remote::restore_prepared_remote_input(&mut app, prepared);
        let draft = super::input::swap_in_queued_command(&mut app, "/help".into());
        app.input.clear();
        super::input::restore_composer_draft(&mut app, draft);
        assert_provenance_collision_edit(app, png, owned, literal);
    }
}

#[test]
fn image_provenance_disk_reload_retains_owned_marker_association() {
    with_temp_jcode_home(|| {
        for before in [true, false] {
            let (app, png, owned, literal) = provenance_collision_draft(before);
            app.save_input_for_reload("provenance-draft");
            let restored = App::restore_input_for_reload("provenance-draft").unwrap();
            let mut next = create_test_app();
            next.apply_restored_reload_input(restored);
            assert_provenance_collision_edit(next, png, owned, literal);
        }
    });
}

#[test]
fn image_provenance_legacy_restore_does_not_claim_literal_marker() {
    let mut app = create_test_app();
    let png = paste_selection_test_png(&mut app, 82);
    let mut next = create_test_app();
    super::remote::restore_prepared_remote_input(
        &mut next,
        super::input::PreparedInput {
            image_markers: Default::default(),
            routing_input: None,
            pasted_contents: Vec::new(),
            raw_input: "[image 1]".into(),
            expanded: "[image 1]".into(),
            images: vec![("image/png".into(), png.clone())],
        },
    );
    assert_eq!(
        next.input, "[image 1] [image 1]",
        "legacy text remains literal, a fresh owned marker is appended"
    );
    next.set_input_selection(0, "[image 1]".len());
    next.handle_key(KeyCode::Delete, KeyModifiers::empty())
        .unwrap();
    assert_eq!(next.pending_images, vec![("image/png".into(), png)]);
}

#[test]
fn retained_search_reload_and_incoming_image_keep_the_complete_draft() {
    with_temp_jcode_home(|| {
        let mut app = create_test_app();
        app.record_prompt_history("old recalled prompt");
        super::input::handle_text_paste(&mut app, "first\none\ntwo\nthree\nfour".into());
        super::input_images::attach_image(&mut app, "image/png".into(), "original".into());
        let original = app.input_draft_snapshot();
        app.open_prompt_history_search();
        app.handle_prompt_history_search_key(KeyCode::Char('o'), KeyModifiers::NONE);
        assert!(app.pending_images.is_empty());
        app.save_input_for_reload("retained-search-draft");
        let restored = App::restore_input_for_reload("retained-search-draft").unwrap();
        let mut next = create_test_app();
        next.apply_restored_reload_input(restored);
        assert_eq!(next.input_draft_snapshot(), original);
        super::input_images::attach_image(&mut app, "image/png".into(), "incoming".into());
        assert!(app.prompt_history_search.is_none());
        assert_eq!(app.pending_images.len(), 2);
        assert_eq!(app.pending_images[0].1, "original");
        assert!(app.input.contains("[image 2]"));
        assert_eq!(app.pasted_contents.as_slice(), original.4.as_slice());
    });
}

#[test]
fn retained_literal_paste_labels_never_capture_a_saved_payload() {
    let mut app = create_test_app();
    let body = "first\none\ntwo\nthree\nfour";
    super::input::handle_text_paste(&mut app, body.into());
    let label = app.input.clone();
    super::input::insert_input_text(&mut app, &label);
    assert_eq!(
        super::input::expand_paste_placeholders(&app, &app.input),
        format!("{body}{label}")
    );
    assert!(app.pasted_contents.is_empty());
    app.undo_input_change();
    assert_eq!(
        super::input::expand_paste_placeholders(&app, &app.input),
        body
    );
}

#[test]
fn retained_clipboard_cut_and_quit_clear_release_the_complete_draft() {
    let mut app = create_test_app();
    super::input::handle_text_paste(&mut app, "one\ntwo\nthree\nfour\nfive".into());
    super::input_images::attach_image(&mut app, "image/png".into(), "payload".into());
    let original = app.input_draft_snapshot();
    assert!(super::input::cut_input_line_to_clipboard_with(
        &mut app,
        |_| true
    ));
    assert!(
        app.input.is_empty() && app.pending_images.is_empty() && app.pasted_contents.is_empty()
    );
    app.undo_input_change();
    assert_eq!(app.input_draft_snapshot(), original);
    super::input::clear_draft_or_request_quit(&mut app);
    assert!(
        app.input.is_empty() && app.pending_images.is_empty() && app.pasted_contents.is_empty()
    );
    app.undo_input_change();
    assert_eq!(app.input_draft_snapshot(), original);
}

#[test]
fn test_remote_quota_window_reset_reaches_the_countdown() {
    let rt = tokio::runtime::Runtime::new().unwrap();
    let _guard = rt.enter();
    let now = chrono::Utc::now();
    for (reset, expected_wait) in [
        (
            Some((now + chrono::Duration::hours(1)).to_rfc3339()),
            Some(3615),
        ),
        (
            Some((now + chrono::Duration::days(1)).to_rfc3339()),
            Some(86400),
        ),
        (Some((now + chrono::Duration::days(2)).to_rfc3339()), None),
        (Some("tomorrow".to_string()), None),
        (None, None),
    ] {
        let mut app = create_test_app();
        let mut remote = crate::tui::backend::RemoteConnection::dummy();
        app.rate_limit_pending_message = Some(PendingRemoteMessage {
            jarvis_voice: false,
            content: "held prompt".to_string(),
            images: vec![],
            is_system: false,
            system_reminder: None,
            auto_retry: false,
            retry_attempts: 0,
            retry_at: None,
            overload_attempts: 0,
        });
        app.is_processing = true;
        app.status = ProcessingStatus::Streaming;
        app.current_message_id = Some(9);
        let body = serde_json::json!({
            "error": "Request limit exceeded (1500 per 5 hours)",
            "type": "insufficient_quota",
            "resets_at": reset,
        });
        app.handle_server_event(
            crate::protocol::ServerEvent::Error {
                id: 9,
                message: format!("status: 402 Payment Required response: {body}"),
                // A short hint must not turn a permanent billing failure into a hold.
                retry_after_secs: Some(3),
                server_resumes: false,
            },
            &mut remote,
        );
        assert!(!app.is_processing);
        match expected_wait {
            Some(seconds) => {
                let wait = app
                    .rate_limit_reset
                    .expect("window quota should start a countdown")
                    .saturating_duration_since(Instant::now())
                    .as_secs();
                assert!((seconds - 5..=seconds).contains(&wait), "{reset:?}: {wait}");
                let pending = app
                    .rate_limit_pending_message
                    .as_ref()
                    .expect("held prompt");
                assert_eq!(pending.content, "held prompt");
                assert_eq!(pending.retry_attempts, 1);
            }
            None => assert!(app.rate_limit_reset.is_none(), "{reset:?}"),
        }
    }
}

#[path = "input_image_provenance/image_dispatch.rs"]
mod image_dispatch;
