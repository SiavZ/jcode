// Purpose: Test /mobile and /cloud destination parsing, group selection, previews and repository replacement flows.
// Invariants: Usage errors and previews never queue, spawn, quit or hand off, and replacement keeps drafts and the session local.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/commands_cloud_tests/destinations.rs
// ├── crates/jcode-base/src/message.rs
// ├── crates/jcode-env/src/lib.rs
// ├── crates/jcode-tui/src/tui/app/commands/context.rs
// ├── crates/jcode-tui/src/tui/app/commands_cloud.rs
// ├── crates/jcode-tui/src/tui/app/commands_cloud/handoff.rs
// ├── crates/jcode-tui/src/tui/app/commands_cloud/job.rs
// ├── crates/jcode-tui/src/tui/app/commands_cloud/request.rs
// ├── crates/jcode-tui/src/tui/app/commands_cloud_completion.rs
// ├── crates/jcode-tui/src/tui/app/commands_cloud_tests.rs
// ├── crates/jcode-tui/src/tui/app/input/submission.rs
// ├── crates/jcode-tui/src/tui/app/input_help.rs
// ├── crates/jcode-tui/src/tui/app/runtime_types.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_input_helpers.rs
// ├── crates/jcode-tui/src/tui/app/tests/support_failover/part_01.rs
// ├── external: serde_json [test]
// └── external: std [test]
use super::*;

#[test]
fn mobile_does_not_match_command_prefixes() {
    for input in ["/mobilex", "/mobilex cancel", "/mobile-cancel"] {
        assert_eq!(parse_cloud_command(input), None, "{input}");
    }
}

#[test]
fn mobile_is_registered_once_and_visible_in_command_help() {
    let app = crate::tui::app::tests::create_test_app();
    for topic in ["mobile", "/mobile", " MOBILE "] {
        let detailed = app
            .command_help(topic)
            .expect("mobile detailed help should exist");
        assert!(detailed.contains("/mobile cancel"));
        assert!(detailed.contains("push notification"));
    }
    assert_eq!(
        crate::tui::app::registered_command_names()
            .filter(|name| *name == "/mobile")
            .count(),
        1
    );
    let (_, help) = crate::tui::app::registered_command_entries()
        .find(|(name, _)| *name == "/mobile")
        .expect("/mobile should be discoverable in command help");
    assert!(!help.is_empty());
    assert!(!crate::tui::app::registered_command_names().any(|name| name == "/mobilex"));
}

#[test]
#[cfg(unix)]
fn mobile_push_feedback_is_visible_without_failing_cloud_status() {
    for result in [
        Ok("Mobile notification sent".to_string()),
        Err("No mobile devices registered".to_string()),
    ] {
        let mut app = crate::tui::app::tests::create_test_app();
        let tx = fake_job(&mut app, CloudCommand::Where);
        app.cloud_job.as_mut().unwrap().trimmed = "/mobile".into();
        let expected = result
            .as_ref()
            .map(String::as_str)
            .unwrap_or_else(|error| error.as_str())
            .to_string();
        tx.send(CloudEvent::MobilePushResult(result)).unwrap();
        tx.send(CloudEvent::Done(Ok(output(true, "session is on cloud"))))
            .unwrap();
        assert!(app.poll_cloud_job());
        assert!(app.cloud_job.is_none());
        assert!(
            app.display_messages
                .iter()
                .any(|message| message.content.contains(&expected))
        );
        assert!(!app.should_quit);
        assert!(app.cloud_handoff_requested.is_none());
    }
}

#[test]
fn parses_explicit_group_selection_without_treating_flags_as_hosts() {
    assert_eq!(
        parse_cloud_command("/cloud box --include-session one --include-session two --dry-run"),
        Some(CloudCommand::MoveSelected {
            host: Some("box".into()),
            include_sessions: vec!["one".into(), "two".into()],
            session_only: false,
            dry_run: true,
        })
    );
    assert_eq!(
        parse_cloud_command("/cloud --session-only --host box"),
        Some(CloudCommand::MoveSelected {
            host: Some("box".into()),
            include_sessions: vec![],
            session_only: true,
            dry_run: false,
        })
    );
    for input in [
        "/cloud --include-session",
        "/cloud --host",
        "/cloud --unknown",
        "/cloud --session-only --include-session one",
        "/cloud --include-session one --include-session one",
        "/cloud box extra",
    ] {
        assert_eq!(
            parse_cloud_command(input),
            Some(CloudCommand::MoveUsage),
            "{input}"
        );
    }
}

#[test]
fn invalid_move_options_do_not_queue_or_spawn() {
    let mut app = crate::tui::app::tests::create_test_app();
    assert!(handle_cloud_command(&mut app, "/cloud --unknown", "source"));
    assert!(app.cloud_job.is_none());
    assert!(app.pending_cloud_handoff.is_none());
    assert!(
        app.display_messages
            .last()
            .unwrap()
            .content
            .contains("--include-session")
    );
}

#[cfg(unix)]
#[test]
fn preparation_preserves_explicit_group_selection() {
    let mut app = crate::tui::app::tests::create_test_app();
    let selection = CloudCommand::MoveSelected {
        host: None,
        include_sessions: vec!["other".into()],
        session_only: false,
        dry_run: true,
    };
    app.pending_cloud_handoff = Some(pending(selection, "original-session"));
    let _tx = fake_job(&mut app, CloudCommand::Prepare { host: None });
    let job = app.cloud_job.take().unwrap();
    finish_cloud_command(&mut app, job, output(true, r#"{"host":"prepared-host"}"#));
    assert_eq!(
        app.pending_cloud_handoff.as_ref().unwrap().command,
        CloudCommand::MoveSelected {
            host: Some("prepared-host".into()),
            include_sessions: vec!["other".into()],
            session_only: false,
            dry_run: true
        }
    );
    assert!(app.pending_cloud_handoff.as_ref().unwrap().prepared);
}

#[cfg(unix)]
#[test]
fn group_preview_does_not_handoff_or_quit() {
    let mut app = crate::tui::app::tests::create_test_app();
    let _tx = fake_job(
        &mut app,
        CloudCommand::MoveSelected {
            host: None,
            include_sessions: vec!["other".into()],
            session_only: false,
            dry_run: true,
        },
    );
    let job = app.cloud_job.take().unwrap();
    finish_cloud_command(
        &mut app,
        job,
        output(true, r#"{"host":"box","dry_run":true}"#),
    );
    assert!(!app.should_quit);
    assert!(app.cloud_handoff_requested.is_none());
    assert!(
        app.display_messages
            .last()
            .unwrap()
            .content
            .contains("No session ownership moved")
    );
}

#[cfg(unix)]
#[test]
fn group_completion_attaches_coordinator_and_reports_limits() {
    let mut app = crate::tui::app::tests::create_test_app();
    let _tx = fake_job(&mut app, CloudCommand::Move { host: None });
    let job = app.cloud_job.take().unwrap();
    finish_cloud_command(
        &mut app,
        job,
        output(
            true,
            r#"{"host":"box","session_id":"coordinator","members":["coordinator","worker"],"excluded_session_ids":["other"]}"#,
        ),
    );
    assert!(matches!(app.cloud_handoff_requested,
        Some(CloudHandoff::Remote { ref session_id, .. }) if session_id == "coordinator"));
    let text = &app.display_messages.last().unwrap().content;
    assert!(text.contains("Group return is not yet supported"));
    assert!(text.contains("Staying local: other"));
    assert!(!text.contains("Use /local to bring it back"));
}

#[test]
fn replacement_requires_explicit_flags_and_never_parses_as_a_host() {
    for text in [
        "/cloud replace",
        "/cloud replace --force",
        "/cloud replace --host",
        "/cloud replace --yes --host --dry-run",
        "/cloud replace --yes extra",
    ] {
        assert_eq!(
            parse_cloud_command(text),
            Some(CloudCommand::ReplaceUsage),
            "{text}"
        );
    }
    assert_eq!(
        parse_cloud_command("/cloud replace --dry-run --host box"),
        Some(CloudCommand::Replace {
            host: Some("box".into()),
            yes: false,
            dry_run: true,
        })
    );
    assert_eq!(
        parse_cloud_command("/cloud replace --yes"),
        Some(CloudCommand::Replace {
            host: None,
            yes: true,
            dry_run: false,
        })
    );
}

#[test]
fn replacement_usage_does_not_start_or_queue_work() {
    let mut app = crate::tui::app::tests::create_test_app();
    let session = crate::tui::app::commands::active_session_id(&app);
    assert!(handle_cloud_command(&mut app, "/cloud replace", &session));
    assert!(app.cloud_job.is_none());
    assert!(app.pending_cloud_handoff.is_none());
    assert!(
        app.display_messages
            .last()
            .unwrap()
            .content
            .contains("--dry-run")
    );
}

#[test]
fn replacement_waits_for_idle_and_preserves_drafts() {
    let mut app = crate::tui::app::tests::create_test_app();
    let session = crate::tui::app::commands::active_session_id(&app);
    app.is_processing = true;
    app.input = "keep my draft".into();
    app.queued_messages.push("keep queued prompt".into());
    handle_cloud_command(&mut app, "/cloud replace --yes", &session);
    assert!(app.pending_cloud_handoff.is_some());
    assert!(app.take_ready_cloud_handoff().is_none());
    app.is_processing = false;
    assert!(matches!(
        app.take_ready_cloud_handoff().unwrap().command,
        CloudCommand::Replace { .. }
    ));
    assert_eq!(app.input, "keep my draft");
    assert_eq!(app.queued_messages, ["keep queued prompt"]);
    assert!(!app.should_quit);
    assert!(app.cloud_handoff_requested.is_none());
}

#[test]
fn replacement_child_uses_local_directory_without_session_transfer_flags() {
    let mut cmd = jcode_env::command("jcode");
    configure_replacement(
        &mut cmd,
        Some("box"),
        true,
        false,
        std::path::Path::new("/project with spaces"),
    );
    assert_eq!(
        cmd.get_current_dir().unwrap(),
        std::path::Path::new("/project with spaces")
    );
    let args: Vec<_> = cmd.get_args().map(|arg| arg.to_str().unwrap()).collect();
    assert_eq!(args, ["replace", "--json", "--yes", "--host", "box"]);
}

#[test]
#[cfg(unix)]
fn replacement_completion_stays_local_and_shows_backup() {
    for dry_run in [false, true] {
        let mut app = crate::tui::app::tests::create_test_app();
        let command = CloudCommand::Replace {
            host: Some("box".into()),
            yes: !dry_run,
            dry_run,
        };
        let tx = fake_job(&mut app, command);
        let response = serde_json::json!({"repo_root":"/project", "backup_path":"/project.backup", "dry_run":dry_run});
        tx.send(CloudEvent::Done(Ok(output(true, &response.to_string()))))
            .unwrap();
        assert!(app.poll_cloud_job());
        assert!(!app.should_quit);
        assert!(app.cloud_handoff_requested.is_none());
        assert_eq!(app.cloud_recovery_context.is_some(), !dry_run);
        if let Some((session, reminder)) = &app.cloud_recovery_context {
            assert_eq!(session, "original-session");
            assert!(reminder.contains("box"));
            assert!(reminder.contains("environment"));
        }
        let text = &app.display_messages.last().unwrap().content;
        assert!(
            text.contains(if dry_run {
                "--yes --host box"
            } else {
                "/project.backup"
            }),
            "{text}"
        );
    }
}

#[test]
#[cfg(unix)]
fn replacement_notice_reaches_next_local_turn_once() {
    let mut app = crate::tui::app::tests::create_test_app();
    let session = crate::tui::app::commands::active_session_id(&app);
    let tx = fake_job(
        &mut app,
        CloudCommand::Replace {
            host: Some("box".into()),
            yes: true,
            dry_run: false,
        },
    );
    app.cloud_job.as_mut().unwrap().session_id = session;
    tx.send(CloudEvent::Done(Ok(output(
        true,
        r#"{"repo_root":"/project","backup_path":null,"dry_run":false,"host":"box"}"#,
    ))))
    .unwrap();
    app.poll_cloud_job();
    let reminder = app.cloud_recovery_reminder().unwrap();
    assert!(
        !app.is_processing,
        "replacement does not start an unsolicited turn"
    );
    app.input = "continue configuring cloud".into();
    app.submit_input();
    assert!(app.cloud_recovery_context.is_none());
    assert!(app.session.messages.iter().any(|message| {
        message.content.iter().any(|block| {
            matches!(block, crate::message::ContentBlock::Text { text, .. } if text.contains(&reminder))
        })
    }));
    assert!(app.take_cloud_recovery_reminder().is_none());
}

#[test]
#[cfg(unix)]
fn replacement_invalid_response_cannot_claim_success() {
    let mut app = crate::tui::app::tests::create_test_app();
    let tx = fake_job(
        &mut app,
        CloudCommand::Replace {
            host: None,
            yes: true,
            dry_run: false,
        },
    );
    tx.send(CloudEvent::Done(Ok(output(true, "{}")))).unwrap();
    app.poll_cloud_job();
    assert!(
        app.display_messages
            .last()
            .unwrap()
            .content
            .contains("invalid response")
    );
    assert!(!app.should_quit);
    assert!(app.cloud_handoff_requested.is_none());
}

#[test]
fn replacement_is_discoverable_in_slash_suggestions() {
    let mut app = crate::tui::app::tests::create_test_app();
    app.input = "/cloud ".into();
    let suggestions = app.get_suggestions_for("/cloud ");
    assert!(
        suggestions
            .iter()
            .any(|(name, _)| name == "/cloud replace --dry-run")
    );
    for input in [
        "/cloud ",
        "/cloud replace",
        "/cloud replace ",
        "/cloud replace --",
    ] {
        assert!(
            !app.get_suggestions_for(input)
                .iter()
                .any(|(name, _)| name.ends_with("--yes"))
        );
    }
}
