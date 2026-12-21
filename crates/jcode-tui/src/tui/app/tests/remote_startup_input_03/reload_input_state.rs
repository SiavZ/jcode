// Purpose: Check self-development launches and restored queue, prompt, attachment and view state.
// Invariants: Keep queued work pending until idle and accept legacy input while restoring in-flight prompts and interrupts.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/tests/remote_startup_input_03/reload_input_state.rs
// ├── crates/jcode-base/src/env.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-env/src/lib.rs
// ├── crates/jcode-tui/src/tui/app/input/submission.rs
// ├── crates/jcode-tui/src/tui/app/observe.rs
// ├── crates/jcode-tui/src/tui/app/pending_actions.rs
// ├── crates/jcode-tui/src/tui/app/runtime_types.rs
// ├── crates/jcode-tui/src/tui/app/split_view.rs
// ├── crates/jcode-tui/src/tui/app/state_ui.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_reload_input.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_runtime.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_startup_input.rs
// ├── crates/jcode-tui/src/tui/app/tests/support_failover/part_01.rs
// ├── crates/jcode-tui/src/tui/app/tests/support_failover/part_01/repository_fixtures.rs
// ├── crates/jcode-tui/src/tui/app/tui_lifecycle.rs
// ├── crates/jcode-tui/src/tui/app/turn_fields.rs
// ├── crates/jcode-tui/src/tui/panel_state.rs
// ├── crates/jcode-tui/src/tui/render_state.rs
// ├── external: std [test]
// └── external: tempfile [test]
use super::*;

#[test]
fn test_selfdev_command_spawns_session_in_test_mode() {
    let _guard = crate::storage::lock_test_env();
    let temp_home = tempfile::TempDir::new().expect("temp home");
    let prev_home = jcode_env::var_os("JCODE_HOME");
    let prev_test = jcode_env::var_os("JCODE_TEST_SESSION");
    crate::env::set_var("JCODE_HOME", temp_home.path());
    crate::env::set_var("JCODE_TEST_SESSION", "1");

    let repo = create_jcode_repo_fixture();
    let mut app = create_test_app();
    app.session.working_dir = Some(repo.path().display().to_string());

    app.input = "/selfdev fix the markdown renderer".to_string();
    app.submit_input();

    let last = app.display_messages().last().expect("selfdev message");
    assert!(last.content.contains("Created self-dev session"));
    assert!(
        last.content
            .contains("Prompt captured but not delivered in test mode")
    );
    assert_eq!(app.status_notice(), Some("Self-dev".to_string()));

    let sessions_dir = crate::storage::jcode_dir().unwrap().join("sessions");
    let entries: Vec<_> = std::fs::read_dir(&sessions_dir)
        .expect("sessions dir")
        .flatten()
        .collect();
    assert!(
        !entries.is_empty(),
        "expected spawned self-dev session file"
    );

    if let Some(prev_home) = prev_home {
        crate::env::set_var("JCODE_HOME", prev_home);
    } else {
        crate::env::remove_var("JCODE_HOME");
    }
    if let Some(prev_test) = prev_test {
        crate::env::set_var("JCODE_TEST_SESSION", prev_test);
    } else {
        crate::env::remove_var("JCODE_TEST_SESSION");
    }
}

#[test]
fn test_save_and_restore_reload_state_preserves_queued_messages() {
    with_temp_jcode_home(|| {
        let mut app = create_test_app();
        let session_id = format!("test-reload-{}", std::process::id());

        app.input = "draft".to_string();
        app.cursor_pos = 3;
        app.queued_messages.push("queued one".to_string());
        app.queued_messages.push("queued two".to_string());
        app.hidden_queued_system_messages
            .push("continue silently".to_string());
        app.save_input_for_reload(&session_id);

        let restored =
            App::restore_input_for_reload(&session_id).expect("reload state should exist");
        assert_eq!(restored.input, "draft");
        assert_eq!(restored.cursor, 3);
        assert_eq!(restored.queued_messages, vec!["queued one", "queued two"]);
        assert_eq!(
            restored.hidden_queued_system_messages,
            vec!["continue silently"]
        );

        assert!(App::restore_input_for_reload(&session_id).is_none());
    });
}

#[test]
fn test_new_for_remote_restored_queued_messages_stay_queued_until_remote_idle() {
    with_temp_jcode_home(|| {
        let mut app = create_test_app();
        let session_id = format!("test-remote-queued-restore-{}", std::process::id());

        app.queued_messages.push("queued one".to_string());
        app.queued_messages.push("queued two".to_string());
        app.hidden_queued_system_messages
            .push("continue silently".to_string());
        app.save_input_for_reload(&session_id);

        let restored = App::new_for_remote(Some(session_id));
        assert_eq!(restored.queued_messages(), &["queued one", "queued two"]);
        assert_eq!(
            restored.hidden_queued_system_messages,
            vec!["continue silently"]
        );
        assert!(!restored.pending_queued_dispatch);
        assert!(!restored.is_processing);
        assert!(matches!(restored.status, ProcessingStatus::Idle));
    });
}

#[test]
fn test_save_and_restore_startup_submission_preserves_pending_images() {
    with_temp_jcode_home(|| {
        let session_id = "session_startup_prompt";
        App::save_startup_submission_for_session(
            session_id,
            "describe this".to_string(),
            vec![("image/png".to_string(), "abc123".to_string())],
        );

        let restored =
            App::restore_input_for_reload(session_id).expect("startup submission should restore");
        assert_eq!(restored.input, "describe this");
        assert!(restored.submit_on_restore);
        assert_eq!(restored.pending_images.len(), 1);
        assert_eq!(restored.pending_images[0].0, "image/png");
        assert_eq!(restored.pending_images[0].1, "abc123");
    });
}

#[test]
fn test_save_and_restore_reload_state_preserves_interleave_and_pending_retry() {
    with_temp_jcode_home(|| {
        let mut app = create_test_app();
        let session_id = format!("test-reload-pending-{}", std::process::id());

        app.input = "draft".to_string();
        app.cursor_pos = 5;
        app.interleave_message = Some("urgent now".to_string());
        app.pending_soft_interrupts = vec![
            "already sent one".to_string(),
            "already sent two".to_string(),
        ];
        app.pending_soft_interrupt_requests = vec![(17, "already sent two".to_string())];
        app.rate_limit_pending_message = Some(PendingRemoteMessage {
            jarvis_voice: false,
            content: "retry me".to_string(),
            images: vec![("image/png".to_string(), "abc123".to_string())],
            is_system: true,
            system_reminder: Some("continue silently".to_string()),
            auto_retry: true,
            retry_attempts: 2,
            retry_at: None,
            overload_attempts: 0,
        });
        app.rate_limit_reset = Some(std::time::Instant::now() + std::time::Duration::from_secs(5));
        app.save_input_for_reload(&session_id);

        let restored =
            App::restore_input_for_reload(&session_id).expect("reload state should exist");
        assert_eq!(restored.interleave_message.as_deref(), Some("urgent now"));
        assert_eq!(
            restored.pending_soft_interrupts,
            vec!["already sent one", "already sent two"]
        );
        assert_eq!(
            restored.pending_soft_interrupt_resend,
            Some(vec!["already sent two".to_string()])
        );

        let pending = restored
            .rate_limit_pending_message
            .expect("pending retry should restore");
        assert_eq!(pending.content, "retry me");
        assert_eq!(
            pending.images,
            vec![("image/png".to_string(), "abc123".to_string())]
        );
        assert!(pending.is_system);
        assert_eq!(
            pending.system_reminder.as_deref(),
            Some("continue silently")
        );
        assert!(pending.auto_retry);
        assert_eq!(pending.retry_attempts, 2);
        assert!(pending.retry_at.is_some());
        assert!(restored.rate_limit_reset.is_some());
    });
}

#[test]
fn test_save_and_restore_reload_state_promotes_inflight_prompt_to_startup_submission() {
    with_temp_jcode_home(|| {
        let mut app = create_test_app();
        let session_id = format!("test-reload-inflight-prompt-{}", std::process::id());

        app.rate_limit_pending_message = Some(PendingRemoteMessage {
            jarvis_voice: false,
            content: "finish the refactor".to_string(),
            images: vec![("image/png".to_string(), "abc123".to_string())],
            is_system: false,
            system_reminder: None,
            auto_retry: false,
            retry_attempts: 0,
            retry_at: None,
            overload_attempts: 0,
        });
        app.rate_limit_reset = None;
        app.save_input_for_reload(&session_id);

        let restored =
            App::restore_input_for_reload(&session_id).expect("reload state should exist");
        assert_eq!(restored.input, "finish the refactor");
        assert_eq!(restored.cursor, "finish the refactor".len());
        assert!(
            restored.submit_on_restore,
            "in-flight prompt should resume automatically"
        );
        assert_eq!(restored.pending_images.len(), 1);
        assert!(
            restored.rate_limit_pending_message.is_none(),
            "promoted startup submission should not linger as a passive pending retry"
        );
    });
}

#[test]
fn test_save_and_restore_reload_state_preserves_observe_mode() {
    with_temp_jcode_home(|| {
        let mut app = create_test_app();
        let session_id = format!("test-reload-observe-{}", std::process::id());

        app.set_observe_mode_enabled(true, true);
        app.observe_page_markdown = "# Observe\n\nPersist me through reload.".to_string();
        app.observe_page_updated_at_ms = 42;
        app.save_input_for_reload(&session_id);

        let restored =
            App::restore_input_for_reload(&session_id).expect("reload state should exist");
        assert!(restored.observe_mode_enabled);
        assert_eq!(
            restored.observe_page_markdown,
            "# Observe\n\nPersist me through reload."
        );
        assert_eq!(restored.observe_page_updated_at_ms, 42);
    });
}

#[test]
fn test_save_and_restore_reload_state_preserves_split_view_mode() {
    with_temp_jcode_home(|| {
        let mut app = create_test_app();
        let session_id = format!("test-reload-splitview-{}", std::process::id());

        app.set_split_view_enabled(true, true);
        app.save_input_for_reload(&session_id);

        let restored =
            App::restore_input_for_reload(&session_id).expect("reload state should exist");
        assert!(restored.split_view_enabled);
    });
}

#[test]
fn test_new_for_remote_restores_observe_mode_from_reload_state() {
    with_temp_jcode_home(|| {
        let mut app = create_test_app();
        let session_id = format!("test-remote-observe-{}", std::process::id());

        app.set_observe_mode_enabled(true, true);
        app.observe_page_markdown = "# Observe\n\nRestored after reload.".to_string();
        app.observe_page_updated_at_ms = 99;
        app.save_input_for_reload(&session_id);

        let restored = App::new_for_remote(Some(session_id));
        assert!(restored.observe_mode_enabled());
        let page = restored
            .side_panel()
            .focused_page()
            .expect("observe page should be focused");
        assert_eq!(page.id, "observe");
        assert!(page.content.contains("Restored after reload."));
    });
}

#[test]
fn test_new_for_remote_restores_split_view_from_reload_state() {
    with_temp_jcode_home(|| {
        let mut app = create_test_app();
        let session_id = "test-remote-splitview";

        app.set_split_view_enabled(true, true);
        app.save_input_for_reload(session_id);

        let restored = App::new_for_remote(Some(session_id.to_string()));
        assert!(restored.split_view_enabled());
        let page = restored
            .side_panel()
            .focused_page()
            .expect("split view page should be focused");
        assert_eq!(page.id, "split_view");
        assert!(page.content.contains("Split View"));
    });
}

#[test]
fn test_restore_reload_state_supports_legacy_input_format() {
    with_temp_jcode_home(|| {
        let session_id = format!("test-reload-legacy-{}", std::process::id());
        let jcode_dir = crate::storage::jcode_dir().unwrap();
        let path = jcode_dir.join(format!("client-input-{}", session_id));
        std::fs::write(&path, "2\nhello").unwrap();

        let restored =
            App::restore_input_for_reload(&session_id).expect("legacy reload state should restore");
        assert_eq!(restored.input, "hello");
        assert_eq!(restored.cursor, 2);
        assert!(restored.queued_messages.is_empty());
    });
}

#[test]
fn test_new_for_remote_requeues_restored_pending_soft_interrupts() {
    with_temp_jcode_home(|| {
        let mut app = create_test_app();
        let session_id = "test-remote-restore";

        let image = |data: &str| ("image/png".to_string(), data.to_string());
        app.interleave_message = Some("local interleave".to_string());
        app.interleave_images = vec![image("interleave")];
        app.pending_soft_interrupts = vec!["sent one".to_string(), "sent two".to_string()];
        app.pending_soft_interrupt_requests =
            vec![(101, "sent one".to_string()), (102, "sent two".to_string())];
        app.pending_soft_interrupt_images = vec![(102, vec![image("interrupt")])];
        app.queued_messages.push("queued later".to_string());
        app.queued_message_images = vec![image("queued")];
        app.save_input_for_reload(session_id);

        let restored = App::new_for_remote(Some(session_id.to_string()));
        assert!(restored.interleave_message.is_none());
        assert_eq!(
            restored.queued_messages(),
            &["local interleave", "sent one", "sent two", "queued later"]
        );
        // Attachments of an unacknowledged interrupt survive reload, in text order.
        assert_eq!(
            restored.queued_message_images,
            vec![image("interleave"), image("interrupt"), image("queued")]
        );
    });
}
