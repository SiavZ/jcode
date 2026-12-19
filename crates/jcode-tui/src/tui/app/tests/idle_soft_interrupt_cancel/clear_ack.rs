// Purpose: Verify clear acknowledgements against failed writes, late responses and duplicate prompts.
// Invariants: Recover only the acknowledged prefix and preserve newly queued or recalled drafts.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/tests/idle_soft_interrupt_cancel/clear_ack.rs
// ├── crates/jcode-protocol/src/wire/events.rs
// ├── crates/jcode-tui/src/tui/app/event_wrappers.rs
// ├── crates/jcode-tui/src/tui/app/input/queue.rs
// ├── crates/jcode-tui/src/tui/app/remote/queue_recovery.rs
// ├── crates/jcode-tui/src/tui/app/remote_followups.rs
// ├── crates/jcode-tui/src/tui/app/tests/support_failover/part_01.rs
// ├── crates/jcode-tui/src/tui/backend.rs
// ├── crates/jcode-tui/src/tui/backend/connection_state.rs
// ├── crates/jcode-tui/src/tui/backend/soft_interrupts.rs
// ├── external: std [test]
// └── external: tokio [test]
use super::*;

#[test]
fn soft_interrupt_clear_ack_fallback_retains_payload_until_confirmed() {
    with_temp_jcode_home(|| {
        let rt = tokio::runtime::Runtime::new().unwrap();
        let _guard = rt.enter();
        let mut app = create_test_app();
        app.is_remote = true;
        let mut remote = crate::tui::backend::RemoteConnection::dummy();
        remote.mark_history_loaded();
        app.track_pending_soft_interrupt(41, "original".into());
        app.track_pending_soft_interrupt(42, "correction".into());
        app.queued_messages.push("later request".into());
        app.soft_interrupt_recovery = Some(remote::queue_recovery::SoftInterruptRecovery::ById(
            999,
            Instant::now() - Duration::from_secs(60),
        ));

        rt.block_on(remote::process_remote_followups(&mut app, &mut remote));
        assert_eq!(app.pending_soft_interrupts, ["original", "correction"]);
        assert_eq!(app.pending_soft_interrupt_requests.len(), 2);
        assert_eq!(app.sent_soft_interrupts.len(), 2);
        assert_eq!(app.queued_messages, ["later request"]);
        assert!(!app.is_processing);
        let clear_id = app.soft_interrupt_recovery.unwrap().request_id().unwrap();
        for id in [999, u64::MAX] {
            app.handle_server_event(crate::protocol::ServerEvent::Ack { id }, &mut remote);
        }
        app.handle_server_event(
            crate::protocol::ServerEvent::SoftInterruptsCancelled {
                id: clear_id,
                cancelled: vec![crate::tui::backend::soft_interrupt_client_id(41)],
                not_queued: vec![],
            },
            &mut remote,
        );
        assert_eq!(app.pending_soft_interrupts, ["original", "correction"]);
        app.soft_interrupt_recovery =
            Some(remote::queue_recovery::SoftInterruptRecovery::ClearAll(
                clear_id,
                Instant::now() - Duration::from_secs(60),
                app.pending_soft_interrupts.len(),
            ));
        rt.block_on(remote::process_remote_followups(&mut app, &mut remote));
        let retry_id = app.soft_interrupt_recovery.unwrap().request_id().unwrap();
        assert_ne!(retry_id, clear_id);
        app.handle_server_event(
            crate::protocol::ServerEvent::Ack { id: clear_id },
            &mut remote,
        );
        assert_eq!(app.pending_soft_interrupts, ["original", "correction"]);
        assert_eq!(app.queued_messages, ["later request"]);
        for _ in 0..2 {
            app.handle_server_event(
                crate::protocol::ServerEvent::Ack { id: retry_id },
                &mut remote,
            );
            assert_eq!(
                app.queued_messages,
                ["original", "correction", "later request"]
            );
            assert!(app.pending_soft_interrupts.is_empty());
            assert!(app.pending_soft_interrupt_requests.is_empty());
            assert!(app.sent_soft_interrupts.is_empty());
            assert!(app.soft_interrupt_recovery.is_none());
        }
    });
}

#[test]
fn soft_interrupt_clear_ack_errors_retain_payload_and_reject_late_ack() {
    use crate::protocol::ServerEvent;
    use remote::queue_recovery::SoftInterruptRecovery;
    with_temp_jcode_home(|| {
        let rt = tokio::runtime::Runtime::new().unwrap();
        let _guard = rt.enter();
        let mut app = create_test_app();
        app.is_remote = true;
        let mut remote = crate::tui::backend::RemoteConnection::dummy();
        remote.mark_history_loaded();
        app.track_pending_soft_interrupt(41, "same prompt".into());
        app.track_pending_soft_interrupt(42, "same prompt".into());
        app.queued_messages.push("later request".into());
        rt.block_on(remote::process_remote_followups(&mut app, &mut remote));
        let by_id = app.soft_interrupt_recovery.unwrap().request_id().unwrap();
        app.handle_server_event(ServerEvent::Ack { id: by_id }, &mut remote);
        assert_eq!(
            app.pending_soft_interrupts.len(),
            2,
            "by-id Ack is not a verdict"
        );
        // Recovery errors are control traffic even if another turn has since started.
        app.is_processing = true;
        app.current_message_id = Some(777);
        app.handle_server_event(
            ServerEvent::Error {
                id: by_id,
                message: "store inaccessible".into(),
                retry_after_secs: None,
                server_resumes: false,
            },
            &mut remote,
        );
        assert!(app.is_processing);
        assert_eq!(app.current_message_id, Some(777));
        assert!(matches!(
            app.soft_interrupt_recovery,
            Some(SoftInterruptRecovery::RetryClear(_))
        ));
        app.is_processing = false;
        app.current_message_id = None;
        for _ in 0..2 {
            app.soft_interrupt_recovery = Some(SoftInterruptRecovery::RetryClear(
                Instant::now() - Duration::from_secs(60),
            ));
            rt.block_on(remote::process_remote_followups(&mut app, &mut remote));
            let clear_id = app.soft_interrupt_recovery.unwrap().request_id().unwrap();
            app.handle_server_event(
                ServerEvent::Error {
                    id: clear_id,
                    message: "clear still failed".into(),
                    retry_after_secs: None,
                    server_resumes: false,
                },
                &mut remote,
            );
            app.handle_server_event(ServerEvent::Ack { id: clear_id }, &mut remote);
            rt.block_on(remote::process_remote_followups(&mut app, &mut remote));
            assert_eq!(app.pending_soft_interrupts, ["same prompt", "same prompt"]);
            assert_eq!(app.pending_soft_interrupt_requests.len(), 2);
            assert_eq!(app.sent_soft_interrupts.len(), 2);
            assert_eq!(app.queued_messages, ["later request"]);
            assert!(!app.is_processing);
            assert!(matches!(
                app.soft_interrupt_recovery,
                Some(SoftInterruptRecovery::RetryClear(_))
            ));
        }
    });
}

#[test]
fn soft_interrupt_clear_ack_unnamed_snapshot_and_failed_write_preserve_pending() {
    use remote::queue_recovery::SoftInterruptRecovery;
    with_temp_jcode_home(|| {
        let rt = tokio::runtime::Runtime::new().unwrap();
        let _guard = rt.enter();
        for fail_write in [false, true] {
            let mut app = create_test_app();
            app.is_remote = true;
            let mut remote = crate::tui::backend::RemoteConnection::dummy();
            remote.mark_history_loaded();
            // Reloaded snapshots have no request IDs to cancel individually.
            app.pending_soft_interrupts.push("restored prompt".into());
            app.queued_messages.push("later request".into());
            if fail_write {
                remote.close_dummy_peer();
            }
            rt.block_on(remote::process_remote_followups(&mut app, &mut remote));
            assert_eq!(app.pending_soft_interrupts, ["restored prompt"]);
            assert_eq!(app.queued_messages, ["later request"]);
            assert!(!app.is_processing);
            if fail_write {
                assert!(matches!(
                    app.soft_interrupt_recovery,
                    Some(SoftInterruptRecovery::RetryClear(_))
                ));
                rt.block_on(remote::process_remote_followups(&mut app, &mut remote));
                assert_eq!(app.pending_soft_interrupts, ["restored prompt"]);
            } else {
                let clear_id = app.soft_interrupt_recovery.unwrap().request_id().unwrap();
                app.handle_server_event(
                    crate::protocol::ServerEvent::Ack { id: clear_id },
                    &mut remote,
                );
                assert_eq!(app.queued_messages, ["restored prompt", "later request"]);
            }
        }
    });
}

#[test]
fn soft_interrupt_clear_ack_recovers_only_its_original_prefix() {
    use crate::protocol::ServerEvent;
    use remote::queue_recovery::SoftInterruptRecovery;
    with_temp_jcode_home(|| {
        let rt = tokio::runtime::Runtime::new().unwrap();
        let _guard = rt.enter();
        for duplicate_text in [false, true] {
            let mut app = create_test_app();
            app.is_remote = true;
            let mut remote = crate::tui::backend::RemoteConnection::dummy();
            remote.mark_history_loaded();
            app.track_pending_soft_interrupt(41, "old follow-up".into());
            app.soft_interrupt_recovery = Some(SoftInterruptRecovery::ById(
                999,
                Instant::now() - Duration::from_secs(60),
            ));
            rt.block_on(remote::process_remote_followups(&mut app, &mut remote));
            let clear_id = app.soft_interrupt_recovery.unwrap().request_id().unwrap();
            let newer = if duplicate_text {
                "old follow-up"
            } else {
                "new follow-up"
            };
            app.is_processing = true;
            app.current_message_id = Some(100);
            app.track_pending_soft_interrupt(101, newer.into());
            app.queued_messages.push("later queued prompt".into());
            app.handle_server_event(ServerEvent::Ack { id: clear_id }, &mut remote);
            assert_eq!(
                app.queued_messages,
                ["old follow-up", "later queued prompt"]
            );
            assert_eq!(app.pending_soft_interrupts, [newer]);
            assert_eq!(app.sent_soft_interrupts, [(101, newer.into())]);
            assert_eq!(app.pending_soft_interrupt_requests, [(101, newer.into())]);
            assert!(app.is_processing);
            assert_eq!(app.current_message_id, Some(100));
            app.handle_server_event(ServerEvent::Ack { id: clear_id }, &mut remote);
            assert_eq!(
                app.queued_messages.len(),
                2,
                "duplicate Ack cannot replay again"
            );
            app.handle_server_event(ServerEvent::Ack { id: 101 }, &mut remote);
            assert!(app.pending_soft_interrupt_requests.is_empty());
            assert_eq!(app.pending_soft_interrupts, [newer]);
        }
    });
}

#[test]
fn soft_interrupt_clear_ack_excludes_injected_prefix_and_keeps_new_duplicate_tracking() {
    use crate::protocol::ServerEvent;
    use remote::queue_recovery::SoftInterruptRecovery;
    with_temp_jcode_home(|| {
        let rt = tokio::runtime::Runtime::new().unwrap();
        let _guard = rt.enter();
        for restored in [false, true] {
            for injected_count in [1, 2] {
                let mut app = create_test_app();
                app.is_remote = true;
                let mut remote = crate::tui::backend::RemoteConnection::dummy();
                remote.mark_history_loaded();
                if restored {
                    app.pending_soft_interrupts = vec!["same".into(), "same".into()];
                } else {
                    for id in [41, 42] {
                        app.track_pending_soft_interrupt(id, "same".into());
                        app.handle_server_event(ServerEvent::Ack { id }, &mut remote);
                    }
                    app.soft_interrupt_recovery = Some(SoftInterruptRecovery::ById(
                        999,
                        Instant::now() - Duration::from_secs(60),
                    ));
                }
                rt.block_on(remote::process_remote_followups(&mut app, &mut remote));
                let clear_id = app.soft_interrupt_recovery.unwrap().request_id().unwrap();
                app.track_pending_soft_interrupt(101, "same".into());
                app.handle_server_event(
                    ServerEvent::SoftInterruptInjected {
                        content: vec!["same"; injected_count].join("\n\n"),
                        display_role: None,
                        point: "tool_start".into(),
                        tools_skipped: None,
                        client_ids: vec![],
                    },
                    &mut remote,
                );
                app.handle_server_event(ServerEvent::Ack { id: clear_id }, &mut remote);
                assert_eq!(app.queued_messages, vec!["same"; 2 - injected_count]);
                assert_eq!(app.pending_soft_interrupts, ["same"]);
                assert_eq!(app.sent_soft_interrupts, [(101, "same".into())]);
                assert_eq!(app.pending_soft_interrupt_requests, [(101, "same".into())]);
            }
        }
    });
}

#[test]
fn soft_interrupt_clear_ack_excludes_a_draft_recalled_before_a_new_send() {
    use crate::protocol::ServerEvent;
    use remote::queue_recovery::SoftInterruptRecovery;
    with_temp_jcode_home(|| {
        let rt = tokio::runtime::Runtime::new().unwrap();
        let _guard = rt.enter();
        let mut app = create_test_app();
        app.is_remote = true;
        let mut remote = crate::tui::backend::RemoteConnection::dummy();
        remote.mark_history_loaded();
        app.track_pending_soft_interrupt(41, "recalled draft".into());
        app.soft_interrupt_recovery = Some(SoftInterruptRecovery::ById(
            999,
            Instant::now() - Duration::from_secs(60),
        ));
        rt.block_on(remote::process_remote_followups(&mut app, &mut remote));
        let clear_id = app.soft_interrupt_recovery.unwrap().request_id().unwrap();
        assert!(input::retrieve_pending_message_for_edit(&mut app));
        app.track_pending_soft_interrupt(101, "new follow-up".into());
        app.handle_server_event(ServerEvent::Ack { id: clear_id }, &mut remote);
        assert!(app.queued_messages.is_empty());
        assert_eq!(app.input, "recalled draft");
        assert_eq!(app.pending_soft_interrupts, ["new follow-up"]);
        assert_eq!(
            app.pending_soft_interrupt_requests,
            [(101, "new follow-up".into())]
        );
    });
}
