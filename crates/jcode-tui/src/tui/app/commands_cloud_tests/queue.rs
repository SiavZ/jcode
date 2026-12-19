// Purpose: Test queued cloud handoffs against unsent work, idle dispatch, session changes and stale preparation results.
// Invariants: A handoff never consumes unsent drafts or queues, waits for idle with no staged turn, and preparation results apply only to their own request.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/commands_cloud_tests/queue.rs
// ├── crates/jcode-tui/src/tui/app/commands/context.rs
// ├── crates/jcode-tui/src/tui/app/commands_cloud.rs
// ├── crates/jcode-tui/src/tui/app/commands_cloud/handoff.rs
// ├── crates/jcode-tui/src/tui/app/commands_cloud/job.rs
// ├── crates/jcode-tui/src/tui/app/commands_cloud/request.rs
// ├── crates/jcode-tui/src/tui/app/commands_cloud_tests.rs
// ├── crates/jcode-tui/src/tui/app/input/basic_keys.rs
// ├── crates/jcode-tui/src/tui/app/input/queue.rs
// ├── crates/jcode-tui/src/tui/app/input/submission.rs
// ├── crates/jcode-tui/src/tui/app/runtime_types.rs
// └── crates/jcode-tui/src/tui/app/tests/support_failover/part_01.rs
use super::*;

#[test]
fn handoff_error_identifies_blocking_queue_without_its_contents() {
    let mut app = crate::tui::app::tests::create_test_app();
    let session = crate::tui::app::commands::active_session_id(&app);
    app.queued_messages.push("private prompt".into());
    handle_cloud_command(&mut app, "/cloud", &session);
    let error = &app.display_messages.last().unwrap().content;
    assert!(error.contains("queued messages would be lost"));
    assert!(!error.contains("private prompt"));

    app.queued_messages.clear();
    app.pending_cloud_handoff = Some(pending(CloudCommand::Return, &session));
    app.pending_soft_interrupt_requests
        .push((1, "private interrupt".into()));
    assert!(app.take_ready_cloud_handoff().is_none());
    let error = &app.display_messages.last().unwrap().content;
    assert!(error.contains("unacknowledged interrupts would be lost"));
    assert!(!error.contains("private interrupt"));
}

#[test]
fn acceptance_refuses_unsent_state_without_consuming_it() {
    for (label, populate) in unsent_cases() {
        let mut app = crate::tui::app::tests::create_test_app();
        app.is_processing = true;
        populate(&mut app);
        let before = unsent_snapshot(&app);
        let session = crate::tui::app::commands::active_session_id(&app);
        handle_cloud_command(&mut app, "/local", &session);
        assert!(app.pending_cloud_handoff.is_none(), "{label}");
        assert!(app.cloud_job.is_none(), "{label}");
        assert_eq!(unsent_snapshot(&app), before, "{label}");
    }
    let mut app = crate::tui::app::tests::create_test_app();
    app.input = "/local".into();
    app.pending_images
        .push(("image/png".into(), "attachment".into()));
    let before = unsent_snapshot(&app);
    app.submit_input();
    assert_eq!(unsent_snapshot(&app), before);
    assert!(app.pending_cloud_handoff.is_none());
    assert!(app.cloud_job.is_none());
}

#[test]
fn safe_dispatch_rechecks_new_unsent_work_without_spawning() {
    for (label, populate) in unsent_cases() {
        let mut app = crate::tui::app::tests::create_test_app();
        let session = crate::tui::app::commands::active_session_id(&app);
        app.is_processing = true;
        handle_cloud_command(&mut app, "/local", &session);
        assert!(app.pending_cloud_handoff.is_some());
        populate(&mut app);
        let before = unsent_snapshot(&app);
        app.is_processing = false;
        assert!(app.poll_cloud_job(), "{label}");
        assert!(app.pending_cloud_handoff.is_none(), "{label}");
        assert!(app.cloud_job.is_none(), "{label}");
        assert!(!app.cloud_handoff_blocks_work(), "{label}");
        assert_eq!(unsent_snapshot(&app), before, "{label}");
        assert!(
            app.display_messages
                .last()
                .unwrap()
                .content
                .contains("Nothing was removed")
        );
    }
}

#[test]
fn safe_dispatch_uses_original_session_and_cancels_after_session_change() {
    let mut app = crate::tui::app::tests::create_test_app();
    let session = crate::tui::app::commands::active_session_id(&app);
    app.pending_cloud_handoff = Some(pending(CloudCommand::Return, &session));
    app.is_processing = true;
    assert!(app.take_ready_cloud_handoff().is_none());
    app.is_processing = false;
    app.pending_turn = true;
    assert!(app.take_ready_cloud_handoff().is_none());
    app.pending_turn = false;
    let ready = app
        .take_ready_cloud_handoff()
        .expect("idle request dispatched");
    assert_eq!(ready.session_id, session);
    assert_eq!(ready.command, CloudCommand::Return);
    assert!(
        app.cloud_job.is_none(),
        "deterministic dispatch helper never spawns"
    );
    app.pending_cloud_handoff = Some(ready);
    app.is_remote = true;
    app.remote_session_id = Some("different-session".into());
    assert!(app.poll_cloud_job());
    assert!(app.pending_cloud_handoff.is_none());
    assert!(app.cloud_job.is_none());
    assert!(
        app.display_messages
            .last()
            .unwrap()
            .content
            .contains("active session changed")
    );
}

#[test]
fn busy_enter_keeps_new_draft_out_of_interleave() {
    for queue_mode in [false, true] {
        let mut app = crate::tui::app::tests::create_test_app();
        app.is_processing = true;
        app.queue_mode = queue_mode;
        let session = crate::tui::app::commands::active_session_id(&app);
        handle_cloud_command(&mut app, "/local", &session);
        app.input = "new draft".into();
        crate::tui::app::input::handle_enter(&mut app);
        assert_eq!(app.input, "new draft");
        assert!(app.interleave_message.is_none());
        assert!(app.queued_messages.is_empty());
        app.is_processing = false;
        assert!(app.poll_cloud_job());
        assert!(app.pending_cloud_handoff.is_none());
        assert_eq!(app.input, "new draft");
    }
}

#[test]
fn queued_handoff_restores_draft_before_dispatch_recheck() {
    let mut app = crate::tui::app::tests::create_test_app();
    app.input = "unsent original draft".into();
    app.queued_commands.push("/local".into());
    crate::tui::app::input::run_queued_commands_local(&mut app);
    assert_eq!(app.input, "unsent original draft");
    assert!(app.pending_cloud_handoff.is_some());
    assert!(
        app.cloud_job.is_none(),
        "acceptance cannot race draft restoration"
    );
    assert!(app.poll_cloud_job());
    assert!(app.pending_cloud_handoff.is_none());
    assert!(app.cloud_job.is_none());
    assert_eq!(app.input, "unsent original draft");
}

#[test]
fn canceled_preparation_does_not_block_work() {
    let mut app = crate::tui::app::tests::create_test_app();
    app.pending_cloud_handoff = Some(pending(CloudCommand::Move { host: None }, "source"));
    let _tx = fake_job(&mut app, CloudCommand::Prepare { host: None });
    handle_cloud_command(&mut app, "/cloud cancel", "source");
    assert!(!app.cloud_handoff_blocks_work());
    assert!(
        app.cloud_job.is_some(),
        "preflight may finish independently"
    );
    app.input = "continue working here".into();
    app.submit_input();
    assert!(app.pending_turn);
    assert!(app.input.is_empty());
}

#[test]
fn busy_return_queues_without_spawning_and_status_preserves_target() {
    let mut app = crate::tui::app::tests::create_test_app();
    app.is_processing = true;
    assert!(handle_cloud_command(&mut app, "/local", "original-session"));
    let expected = app.pending_cloud_handoff.clone();
    assert!(
        app.cloud_job.is_none(),
        "no transfer child may start during a turn"
    );
    assert!(!app.poll_cloud_job());
    assert!(handle_cloud_command(
        &mut app,
        "/cloud status",
        "different-session"
    ));
    assert_eq!(app.pending_cloud_handoff, expected);
    assert_eq!(expected.unwrap().session_id, "original-session");
    assert!(app.cloud_handoff_blocks_work());
    app.input = "do more work".into();
    app.submit_input();
    assert_eq!(app.input, "do more work");
    assert!(!app.pending_turn);
    app.queued_commands.push("/cloud cancel".into());
    app.queued_messages.push("queued followup".into());
    app.is_processing = false;
    crate::tui::app::input::run_queued_commands_local(&mut app);
    assert_eq!(app.queued_commands, ["/cloud cancel"]);
    assert_eq!(app.queued_messages, ["queued followup"]);
    assert!(app.pending_cloud_handoff.is_some());
    app.is_processing = true;
    for cancel in ["/cloud cancel", "/local cancel"] {
        handle_cloud_command(&mut app, cancel, "different-session");
        assert!(app.pending_cloud_handoff.is_none());
        assert!(app.cloud_job.is_none());
        handle_cloud_command(&mut app, "/local", "original-session");
    }
}

#[test]
fn dispatch_waits_for_idle_and_staged_turn_and_completed_handoff() {
    let mut app = crate::tui::app::tests::create_test_app();
    app.pending_cloud_handoff = Some(pending(CloudCommand::Return, "original-session"));
    app.is_processing = true;
    assert!(!app.cloud_handoff_can_dispatch());
    app.is_processing = false;
    app.pending_turn = true;
    assert!(!app.cloud_handoff_can_dispatch());
    assert!(!app.poll_cloud_job());
    assert!(app.cloud_job.is_none());
    app.pending_turn = false;
    assert!(app.cloud_handoff_can_dispatch());
    let _tx = fake_job(&mut app, CloudCommand::Return);
    assert!(!app.cloud_handoff_can_dispatch());
    app.cloud_job = None;
    app.cloud_handoff_requested = Some(CloudHandoff::Local {
        session_id: "original-session".into(),
    });
    assert!(!app.cloud_handoff_can_dispatch());
    app.cloud_handoff_requested = None;
    app.should_quit = true;
    assert!(!app.cloud_handoff_can_dispatch());
}

#[cfg(unix)]
#[test]
fn prepared_host_is_pinned_without_starting_busy_transfer() {
    let mut app = crate::tui::app::tests::create_test_app();
    app.is_processing = true;
    app.pending_cloud_handoff = Some(pending(
        CloudCommand::Move { host: None },
        "original-session",
    ));
    let tx = fake_job(&mut app, CloudCommand::Prepare { host: None });
    tx.send(CloudEvent::Done(Ok(output(
        true,
        r#"{"host":"resolved-host"}"#,
    ))))
    .unwrap();
    assert!(app.poll_cloud_job());
    let queued = app.pending_cloud_handoff.as_ref().unwrap();
    assert_eq!(
        queued.command,
        CloudCommand::Move {
            host: Some("resolved-host".into())
        }
    );
    assert_eq!(queued.session_id, "original-session");
    assert!(queued.prepared);
    assert!(!app.poll_cloud_job());
    assert!(app.cloud_job.is_none());
    assert!(app.cloud_handoff_requested.is_none());
    assert!(!app.should_quit);
    app.is_processing = false;
    assert!(app.cloud_handoff_can_dispatch());
}

#[cfg(unix)]
#[test]
fn replacement_and_cancel_ignore_stale_preparation_results() {
    for cancel in [false, true] {
        let mut app = crate::tui::app::tests::create_test_app();
        app.is_processing = true;
        app.pending_cloud_handoff = Some(pending(
            CloudCommand::Move {
                host: Some("old".into()),
            },
            "original-session",
        ));
        let tx = fake_job(
            &mut app,
            CloudCommand::Prepare {
                host: Some("old".into()),
            },
        );
        handle_cloud_command(&mut app, "/cloud new", "replacement-session");
        let expected = app.pending_cloud_handoff.clone();
        assert_eq!(
            expected.as_ref().unwrap().command,
            CloudCommand::Move {
                host: Some("new".into())
            }
        );
        if cancel {
            handle_cloud_command(&mut app, "/local cancel", "replacement-session");
        }
        tx.send(CloudEvent::Done(Ok(output(true, r#"{"host":"old"}"#))))
            .unwrap();
        assert!(app.poll_cloud_job());
        assert_eq!(
            app.pending_cloud_handoff,
            if cancel { None } else { expected }
        );
        assert!(app.cloud_handoff_requested.is_none());
        assert!(!app.should_quit);
    }
}

#[cfg(unix)]
#[test]
fn preparation_failure_clears_only_its_own_request() {
    for replace in [false, true] {
        let mut app = crate::tui::app::tests::create_test_app();
        app.is_processing = true;
        app.pending_cloud_handoff = Some(pending(
            CloudCommand::Move { host: None },
            "original-session",
        ));
        let tx = fake_job(&mut app, CloudCommand::Prepare { host: None });
        if replace {
            handle_cloud_command(&mut app, "/local", "replacement-session");
        }
        tx.send(CloudEvent::Done(Ok(output(false, "")))).unwrap();
        app.poll_cloud_job();
        assert_eq!(app.pending_cloud_handoff.is_some(), replace);
        assert!(app.cloud_job.is_none());
    }
}

#[test]
fn active_transfer_rejects_replacement_and_cancellation_without_killing_job() {
    let mut app = crate::tui::app::tests::create_test_app();
    let _tx = fake_job(&mut app, CloudCommand::Return);
    handle_cloud_command(&mut app, "/cloud another", "different-session");
    handle_cloud_command(&mut app, "/cloud cancel", "different-session");
    assert!(app.pending_cloud_handoff.is_none());
    assert_eq!(
        app.cloud_job.as_ref().unwrap().command,
        CloudCommand::Return
    );
    assert!(app.cloud_handoff_blocks_work());
}
