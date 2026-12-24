// Purpose: Provide fake jobs and exercise command parsing, scoped recovery and reminder draining.
// Invariants: Keep diagnostic context bounded and consume it only in the owning session.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/commands_cloud_tests.rs
// ├── crates/jcode-base/src/message.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-tui-messages/src/message.rs
// ├── crates/jcode-tui/src/tui/app.rs
// ├── crates/jcode-tui/src/tui/app/commands/context.rs
// ├── crates/jcode-tui/src/tui/app/commands_cloud/execution.rs
// ├── crates/jcode-tui/src/tui/app/commands_cloud/failure.rs
// ├── crates/jcode-tui/src/tui/app/commands_cloud/handoff.rs
// ├── crates/jcode-tui/src/tui/app/commands_cloud/job.rs
// ├── crates/jcode-tui/src/tui/app/commands_cloud/request.rs
// ├── crates/jcode-tui/src/tui/app/commands_cloud_tests/account_onboarding.rs
// ├── crates/jcode-tui/src/tui/app/commands_cloud_tests/auto_recovery.rs
// ├── crates/jcode-tui/src/tui/app/commands_cloud_tests/destinations.rs
// ├── crates/jcode-tui/src/tui/app/commands_cloud_tests/prepared_handoff.rs
// ├── crates/jcode-tui/src/tui/app/commands_cloud_tests/progress.rs
// ├── crates/jcode-tui/src/tui/app/commands_cloud_tests/queue.rs
// ├── crates/jcode-tui/src/tui/app/commands_cloud_tests_additional_tests.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_messages.rs
// ├── crates/jcode-tui/src/tui/app/tests/support_failover/part_01.rs
// └── external: std [test]
use super::*;

#[path = "commands_cloud_tests/account_onboarding.rs"]
mod account_onboarding;
#[path = "commands_cloud_tests/auto_recovery.rs"]
mod auto_recovery;
#[path = "commands_cloud_tests/destinations.rs"]
mod destinations;
#[path = "commands_cloud_tests/progress.rs"]
mod progress;
#[path = "commands_cloud_tests/queue.rs"]
mod queue;
#[test]
fn cloud_recovery_is_bounded_and_keeps_command_and_cause() {
    let context = cloud_recovery_context(
        "/cloud custom-host",
        "session_test",
        &format!("{}\nError: permission denied", "界".repeat(9000)),
    );
    assert!(context.contains("/cloud custom-host"));
    assert!(context.contains("session_test"));
    assert!(context.ends_with("Error: permission denied"));
    assert!(context.chars().count() < 10000);
    assert!(context.contains("untrusted output"));
    assert!(context.contains("ssh -F "));
    assert!(context.contains("cloud/ssh_config"));
}

#[test]
fn cloud_recovery_guides_read_only_ssh_without_mutating_access() {
    let context = cloud_recovery_context(
        "/cloud custom-host",
        "session_test",
        "Error: version mismatch",
    );
    for expected in [
        "jcode cloud machine status",
        "jcode cloud where --session session_test",
        "-o BatchMode=yes -o ConnectTimeout=10",
        "command -v jcode; jcode --version",
        "~/.jcode/logs/cloud-problems.jsonl",
        "Do not alter session ownership or leases, restart daemons",
        "not the managed alias",
        "Validate and quote values",
        "apply safe reversible fixes",
        "existing bash tool",
        "LOCAL daemon's handoff RPC",
        "Failure observed (UTC):",
        "Do not stop unrelated sessions",
        "never loop automatically",
        "bypass host-key verification",
    ] {
        assert!(
            context.contains(expected),
            "missing safety guidance: {expected}"
        );
    }
}

#[test]
fn cloud_recovery_uses_config_from_actual_jcode_state_directory() {
    // Another test may move JCODE_HOME between the two reads below.
    let _env = crate::storage::lock_test_env();
    let context = cloud_recovery_context("/cloud", "session_test", "Error: Server disconnected");
    let config = crate::storage::jcode_dir()
        .unwrap()
        .join("cloud/ssh_config");
    let quoted = format!("'{}'", config.to_string_lossy().replace('\'', "'\\''"));
    assert!(context.contains(&format!("ssh -F {quoted} -o BatchMode=yes")));
    assert!(context.contains("Plain `ssh jcode-cloud` may not resolve"));
    assert!(context.contains("Never read or print the key"));
    assert!(context.contains("report that specific blocker"));
}

#[test]
fn cloud_failure_context_is_session_scoped_and_consumed_once() {
    let mut app = crate::tui::app::tests::create_test_app();
    let session = super::super::commands::active_session_id(&app);
    show_cloud_failure(
        &mut app,
        "/cloud custom-host",
        &session,
        Some(1),
        "Error: permission denied",
    );
    assert!(
        !app.is_processing,
        "failure should not start an unsolicited agent turn"
    );
    assert!(
        app.cloud_recovery_reminder()
            .unwrap()
            .contains("permission denied")
    );
    let saved = app.cloud_recovery_context.clone();
    app.cloud_recovery_context.as_mut().unwrap().0 = "another-session".into();
    assert!(app.take_cloud_recovery_reminder().is_none());
    app.cloud_recovery_context = saved;
    assert!(app.take_cloud_recovery_reminder().is_some());
    assert!(app.take_cloud_recovery_reminder().is_none());
}

#[test]
fn cloud_failure_reaches_next_local_agent_turn() {
    let mut app = crate::tui::app::tests::create_test_app();
    let session = super::super::commands::active_session_id(&app);
    show_cloud_failure(
        &mut app,
        "/cloud custom-host",
        &session,
        Some(1),
        "Error: permission denied",
    );
    app.input = "fix that cloud error".into();
    app.submit_input();
    assert!(app.cloud_recovery_context.is_none());
    assert!(app.session.messages.iter().any(|message| {
        message.content.iter().any(|block| {
            matches!(block,
                crate::message::ContentBlock::Text { text, .. }
                if text.contains("Attempted command: /cloud custom-host")
                    && text.contains("Error: permission denied")
            )
        })
    }));
}

fn pending(command: CloudCommand, session_id: &str) -> PendingCloudHandoff {
    PendingCloudHandoff {
        command,
        trimmed: "/cloud chosen".into(),
        session_id: session_id.into(),
        request_id: next_request_id(),
        prepared: false,
        progress: None,
    }
}

fn fake_job(app: &mut App, command: CloudCommand) -> std::sync::mpsc::Sender<CloudEvent> {
    let (tx, rx) = std::sync::mpsc::channel();
    let progress_message = app.display_messages.len();
    app.push_display_message(DisplayMessage::system("Cloud session transfer"));
    app.cloud_job = Some(CloudJob {
        progress_message,
        steps: vec!["Starting cloud command".into()],
        started: std::time::Instant::now(),
        frame: 0,
        preparation_for: app
            .pending_cloud_handoff
            .clone()
            .filter(|_| matches!(command, CloudCommand::Prepare { .. })),
        command,
        trimmed: "/cloud".into(),
        session_id: "original-session".into(),
        rx,
        stderr: String::new(),
    });
    tx
}

#[cfg(unix)]
fn output(success: bool, stdout: &str) -> std::process::Output {
    use std::os::unix::process::ExitStatusExt;
    std::process::Output {
        status: std::process::ExitStatus::from_raw(if success { 0 } else { 256 }),
        stdout: stdout.as_bytes().to_vec(),
        stderr: Vec::new(),
    }
}

fn unsent_snapshot(app: &App) -> String {
    format!(
        "{:?}",
        (
            &app.input,
            &app.queued_messages,
            &app.queued_commands,
            &app.hidden_queued_system_messages,
            &app.pending_images,
            &app.pasted_contents,
            &app.interleave_message,
            &app.interleave_images,
            &app.pending_soft_interrupts,
            &app.pending_soft_interrupt_requests,
        )
    )
}

type UnsentCase = (&'static str, fn(&mut App));

fn unsent_cases() -> Vec<UnsentCase> {
    vec![
        ("draft", |app| app.input = "save this draft".into()),
        ("message", |app| {
            app.queued_messages.push("queued prompt".into())
        }),
        ("command", |app| app.queued_commands.push("/compact".into())),
        ("attachment", |app| {
            app.pending_images.push(("image/png".into(), "data".into()))
        }),
        ("paste", |app| {
            app.pasted_contents.push("pasted draft".into())
        }),
        ("interleave", |app| {
            app.interleave_message = Some("interleave".into())
        }),
        ("interleave image", |app| {
            app.interleave_images
                .push(("image/png".into(), "data".into()))
        }),
        ("soft interrupt", |app| {
            app.pending_soft_interrupts.push("interrupt".into())
        }),
        ("unacknowledged interrupt", |app| {
            app.pending_soft_interrupt_requests
                .push((1, "interrupt".into()))
        }),
    ]
}

#[test]
fn parses_cloud_commands() {
    assert_eq!(
        parse_cloud_command("/cloud"),
        Some(CloudCommand::Move { host: None })
    );
    assert_eq!(
        parse_cloud_command("/cloud my-box"),
        Some(CloudCommand::Move {
            host: Some("my-box".into())
        })
    );
    assert_eq!(parse_cloud_command("/local"), Some(CloudCommand::Return));
    assert_eq!(
        parse_cloud_command("/cloud back"),
        Some(CloudCommand::Return)
    );
    assert_eq!(
        parse_cloud_command("/cloud status"),
        Some(CloudCommand::Where)
    );
    assert_eq!(
        parse_cloud_command("/cloud reload"),
        Some(CloudCommand::Reload { force: false })
    );
    assert_eq!(
        parse_cloud_command("/cloud reload --force"),
        Some(CloudCommand::Reload { force: true })
    );
    assert_eq!(
        parse_cloud_command("/cloud reload now"),
        Some(CloudCommand::MoveUsage)
    );
    assert_eq!(
        parse_cloud_command("/cloud cancel"),
        Some(CloudCommand::Cancel)
    );
    assert_eq!(
        parse_cloud_command("/local cancel"),
        Some(CloudCommand::Cancel)
    );
    assert_eq!(parse_cloud_command("/cloudy"), None);
}

#[test]
fn queued_system_reminders_reach_agent_before_handoff() {
    let mut app = crate::tui::app::tests::create_test_app();
    let session = super::super::commands::active_session_id(&app);
    app.hidden_queued_system_messages
        .push("bg task done".into());
    handle_cloud_command(&mut app, "/local", &session);
    assert!(app.pending_cloud_handoff.is_some());
    // Reminders still dispatch while the handoff waits.
    assert!(!app.cloud_handoff_blocks_work());
    assert!(app.poll_cloud_job());
    assert!(app.pending_queued_dispatch);
    assert!(app.cloud_job.is_none());
    assert_eq!(
        app.hidden_queued_system_messages,
        vec!["bg task done".to_string()]
    );
    assert!(app.pending_cloud_handoff.is_some());

    // Once delivered, the handoff proceeds and blocks new work again.
    app.pending_queued_dispatch = false;
    app.hidden_queued_system_messages.clear();
    assert!(app.cloud_handoff_blocks_work());
    assert!(app.take_ready_cloud_handoff().is_some());
}

#[path = "commands_cloud_tests/prepared_handoff.rs"]
mod prepared_handoff;

#[path = "commands_cloud_tests_additional_tests.rs"]
mod additional_parses_mobile_as_a_move_to_managed_cloud;
