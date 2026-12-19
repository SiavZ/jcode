// Purpose: Test cloud checklist rendering, spinner advance, failure formatting and that every completion failure shows a reason.
// Invariants: Completed steps keep their check marks, only the active step animates, and failures never quit or hand off the session.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/commands_cloud_tests/progress.rs
// ├── crates/jcode-base/src/config.rs
// ├── crates/jcode-tui-messages/src/message.rs
// ├── crates/jcode-tui/src/tui/app/commands_cloud.rs
// ├── crates/jcode-tui/src/tui/app/commands_cloud/failure.rs
// ├── crates/jcode-tui/src/tui/app/commands_cloud/job.rs
// ├── crates/jcode-tui/src/tui/app/commands_cloud/progress.rs
// ├── crates/jcode-tui/src/tui/app/commands_cloud_tests.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_messages.rs
// ├── crates/jcode-tui/src/tui/app/tests/support_failover/part_01.rs
// ├── crates/jcode-tui/src/tui/ui.rs
// └── external: std [test]
use super::*;

#[cfg(unix)]
#[test]
fn polling_keeps_all_steps_and_stops_spinner_on_failure() {
    use std::os::unix::process::ExitStatusExt;
    let mut app = crate::tui::app::tests::create_test_app();
    let index = app.display_messages.len();
    app.push_display_message(DisplayMessage::system("Cloud session transfer"));
    let (tx, rx) = std::sync::mpsc::channel();
    app.cloud_job = Some(CloudJob {
        progress_message: index,
        steps: vec!["Starting cloud command".into()],
        started: std::time::Instant::now(),
        frame: 0,
        command: CloudCommand::Move { host: None },
        trimmed: "/cloud".into(),
        session_id: "test".into(),
        rx,
        stderr: String::new(),
        preparation_for: None,
    });
    tx.send(CloudEvent::Progress("Checking host".into()))
        .unwrap();
    tx.send(CloudEvent::Progress("Uploading session".into()))
        .unwrap();
    assert!(app.poll_cloud_job());
    let content = &app.display_messages[index].content;
    assert!(content.contains("✓ 1. Checking host"));
    assert!(content.contains("2. Uploading session"));
    let before = content.clone();
    app.cloud_job.as_mut().unwrap().started =
        std::time::Instant::now() - std::time::Duration::from_millis(250);
    assert!(app.poll_cloud_job());
    let after = &app.display_messages[index].content;
    assert_ne!(
        &before, after,
        "active spinner must advance without new events"
    );
    assert!(after.contains("✓ 1. Checking host"));
    tx.send(CloudEvent::Stderr("Error: test failure".into()))
        .unwrap();
    tx.send(CloudEvent::Done(Ok(std::process::Output {
        status: std::process::ExitStatus::from_raw(256),
        stdout: Vec::new(),
        stderr: Vec::new(),
    })))
    .unwrap();
    assert!(app.poll_cloud_job());
    assert!(app.cloud_job.is_none());
    assert!(
        app.display_messages[index]
            .content
            .contains("✗ 2. Uploading session")
    );
    assert!(!app.poll_cloud_job());
}

#[test]
fn cloud_markdown_keeps_steps_and_diagnostics_on_separate_rows() {
    let steps = vec!["Preparing host".into(), "Uploading session".into()];
    let content = render_cloud_steps(&steps, 0, None);
    let ordinary = crate::tui::ui::render_system_message(
        &DisplayMessage::system(content.clone()),
        80,
        crate::config::DiffDisplayMode::Off,
    );
    assert_eq!(
        ordinary.len(),
        1,
        "ordinary notices are intentionally compact"
    );
    let message = DisplayMessage::system(content).with_title("Cloud transfer");
    let rendered =
        crate::tui::ui::render_system_message(&message, 80, crate::config::DiffDisplayMode::Off);
    let rows: Vec<String> = rendered
        .iter()
        .map(|line| {
            line.spans
                .iter()
                .map(|span| span.content.as_ref())
                .collect()
        })
        .collect();
    let completed = rows
        .iter()
        .position(|row| row.contains("✓ 1. Preparing host"))
        .unwrap();
    let active = rows
        .iter()
        .position(|row| row.contains("⠋ 2. Uploading session"))
        .unwrap();
    assert!(
        completed < active,
        "each step must occupy its own rendered row: {rows:?}"
    );
    assert!(!rows[completed].contains("Uploading"));
    println!(
        "Cloud layout comparison: ordinary notice={} row; cloud report={} rows\n{}",
        ordinary.len(),
        rows.len(),
        rows.join("\n"),
    );

    let error = format_cloud_failure(
        "/cloud",
        "Error: remote failed\n\nCaused by:\n    No OpenAI account with label 'work' found",
    );
    // Error rows render one logical line per row (see
    // test_prepare_messages_keeps_multiline_error_rows), so the message
    // itself must keep each diagnostic on its own line.
    let rows: Vec<&str> = error.lines().collect();
    let error_row = rows
        .iter()
        .position(|row| row.contains("Error: remote failed"))
        .unwrap();
    let cause_row = rows
        .iter()
        .position(|row| row.contains("Caused by:"))
        .unwrap();
    let account_row = rows
        .iter()
        .position(|row| row.contains("No OpenAI account"))
        .unwrap();
    assert!(
        error_row < cause_row && cause_row < account_row,
        "diagnostic lines must not collapse: {rows:?}"
    );
}

#[test]
fn cloud_transcript_preserves_steps_and_animates_only_active_step() {
    let steps = vec!["Preparing host".into(), "Uploading session".into()];
    let first = render_cloud_steps(&steps, 0, None);
    let next = render_cloud_steps(&steps, 1, None);
    assert!(first.contains("✓ 1. Preparing host"));
    assert!(first.contains("⠋ 2. Uploading session"));
    assert!(next.contains("⠙ 2. Uploading session"));
    assert!(render_cloud_steps(&steps, 0, Some(true)).contains("✓ 2. Uploading session"));
    let failed = render_cloud_steps(&steps, 0, Some(false));
    assert!(failed.contains("✓ 1. Preparing host"));
    assert!(failed.contains("✗ 2. Uploading session"));
}

#[test]
fn cloud_failure_strips_only_known_boilerplate() {
    let message = format_cloud_failure(
        "/cloud",
        concat!(
            "[cloud prepare] checking host\n",
            "** WARNING: connection is not using a post-quantum key exchange algorithm.\n",
            "** This session may be vulnerable to \"store now, decrypt later\" attacks.\n",
            "** The server may need to be upgraded. See https://openssh.com/pq.html\n",
            "Error: remote failed\n\nCaused by:\n    Permission denied (publickey).\n",
            "WARNING: host key changed\n",
        ),
    );
    assert!(!message.contains("[cloud"));
    assert!(!message.contains("post-quantum"));
    assert!(!message.contains("store now"));
    assert!(!message.contains("openssh.com"));
    assert!(message.contains("\n\nError: remote failed\n\nCaused by:\n    Permission denied (publickey).\nWARNING: host key changed"));
    assert!(!message.contains("```"));
    assert!(!message.contains("Sign in"));
}

#[test]
fn cloud_failure_explains_missing_saved_account() {
    for error in [
        "Saved account 'work' no longer exists. Select an account with /model.",
        "No account with label 'work' found",
        "No OpenAI account with label 'work' found",
    ] {
        let message = format_cloud_failure("/cloud", error);
        assert!(message.contains(error));
        assert!(message.contains("missing on the cloud host"));
        assert!(message.contains("use /model locally"));
        assert!(message.contains("credentials are not copied"));
    }
}

#[test]
fn cloud_failure_handles_empty_details_and_nested_fences() {
    let message = format_cloud_failure("/local", "[cloud export] exporting\n");
    assert!(message.starts_with("/local failed."));
    assert!(message.contains("No error details were returned"));
    assert!(!message.contains("```"));
    let message = format_cloud_failure("/cloud", "Error:\r\n```shell\r\nfailed\r\n```\r\n");
    assert!(message.ends_with("\n\nError:\n```shell\nfailed\n```"));
    assert!(!message.contains('\r'));
}

#[cfg(unix)]
#[test]
fn every_cloud_completion_failure_shows_a_reason() {
    for command in [
        CloudCommand::Move { host: None },
        CloudCommand::Return,
        CloudCommand::Where,
        CloudCommand::Prepare { host: None },
    ] {
        for source in ["stream", "stderr", "stdout", "empty", "wait", "invalid"] {
            let mut app = crate::tui::app::tests::create_test_app();
            app.is_processing = true;
            if matches!(command, CloudCommand::Prepare { .. }) {
                app.pending_cloud_handoff = Some(pending(
                    CloudCommand::Move { host: None },
                    "original-session",
                ));
            }
            if source == "invalid" && matches!(command, CloudCommand::Where) {
                continue;
            }
            let tx = fake_job(&mut app, command.clone());
            let cause = "cloud checkout contains unreturned work; refusing to overwrite";
            let mut result = output(
                source == "invalid",
                if source == "stdout" { cause } else { "" },
            );
            if source == "stream" {
                tx.send(CloudEvent::Stderr(format!(
                    "Error: remote failed\nError: {cause}"
                )))
                .unwrap();
            } else if source == "stderr" {
                result.stderr = cause.as_bytes().to_vec();
            }
            tx.send(CloudEvent::Done(if source == "wait" {
                Err("could not wait for child".into())
            } else {
                Ok(result)
            }))
            .unwrap();
            assert!(app.poll_cloud_job());
            let message = &app.display_messages.last().unwrap().content;
            let notice = &app.status_notice.as_ref().expect("failure notice").0;
            let expected = match source {
                "empty" => "without error details",
                "invalid" => "invalid response",
                "wait" => "could not wait for child",
                _ => cause,
            };
            assert!(
                message.lines().next().unwrap().contains(expected),
                "{source}: {message}"
            );
            assert!(notice.contains(expected), "{source}: {notice}");
            assert!(!app.should_quit);
            assert!(app.cloud_handoff_requested.is_none());
            assert!(app.pending_cloud_handoff.is_none());
        }
    }
}
