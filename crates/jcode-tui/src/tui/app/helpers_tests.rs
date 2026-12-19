// Purpose: Exercise system reminder partitioning and resume, fork and fresh-window arguments.
// Invariants: Restore environment changes and verify launcher behavior without opening a terminal.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/helpers_tests.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-base/src/terminal_launch.rs
// ├── crates/jcode-env/src/lib.rs
// ├── crates/jcode-import-core/src/lib.rs
// ├── crates/jcode-session-types/src/lib.rs
// ├── crates/jcode-terminal-launch/src/command.rs
// ├── crates/jcode-tui/src/tui/app/helpers.rs
// ├── crates/jcode-tui/src/tui/app/helpers/launch.rs
// ├── crates/jcode-tui/src/tui/app/helpers/widget_tests.rs
// ├── external: anyhow [test]
// └── external: tempfile [test]
use super::{
    build_resume_command, extract_bracketed_system_message,
    launch::{
        build_fresh_session_command, local_resume_invocation_args, resume_invocation_args,
        resumed_window_title,
    },
    partition_queued_messages,
};
use crate::terminal_launch::{detected_resume_terminal, shell_command};
use crate::tui::session_picker::ResumeTarget;

struct EnvVarGuard {
    key: &'static str,
    prev: Option<std::ffi::OsString>,
}

impl EnvVarGuard {
    fn set_value(key: &'static str, value: &str) -> Self {
        let prev = jcode_env::var_os(key);
        crate::env::set_var(key, value);
        Self { key, prev }
    }

    fn set_path(key: &'static str, value: &std::path::Path) -> Self {
        let prev = jcode_env::var_os(key);
        crate::env::set_var(key, value);
        Self { key, prev }
    }
}

impl Drop for EnvVarGuard {
    fn drop(&mut self) {
        if let Some(prev) = self.prev.take() {
            crate::env::set_var(self.key, prev);
        } else {
            crate::env::remove_var(self.key);
        }
    }
}

#[test]
fn extract_bracketed_system_message_strips_wrapper() {
    let parsed = extract_bracketed_system_message(
        "[SYSTEM: Your session was interrupted. Continue immediately.]",
    );
    assert_eq!(
        parsed.as_deref(),
        Some("Your session was interrupted. Continue immediately.")
    );
}

#[test]
fn partition_queued_messages_moves_system_messages_into_reminders() {
    let (user_messages, reminder, display_system_messages) = partition_queued_messages(
        vec![
            "[SYSTEM: Continue where you left off.]".to_string(),
            "normal user input".to_string(),
        ],
        vec!["hidden reminder".to_string()],
    );

    assert_eq!(user_messages, vec!["normal user input"]);
    assert_eq!(
        display_system_messages,
        vec!["Continue where you left off."]
    );
    assert_eq!(
        reminder.as_deref(),
        Some("hidden reminder\n\nContinue where you left off.")
    );
}

#[cfg(unix)]
#[test]
fn detected_resume_terminal_recognizes_handterm_term_program() {
    let _env_lock = crate::storage::lock_test_env();
    let _guard = EnvVarGuard::set_value("TERM_PROGRAM", "handterm");
    assert_eq!(detected_resume_terminal().as_deref(), Some("handterm"));
}

#[cfg(unix)]
#[test]
fn shell_command_quotes_single_quotes_for_handterm_exec() {
    let command = shell_command(&[
        "/tmp/jcode binary".to_string(),
        "--resume".to_string(),
        "session'quote".to_string(),
    ]);
    assert_eq!(
        command,
        "'/tmp/jcode binary' '--resume' 'session'\"'\"'quote'"
    );
}

/// #715: `spawn_in_new_terminal` was `#[cfg(not(unix))] -> Ok(false)`, so every
/// in-app spawn (`/judge`, `/fork`, `/review`, `/transfer`, crash-restore)
/// silently printed "No terminal found" on Windows while the launcher below it
/// was already Windows-capable.
///
/// A cfg'd-out stub cannot be caught by a test that only runs on the platform
/// where it is absent, so this asserts the property that actually matters and
/// is checkable everywhere: the function is compiled on every platform, and
/// the arguments it hands the launcher are platform-independent.
#[test]
fn resume_spawn_is_compiled_on_every_platform_with_platform_neutral_args() {
    // Referencing the item is the assertion: if it were cfg'd out for any
    // target, that target would fail to build this test.
    let _: fn(&std::path::Path, &str, &std::path::Path, Option<&str>) -> anyhow::Result<bool> =
        super::spawn_in_new_terminal;

    // The invocation it forwards must not vary by platform, so Windows gets
    // exactly what macOS/Linux get.
    let args = resume_invocation_args("ses_715", None);
    assert!(
        args.iter().any(|a| a == "--resume"),
        "resume invocation lost its --resume flag: {args:?}"
    );
    assert!(
        args.iter().any(|a| a == "ses_715"),
        "resume invocation lost the session id: {args:?}"
    );
    assert!(
        args.iter().all(|a| !a.contains('\\')),
        "resume args must not embed platform-specific separators: {args:?}"
    );
}

/// #715, the behavioral half. The compile-time guard above proves
/// `spawn_in_new_terminal` exists on every target; this proves the invocation
/// it builds actually reaches a launcher and gets spawned.
///
/// Drives `spawn_command_in_new_terminal_with`, the injectable seam the real
/// path bottoms out in, and records what the spawner was handed. Using the
/// injected closure rather than the configured spawn hook keeps this
/// deterministic: the hook is read through the process-wide cached config, so a
/// hook-based test passes or fails depending on whether config was already
/// loaded by an earlier test in the same binary.
#[test]
fn resume_invocation_reaches_the_launcher_and_reports_success() {
    let args = resume_invocation_args("ses_715_behavioral", None);
    let command = crate::terminal_launch::TerminalCommand::new(
        std::path::Path::new("/usr/bin/true"),
        args.clone(),
    )
    .title(resumed_window_title("ses_715_behavioral"));

    let mut spawned: Vec<String> = Vec::new();
    let result = crate::terminal_launch::spawn_command_in_new_terminal_with(
        &command,
        std::path::Path::new("/tmp"),
        |cmd| {
            spawned.push(cmd.get_program().to_string_lossy().into_owned());
            for arg in cmd.get_args() {
                spawned.push(arg.to_string_lossy().into_owned());
            }
            Ok(())
        },
    );

    assert!(
        matches!(result, Ok(true)),
        "launcher reported no terminal for the resume invocation: {result:?}"
    );
    let joined = spawned.join(" ");
    assert!(
        joined.contains("--resume") && joined.contains("ses_715_behavioral"),
        "launcher never received the resume invocation, got: {joined:?}"
    );
}

#[test]
fn resume_invocation_args_includes_socket_when_present() {
    let args = local_resume_invocation_args("ses_123", Some("/tmp/jcode-test.sock"), true);
    assert_eq!(
        args,
        vec![
            "--fresh-spawn".to_string(),
            "--resume".to_string(),
            "ses_123".to_string(),
            "--socket".to_string(),
            "/tmp/jcode-test.sock".to_string()
        ]
    );
}

#[test]
fn resume_invocation_args_omits_blank_socket() {
    let args = local_resume_invocation_args("ses_123", Some("   "), true);
    assert_eq!(
        args,
        vec![
            "--fresh-spawn".to_string(),
            "--resume".to_string(),
            "ses_123".to_string(),
            "--serverless".to_string()
        ]
    );
}

#[test]
fn fork_of_local_session_stays_local() {
    for socket in [None, Some("/tmp/jcode-test.sock")] {
        let args = local_resume_invocation_args("ses_local", socket, false);
        assert!(args.iter().any(|a| a == "--no-serverless"), "{args:?}");
        assert!(!args.iter().any(|a| a == "--serverless"), "{args:?}");
    }
}

/// Pin JCODE_HOME to a tempdir containing a `builds/current/jcode` binary so
/// `launch_client_executable()` resolves deterministically, independent of
/// whether the developer machine has a published local build channel and of
/// other tests mutating JCODE_HOME in parallel. Returns the guards that keep
/// the environment pinned for the duration of the test. Tuple fields drop
/// first to last, so the lock must come last: JCODE_HOME is restored while it
/// is still held, never inside another test's scoped home.
fn pinned_resume_test_home() -> (
    EnvVarGuard,
    tempfile::TempDir,
    std::sync::MutexGuard<'static, ()>,
) {
    let env_lock = crate::storage::lock_test_env();
    let temp = tempfile::tempdir().expect("tempdir");
    let current = temp.path().join("builds").join("current");
    std::fs::create_dir_all(&current).expect("create builds/current");
    std::fs::write(current.join("jcode"), b"#!/bin/sh\n").expect("write fake jcode binary");
    let home = EnvVarGuard::set_path("JCODE_HOME", temp.path());
    (home, temp, env_lock)
}

#[test]
fn build_resume_command_uses_imported_jcode_session_for_claude_code() {
    let _pinned = pinned_resume_test_home();
    let _runtime = EnvVarGuard::set_value("JCODE_SERVERLESS_RUNTIME", "");
    let (program, args, title) = build_resume_command(
        &ResumeTarget::ClaudeCodeSession {
            session_id: "claude-session-123".to_string(),
            session_path: "/tmp/claude-session-123.jsonl".to_string(),
        },
        None,
    );

    assert_eq!(
        program.file_name().and_then(|name| name.to_str()),
        Some("jcode")
    );
    assert_eq!(
        args,
        vec![
            "--fresh-spawn".to_string(),
            "--resume".to_string(),
            crate::import::imported_claude_code_session_id("claude-session-123"),
            "--no-serverless".to_string()
        ]
    );
    assert!(title.contains("Claude Code"));
    assert!(title.contains("claude-s"));
}

#[test]
fn build_resume_command_uses_imported_jcode_session_for_codex() {
    let _pinned = pinned_resume_test_home();
    let _runtime = EnvVarGuard::set_value("JCODE_SERVERLESS_RUNTIME", "1");
    let (program, args, title) = build_resume_command(
        &ResumeTarget::CodexSession {
            session_id: "codex-session-123".to_string(),
            session_path: "/tmp/codex-session-123.jsonl".to_string(),
        },
        None,
    );

    assert_eq!(
        program.file_name().and_then(|name| name.to_str()),
        Some("jcode")
    );
    assert_eq!(
        args,
        vec![
            "--fresh-spawn".to_string(),
            "--resume".to_string(),
            crate::import::imported_codex_session_id("codex-session-123"),
            "--serverless".to_string()
        ]
    );
    assert!(title.contains("Codex"));
}

#[test]
fn fresh_session_command_includes_fresh_spawn_and_socket() {
    let command = build_fresh_session_command(Some("/tmp/test.sock"));
    assert!(command.fresh_spawn, "must hand off as a fresh spawn");
    assert_eq!(command.kind.as_deref(), Some("new-terminal"));
    assert_eq!(command.title.as_deref(), Some("jcode · new session"));
    assert_eq!(
        command.args,
        vec![
            "--fresh-spawn".to_string(),
            "--socket".to_string(),
            "/tmp/test.sock".to_string(),
        ]
    );
}

#[test]
fn fresh_session_command_omits_blank_socket() {
    let command = build_fresh_session_command(Some("   "));
    assert_eq!(command.args, vec!["--fresh-spawn".to_string()]);
    let command = build_fresh_session_command(None);
    assert_eq!(command.args, vec!["--fresh-spawn".to_string()]);
}

#[path = "helpers/widget_tests.rs"]
mod widget_tests;
