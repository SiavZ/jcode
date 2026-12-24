// Purpose: Check argument classification and startup decisions.
// Invariants: parse_args is shared with the update check tests.
// Outbound module/file tree:
// src/cli/startup/tests.rs
// ├── crates/jcode-env/src/lib.rs
// ├── external: std [test]
// ├── src/cli/args.rs
// └── src/cli/startup.rs
use super::*;
use crate::cli::args::{Args, Command};

pub(super) fn parse_args(argv: &[&str]) -> Args {
    crate::cli::args::parse_args(argv.iter().copied()).unwrap()
}

/// Only a server drops the pane's agent identity at startup: a client in
/// a pane keeps it, and so does a message that merely says "serve".
#[test]
fn only_the_server_drops_the_pane_identity() {
    // Rendering --help for this Args overflows the default 2 MiB test stack.
    std::thread::Builder::new()
        .stack_size(16 << 20)
        .spawn(serve_invocations_are_told_apart)
        .unwrap()
        .join()
        .unwrap();
}

fn serve_invocations_are_told_apart() {
    let serves = |argv: &[&str]| is_serve_invocation(argv.iter().map(Into::into));
    assert!(serves(&["jcode", "serve"]));
    assert!(serves(&["jcode", "--provider", "claude", "serve"]));
    assert!(serves(&[
        "jcode",
        "--no-update",
        "serve",
        "--socket",
        "/tmp/j.sock"
    ]));
    assert!(serves(&[
        "jcode",
        "serve",
        "--temporary-server",
        "--owner-pid",
        "7"
    ]));
    assert!(!serves(&["jcode"]));
    assert!(!serves(&["jcode", "--resume", "session_fox_1"]));
    assert!(!serves(&["jcode", "run", "serve"]));
    assert!(!serves(&["jcode", "--help"]));
}

#[test]
fn private_server_runtime_bounds_spawn_and_reload_but_respects_tokio() {
    let _lock = storage::lock_test_env();
    let _threads = jcode_env::EnvVarGuard::remove("TOKIO_WORKER_THREADS");
    let _temp = jcode_env::EnvVarGuard::remove("JCODE_TEMP_SERVER");
    let _scope = jcode_env::EnvVarGuard::remove("JCODE_SERVER_SCOPE");
    let spawn = parse_args(&[
        "jcode",
        "--provider",
        "auto",
        "--model",
        "test",
        "serve",
        "--temporary-server",
        "--owner-pid",
        "42",
    ]);
    let reload = parse_args(&[
        "jcode",
        "serve",
        "--socket",
        "private.sock",
        "--temporary-server",
        "--owner-pid",
        "42",
    ]);
    let workers = runtime_worker_threads(&spawn).unwrap();
    assert!((1..=4).contains(&workers));
    assert_eq!(
        workers,
        std::thread::available_parallelism().map_or(1, |n| n.get().min(4))
    );
    assert_eq!(runtime_worker_threads(&reload), Some(workers));

    let _override = jcode_env::EnvVarGuard::set("TOKIO_WORKER_THREADS", "12");
    assert_eq!(runtime_worker_threads(&spawn), None);
}

#[test]
fn private_server_runtime_requires_a_temporary_serve_command() {
    let _lock = storage::lock_test_env();
    let _threads = jcode_env::EnvVarGuard::remove("TOKIO_WORKER_THREADS");
    let _temp = jcode_env::EnvVarGuard::remove("JCODE_TEMP_SERVER");
    let _scope = jcode_env::EnvVarGuard::remove("JCODE_SERVER_SCOPE");
    let shared = parse_args(&["jcode", "serve", "--socket", "custom.sock"]);
    assert_eq!(runtime_worker_threads(&shared), None);

    let _temporary = jcode_env::EnvVarGuard::set("JCODE_TEMP_SERVER", "1");
    assert!(runtime_worker_threads(&shared).is_some());
    for argv in [
        &["jcode", "--serverless"][..],
        &["jcode", "run", "--", "--temporary-server"],
        &["jcode", "server", "serverless-gateway"],
        &["jcode", "--ssh", "remote", "serve"],
        #[cfg(unix)]
        &["jcode", "api-bridge"],
    ] {
        assert_eq!(runtime_worker_threads(&parse_args(argv)), None, "{argv:?}");
    }
}

#[test]
fn telemetry_subcommand_skips_startup_telemetry() {
    assert!(is_telemetry_subcommand_invocation([
        "jcode",
        "telemetry",
        "disable"
    ]));
    assert!(is_telemetry_subcommand_invocation([
        "jcode",
        "--no-update",
        "telemetry",
        "disable"
    ]));
    assert!(is_telemetry_subcommand_invocation([
        "jcode",
        "--provider",
        "openai",
        "telemetry",
        "disable"
    ]));
}

#[test]
fn telemetry_prompt_does_not_skip_normal_startup_telemetry() {
    assert!(!is_telemetry_subcommand_invocation([
        "jcode",
        "run",
        "telemetry"
    ]));
}

#[test]
fn parses_mcp_tool_exposure_flags() {
    let args = parse_args(&[
        "jcode",
        "--mcp-tools",
        "deferred",
        "--mcp-tools-token-threshold",
        "4321",
        "run",
        "hello",
    ]);
    assert_eq!(args.mcp_tools.as_deref(), Some("deferred"));
    assert_eq!(args.mcp_tools_token_threshold, Some(4_321));
}

#[test]
fn remote_working_dir_validation_requires_absolute_path() {
    assert!(validate_remote_working_dir(Some("/home/agent/project")).is_ok());
    assert!(validate_remote_working_dir(Some("C:\\Users\\agent\\project")).is_ok());
    assert!(validate_remote_working_dir(None).is_ok());

    let error = validate_remote_working_dir(Some("relative/project")).unwrap_err();
    assert!(
        error
            .to_string()
            .contains("--remote-working-dir must be an absolute path")
    );
}

#[test]
fn hidden_spawn_hotkey_argument_is_global_and_preserves_canonical_text() {
    let args = parse_args(&["jcode", "--spawn-hotkey", "shift+cmd+'", "self-dev"]);
    assert_eq!(args.spawn_hotkey.as_deref(), Some("shift+cmd+'"));
    assert!(matches!(args.command, Some(Command::SelfDev { .. })));
}
