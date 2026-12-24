// Purpose: Check blockers, changed routes, busy history and competing windows that stop a local resume.
// Invariants: A rejected resume sends nothing and keeps the draft.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/tests/serverless_local_resume/rejections.rs
// ├── crates/jcode-app-core/src/agent.rs
// ├── crates/jcode-app-core/src/serverless_client/in_flight.rs
// ├── crates/jcode-base/src/session/record.rs
// ├── crates/jcode-base/src/session/storage_paths.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-message-types/src/blocks.rs
// ├── crates/jcode-message-types/src/conversation.rs
// ├── crates/jcode-protocol/src/wire/events.rs
// ├── crates/jcode-session-types/src/lib.rs
// ├── crates/jcode-tui/src/tui/app.rs
// ├── crates/jcode-tui/src/tui/app/event_wrappers.rs
// ├── crates/jcode-tui/src/tui/app/input/auto_poke.rs
// ├── crates/jcode-tui/src/tui/app/remote/disconnected.rs
// ├── crates/jcode-tui/src/tui/app/remote/server_event_handlers.rs
// ├── crates/jcode-tui/src/tui/app/remote_followups.rs
// ├── crates/jcode-tui/src/tui/app/serverless_recovery.rs
// ├── crates/jcode-tui/src/tui/app/state_ui.rs
// ├── crates/jcode-tui/src/tui/app/tests/serverless_local_resume.rs
// ├── crates/jcode-tui/src/tui/app/tests/support_failover/part_01.rs
// ├── crates/jcode-tui/src/tui/app/tui_lifecycle_remote_startup.rs
// ├── crates/jcode-tui/src/tui/app/tui_lifecycle_runtime.rs
// ├── crates/jcode-tui/src/tui/backend.rs
// ├── external: crossterm [test]
// ├── external: serde_json [test]
// ├── external: std [test]
// └── external: tokio [test]
#[test]
fn local_resume_reports_blockers_and_rejects_stale_offers() {
    with_temp_jcode_home(|| {
        let rt = tokio::runtime::Runtime::new().unwrap();
        let _guard = rt.enter();
        let mut app = failed_hosted_window();
        app.is_processing = true;
        press_local_resume(&mut app, &rt);
        assert!(
            app.status_notice
                .as_ref()
                .unwrap()
                .0
                .contains("still running")
        );
        app.is_processing = false;
        app.remote_model_switch_in_flight = true;
        press_local_resume(&mut app, &rt);
        assert!(
            app.status_notice
                .as_ref()
                .unwrap()
                .0
                .contains("model switch")
        );
        app.remote_model_switch_in_flight = false;
        app.queued_messages.push("later".into());
        press_local_resume(&mut app, &rt);
        assert!(
            app.status_notice
                .as_ref()
                .unwrap()
                .0
                .contains("queued input")
        );
        app.queued_messages.clear();
        app.bind_remote_session("different");
        press_local_resume(&mut app, &rt);
        assert!(app.local_resume.is_none());
        assert!(!app.should_quit && app.restart_local_requested.is_none());
        assert_eq!(app.input, "private draft [image 1]");
        assert!(
            app.local_resume_target(
                "turn failed (409 Conflict): session already has an active turn"
            )
            .is_none()
        );
    });
}

#[cfg(unix)]
#[test]
fn local_resume_restores_the_draft_when_its_file_cannot_be_deleted() {
    use std::os::unix::fs::PermissionsExt;
    with_temp_jcode_home(|| {
        let rt = tokio::runtime::Runtime::new().unwrap();
        let _guard = rt.enter();
        let mut hosted = failed_hosted_window();
        press_local_resume(&mut hosted, &rt);
        let id = hosted.restart_local_requested.unwrap();
        let mut app = create_test_app();
        let home = crate::storage::jcode_dir().unwrap();
        let set_mode =
            |mode| std::fs::set_permissions(&home, std::fs::Permissions::from_mode(mode)).unwrap();
        set_mode(0o500);
        // Root ignores directory permissions, so the delete could not fail.
        let enforced = std::fs::write(home.join("probe"), "").is_err();
        app.restore_local_resume(&id, std::process::id());
        set_mode(0o700);
        if !enforced {
            return;
        }
        assert!(std::fs::read_dir(&home).unwrap().any(|entry| {
            let name = entry.unwrap().file_name();
            name.to_string_lossy().starts_with("local-resume-")
        }));
        assert_eq!(app.input, "private draft [image 1]");
        assert_eq!(app.pending_images[0].1, "private image");
        let notice = &app.status_notice.as_ref().unwrap().0;
        assert!(notice.contains("Switching to local execution"), "{notice}");
    });
}

#[test]
fn local_resume_checks_the_durable_request_before_hosted_disconnect() {
    with_temp_jcode_home(|| {
        let rt = tokio::runtime::Runtime::new().unwrap();
        let _guard = rt.enter();
        for prior_continuation in [false, true] {
            let mut app = failed_hosted_window();
            let id = app.session.id.clone();
            let mut other = Session::load(&id).unwrap();
            if prior_continuation {
                other.add_message_with_display_role(
                    Role::User,
                    vec![ContentBlock::Text {
                        text: crate::agent::Agent::LOCAL_RESUME_REMINDER.into(),
                        cache_control: None,
                    }],
                    Some(crate::session::StoredDisplayRole::System),
                );
                other.save().unwrap();
            } else {
                save_hosted_prompt(&mut other, "a different task");
            }
            let journal = crate::session::session_journal_path(&id).unwrap();
            let before = std::fs::read(&journal).unwrap();
            press_local_resume(&mut app, &rt);
            assert!(!app.should_quit && app.restart_local_requested.is_none());
            assert!(app.local_resume.is_none() && !app.has_queued_followups());
            assert!(app.status_notice.unwrap().0.contains("Nothing was sent"));
            assert_eq!(app.input, "private draft [image 1]");
            assert_eq!(app.pending_images[0].1, "private image");
            assert_eq!(std::fs::read(&journal).unwrap(), before);
            assert!(
                crate::serverless_client::HostedTurnKey::for_session(&id)
                    .reserve_local_resume()
                    .is_ok()
            );
        }
    });
}

#[test]
fn local_resume_mismatches_and_busy_history_never_replay() {
    with_temp_jcode_home(|| {
        let rt = tokio::runtime::Runtime::new().unwrap();
        let _guard = rt.enter();
        for (field, value) in [
            ("session_id", serde_json::json!("different")),
            ("provider_name", serde_json::json!("serverless")),
            ("provider_name", serde_json::json!("Anthropic")),
            ("provider_model", serde_json::json!("different")),
            (
                "provider_oauth_account_label",
                serde_json::json!("personal"),
            ),
            ("resolved_credential", serde_json::json!("api_key")),
            ("messages", serde_json::json!([])),
            (
                "messages",
                serde_json::json!([{"role":"user", "content":"unrelated request"}]),
            ),
            ("activity", serde_json::json!({"is_processing":true})),
        ] {
            let mut app = local_resume_client(&rt);
            let mut remote = crate::tui::backend::RemoteConnection::dummy();
            let mut history = local_resume_history(&app.session.id);
            history[field] = value;
            app.handle_server_event(
                serde_json::from_value(history.clone()).unwrap(),
                &mut remote,
            );
            rt.block_on(remote::process_remote_followups(&mut app, &mut remote));
            assert!(
                app.status_notice
                    .as_ref()
                    .is_some_and(|(s, _)| s.contains("Nothing was sent")),
                "{field}: {:?}",
                app.status_notice
            );
            app.handle_server_event(serde_json::from_value(history).unwrap(), &mut remote);
            assert!(
                !app.has_queued_followups() && app.current_message_id.is_none(),
                "{field}"
            );
            assert_eq!(app.input, "private draft [image 1]");
        }
    });
}

#[test]
fn local_resume_competing_window_blocks_on_both_sides_of_exec() {
    with_temp_jcode_home(|| {
        let rt = tokio::runtime::Runtime::new().unwrap();
        let _guard = rt.enter();
        let mut hosted = failed_hosted_window();
        let id = hosted.session.id.clone();
        let key = crate::serverless_client::HostedTurnKey::for_session(&id);
        let other = key.reserve_local_resume().unwrap();
        press_local_resume(&mut hosted, &rt);
        assert!(!hosted.should_quit);
        assert!(
            hosted
                .status_notice
                .as_ref()
                .unwrap()
                .0
                .contains("Another window")
        );
        drop(other);
        remote::handle_disconnect(&mut hosted, &mut remote::RemoteRunState::default(), None);
        remote::handle_disconnected_key(&mut hosted, KeyCode::F(2), KeyModifiers::NONE).unwrap();
        assert!(hosted.should_quit);
        let _other = key.reserve_local_resume().unwrap();
        let mut app = App::new_for_local_resume(id.clone(), std::process::id());
        assert!(
            app.status_notice
                .as_ref()
                .unwrap()
                .0
                .contains("could not reserve")
        );
        let mut remote = crate::tui::backend::RemoteConnection::dummy();
        app.handle_server_event(
            serde_json::from_value(local_resume_history(&id)).unwrap(),
            &mut remote,
        );
        rt.block_on(remote::process_remote_followups(&mut app, &mut remote));
        assert_eq!(app.input, "private draft [image 1]");
        assert!(!app.is_processing && !app.has_queued_followups());
        assert!(
            app.display_messages()
                .iter()
                .any(|m| m.content.contains("could not reserve"))
        );
    });
}

#[test]
fn local_resume_matches_credential_aliases_but_not_different_billing_routes() {
    with_temp_jcode_home(|| {
        let rt = tokio::runtime::Runtime::new().unwrap();
        let _guard = rt.enter();
        for (selected, saved, allowed) in [
            ("openai-api", "openai-api-key", true),
            ("openai-oauth", "openai-oauth@work", true),
            ("openai-oauth", "openai-api-key", false),
            ("openai-api-key", "openai-oauth@work", false),
            ("openai-oauth", "openai-oauth@", false),
        ] {
            let mut hosted = failed_hosted_window_on_route("a draft", selected);
            let mut changed = Session::load(&hosted.session.id).unwrap();
            changed.route_api_method = Some(saved.into());
            changed.save().unwrap();
            press_local_resume(&mut hosted, &rt);
            assert_eq!(hosted.should_quit, allowed, "{selected} -> {saved}");
            assert_eq!(hosted.restart_local_requested.is_some(), allowed);
        }
    });
}

#[test]
fn local_resume_expires_for_new_generation_newer_turn_or_changed_account() {
    with_temp_jcode_home(|| {
        let rt = tokio::runtime::Runtime::new().unwrap();
        let _guard = rt.enter();
        for (generation, latest) in [("hosted", 12), ("replacement", 0)] {
            let mut hosted = failed_hosted_window();
            let mut remote = crate::tui::backend::RemoteConnection::dummy();
            hosted.handle_server_event(
                crate::protocol::ServerEvent::TurnState {
                    session_id: hosted.session.id.clone(),
                    runtime_generation: generation.into(),
                    latest_turn_id: latest,
                    turn_id: None,
                },
                &mut remote,
            );
            press_local_resume(&mut hosted, &rt);
            assert!(!hosted.should_quit && hosted.local_resume.is_none());
        }
        for method in [
            "openai-oauth@personal",
            "claude-oauth@work",
            "openai-api-key",
        ] {
            let mut hosted = failed_hosted_window();
            let mut changed = Session::load(&hosted.session.id).unwrap();
            changed.route_api_method = Some(method.into());
            changed.save_prepared().unwrap();
            press_local_resume(&mut hosted, &rt);
            assert!(!hosted.should_quit && hosted.local_resume.is_none());
            assert!(hosted.status_notice.unwrap().0.contains("account changed"));
        }
        let mut app = local_resume_client(&rt);
        let mut remote = crate::tui::backend::RemoteConnection::dummy();
        app.handle_server_event(
            serde_json::from_value(local_resume_history(&app.session.id)).unwrap(),
            &mut remote,
        );
        app.remote_provider_oauth_account_label = Some("personal".into());
        rt.block_on(remote::process_remote_followups(&mut app, &mut remote));
        assert!(!app.is_processing && !app.has_queued_followups());
        assert!(
            app.status_notice
                .as_ref()
                .unwrap()
                .0
                .contains("route changed")
        );
    });
}
