// Purpose: Exercise prepared commands, skill submissions and repeated multiline pastes with real PNG fixtures.
// Invariants: Route before marker normalization and send each owned image only with its intended turn.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/tests/input_image_provenance/image_dispatch.rs
// ├── crates/jcode-message-types/src/blocks.rs
// ├── crates/jcode-tui/src/tui/app/event_wrappers.rs
// ├── crates/jcode-tui/src/tui/app/input/editing.rs
// ├── crates/jcode-tui/src/tui/app/input/modal.rs
// ├── crates/jcode-tui/src/tui/app/input/paste_dispatch.rs
// ├── crates/jcode-tui/src/tui/app/input/submission.rs
// ├── crates/jcode-tui/src/tui/app/input_images/draft.rs
// ├── crates/jcode-tui/src/tui/app/remote/input_dispatch.rs
// ├── crates/jcode-tui/src/tui/app/remote/key_handling/enter.rs
// ├── crates/jcode-tui/src/tui/app/runtime_types.rs
// ├── crates/jcode-tui/src/tui/app/state_ui.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_runtime.rs
// ├── crates/jcode-tui/src/tui/app/tests/input_image_provenance.rs
// ├── crates/jcode-tui/src/tui/app/tests/input_image_selection.rs
// ├── crates/jcode-tui/src/tui/app/tests/support_failover/part_01.rs
// ├── crates/jcode-tui/src/tui/backend.rs
// ├── crates/jcode-tui/src/tui/backend/connection_state.rs
// ├── external: crossterm [test]
// ├── external: std [test]
// ├── external: tempfile [test]
// └── external: tokio [test]
use super::*;

#[test]
fn image_provenance_quit_clear_stash_undo_preserves_literal_association() {
    for before in [true, false] {
        let (mut app, png, owned, literal) = provenance_collision_draft(before);
        super::super::input::clear_draft_or_request_quit(&mut app);
        assert!(app.input.is_empty());
        assert!(app.pending_images.is_empty());
        app.undo_input_change();
        assert_provenance_collision_edit(app, png, owned, literal);
    }
}
#[test]
fn image_provenance_prepared_context_command_keeps_pre_normalization_routing() {
    let rt = tokio::runtime::Runtime::new().unwrap();
    let _guard = rt.enter();
    let mut app = create_test_app();
    let png = paste_selection_test_png(&mut app, 96);
    // Restored pending images may arrive with command text but no owned spans.
    app.input = "/context".to_string();
    app.cursor_pos = app.input.len();
    app.input_image_markers = Default::default();
    let prepared = super::super::input::take_prepared_input(&mut app);
    assert_eq!(prepared.routing_input(), "/context");
    assert_eq!(prepared.raw_input, "/context [image 1]");
    assert_eq!(
        prepared.images,
        vec![("image/png".to_string(), png.clone())]
    );
    app.is_remote = true;
    app.runtime_mode = super::super::AppRuntimeMode::RemoteClient;
    let mut remote = crate::tui::backend::RemoteConnection::dummy();
    rt.block_on(super::super::remote::submit_remote_slash_input(
        &mut app,
        &mut remote,
        prepared,
    ))
    .unwrap();
    assert_eq!(
        app.display_messages().last().unwrap().title.as_deref(),
        Some("Context")
    );
    assert_eq!(app.pending_images, vec![("image/png".to_string(), png)]);
    assert!(!app.pending_turn);
    assert!(app.rate_limit_pending_message.is_none());
}
#[test]
fn image_provenance_image_only_skill_sends_png_on_its_own_turn() {
    let temp = tempfile::tempdir().unwrap();
    let skill_dir = temp.path().join(".jcode/skills/provenance-skill");
    std::fs::create_dir_all(&skill_dir).unwrap();
    std::fs::write(skill_dir.join("SKILL.md"), "---\nname: provenance-skill\ndescription: Image-only skill fixture\n---\nInspect the image.\n").unwrap();
    let mut app = create_test_app();
    app.session.working_dir = Some(temp.path().to_string_lossy().to_string());
    app.refresh_skills_snapshot();
    assert!(
        app.current_skills_snapshot()
            .get("provenance-skill")
            .is_some()
    );
    super::super::input::insert_input_text(&mut app, "/provenance-skill ");
    let png = paste_selection_test_png(&mut app, 94);
    let before = app.session.messages.iter().filter(|message| !message.content.iter().any(|block| matches!(block, crate::message::ContentBlock::Text { text, .. } if text.trim_start().starts_with("<system-reminder>")))).count();
    app.submit_input();
    assert_eq!(app.session.messages.iter().filter(|message| !message.content.iter().any(|block| matches!(block, crate::message::ContentBlock::Text { text, .. } if text.trim_start().starts_with("<system-reminder>")))).count(), before + 1, "image-only skill must send a turn");
    assert_eq!(app.active_skill.as_deref(), Some("provenance-skill"));
    assert!(app.pending_images.is_empty());
    let first = app.session.messages.last().unwrap();
    assert!(first.content.iter().any(|block| matches!(block,
        crate::message::ContentBlock::Image { data, .. } if data == &png)));
    assert!(first.content.iter().all(|block| !matches!(block,
        crate::message::ContentBlock::Text { text, .. } if text.contains("[image"))));
    app.is_processing = false;
    app.pending_turn = false;
    super::super::input::insert_input_text(&mut app, "later unrelated prompt");
    app.submit_input();
    assert_eq!(app.session.messages.iter().filter(|message| !message.content.iter().any(|block| matches!(block, crate::message::ContentBlock::Text { text, .. } if text.trim_start().starts_with("<system-reminder>")))).count(), before + 2);
    assert!(
        app.session
            .messages
            .last()
            .unwrap()
            .content
            .iter()
            .all(|block| !matches!(block, crate::message::ContentBlock::Image { .. }))
    );
    app.is_processing = false;
    app.pending_turn = false;
    let before_bare = app.session.messages.iter().filter(|message| !message.content.iter().any(|block| matches!(block, crate::message::ContentBlock::Text { text, .. } if text.trim_start().starts_with("<system-reminder>")))).count();
    super::super::input::insert_input_text(&mut app, "/provenance-skill");
    app.submit_input();
    assert_eq!(app.session.messages.iter().filter(|message| !message.content.iter().any(|block| matches!(block, crate::message::ContentBlock::Text { text, .. } if text.trim_start().starts_with("<system-reminder>")))).count(), before_bare, "bare skill stays activation-only");
    assert!(!app.is_processing);
}

#[test]
fn image_provenance_repeated_multiline_paste_rebases_owned_marker() {
    for image_before in [false, true] {
        for text in [
            "one\ntwo\nthree\nfour\nfive",
            "a\nb\nc\nd\ne",
            "é\nβ\n图\n🌈\n[image 1]",
        ] {
            let mut app = create_test_app();
            let png = if image_before {
                let png = paste_selection_test_png(&mut app, 95);
                super::super::input::handle_text_paste(&mut app, text.to_string());
                png
            } else {
                super::super::input::handle_text_paste(&mut app, text.to_string());
                paste_selection_test_png(&mut app, 95)
            };
            super::super::input::handle_text_paste(&mut app, text.to_string());
            let raw = if image_before {
                format!("[image 1]{text}")
            } else {
                format!("{text}[image 1]")
            };
            assert_eq!(app.input, raw);
            let prepared = super::super::input::take_prepared_input(&mut app);
            assert_eq!(prepared.raw_input, raw);
            assert_eq!(
                prepared.expanded, text,
                "owned marker leaked after paste expansion"
            );
            assert_eq!(
                prepared.images,
                vec![("image/png".to_string(), png.clone())]
            );
            super::super::remote::restore_prepared_remote_input(&mut app, prepared);
            app.submit_input();
            let message = app.session.messages.last().unwrap();
            let sent: String = message
                .content
                .iter()
                .filter_map(|block| match block {
                    crate::message::ContentBlock::Text { text, .. } => Some(text.as_str()),
                    _ => None,
                })
                .collect();
            assert_eq!(sent, text);
            assert!(message.content.iter().any(|block| matches!(block,
            crate::message::ContentBlock::Image { data, .. } if data == &png)));
        }
    }
}
#[test]
fn image_provenance_collapsed_paste_fallback_retains_command_and_png() {
    let rt = tokio::runtime::Runtime::new().unwrap();
    let _guard = rt.enter();
    for command in ["/help", "/definitely-no-provenance-skill"] {
        let mut app = create_test_app();
        super::super::input::handle_text_paste(
            &mut app,
            format!("{command} {}", "argument\n".repeat(6)),
        );
        assert_eq!(app.pasted_contents.len(), 1);
        let png = paste_selection_test_png(&mut app, 86);
        let prepared = super::super::input::take_prepared_input(&mut app);
        app.is_remote = true;
        app.runtime_mode = super::super::AppRuntimeMode::RemoteClient;
        let mut remote = crate::tui::backend::RemoteConnection::dummy();
        remote.mark_history_loaded();
        rt.block_on(super::super::remote::submit_remote_slash_input(
            &mut app,
            &mut remote,
            prepared,
        ))
        .unwrap();
        assert_eq!(app.display_messages().last().unwrap().role, "error");
        assert!(
            app.queued_messages.is_empty(),
            "collapsed command became a model prompt"
        );
        assert_eq!(app.pending_images, vec![("image/png".into(), png)]);
    }
}
#[test]
fn image_provenance_remote_owned_prefix_does_not_activate_commands() {
    let rt = tokio::runtime::Runtime::new().unwrap();
    let _guard = rt.enter();
    let temp = tempfile::tempdir().unwrap();
    let skill_dir = temp.path().join(".jcode/skills/provenance-skill");
    std::fs::create_dir_all(&skill_dir).unwrap();
    std::fs::write(skill_dir.join("SKILL.md"), "---\nname: provenance-skill\ndescription: Marker routing fixture\n---\nKeep prompt text.\n").unwrap();
    for text in [
        "!echo must-remain-prompt",
        "/help",
        "/model",
        "/provenance-skill prompt",
    ] {
        let mut app = create_test_app();
        let png = paste_selection_test_png(&mut app, 85);
        app.session.working_dir = Some(temp.path().to_string_lossy().to_string());
        app.refresh_skills_snapshot();
        assert!(
            app.current_skills_snapshot()
                .get("provenance-skill")
                .is_some()
        );
        app.is_remote = true;
        app.runtime_mode = super::super::AppRuntimeMode::RemoteClient;
        super::super::input::insert_input_text(&mut app, text);
        let mut remote = crate::tui::backend::RemoteConnection::dummy();
        remote.mark_history_loaded();
        rt.block_on(app.handle_remote_key(KeyCode::Enter, KeyModifiers::empty(), &mut remote))
            .unwrap();
        let pending = app
            .rate_limit_pending_message
            .as_ref()
            .expect("must send a prompt, not run a command");
        assert_eq!(pending.content, text);
        assert_eq!(pending.images, vec![("image/png".into(), png)]);
        assert!(app.help_scroll.is_none());
        assert!(app.active_skill.is_none());
    }
}
