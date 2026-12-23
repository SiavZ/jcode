// Purpose: Check global flags and load the per-command argument tests.
// Invariants: Full CLI parsing runs on a thread with an enlarged stack.
// Outbound module/file tree:
// src/cli/args/tests.rs
// ├── external: clap [test]
// ├── external: std [test]
// ├── src/cli/args.rs
// ├── src/cli/args/run_tests.rs
// ├── src/cli/args/startup_cases_1_tests.rs
// ├── src/cli/args/tests/account_pins.rs
// ├── src/cli/args/tests/builds_and_updates.rs
// ├── src/cli/args/tests/cloud_and_session.rs
// ├── src/cli/args/tests/login.rs
// ├── src/cli/args/tests/login_providers.rs
// ├── src/cli/args/tests/menubar.rs
// ├── src/cli/args/tests/reports_and_providers.rs
// ├── src/cli/args/tests/server.rs
// ├── src/cli/args/tests_additional_tests.rs
// └── src/cli/provider_init.rs
use super::*;
use crate::cli::provider_init::ProviderChoice;

fn on_cli_parser_stack(check: fn()) {
    std::thread::Builder::new()
        .stack_size(16 * 1024 * 1024)
        .spawn(check)
        .unwrap()
        .join()
        .unwrap();
}

mod account_pins;
mod builds_and_updates;
mod cloud_and_session;
mod login;
mod login_providers;
#[path = "tests/menubar.rs"]
mod menubar;
mod reports_and_providers;
mod server;

#[test]
fn jarvis_is_explicitly_opt_in_and_supports_resume() {
    assert!(!parse_args(["jcode"]).unwrap().jarvis);
    let args = parse_args(["jcode", "--jarvis", "--resume", "voice-session"]).unwrap();
    assert!(args.jarvis);
    assert_eq!(args.resume.as_deref(), Some("voice-session"));
    assert!(!args.jarvis_session_only);
    let restored = parse_args([
        "jcode",
        "self-dev",
        "--resume",
        "voice-session",
        "--jarvis",
        "--jarvis-session-only",
    ])
    .unwrap();
    assert!(restored.jarvis_session_only && restored.jarvis);
    assert!(parse_args(["jcode", "--jarvis-session-only"]).is_err());
}

#[test]
fn continuous_jarvis_and_screen_feed_are_separate_opt_ins() {
    let ordinary = parse_args(["jcode"]).unwrap();
    assert!(!ordinary.jarvis_always_on && !ordinary.jarvis_screen);
    let voice = parse_args(["jcode", "--jarvis-always-on"]).unwrap();
    assert!(voice.jarvis_always_on && !voice.jarvis_screen);
    let both = parse_args(["jcode", "--jarvis-always-on", "--jarvis-screen"]).unwrap();
    assert!(both.jarvis_always_on && both.jarvis_screen);
}

/// Run `f` on a 16 MB thread. Unoptimized, clap's derived parser and help
/// renderer for the full CLI need more than the default 2 MB test-thread stack.
pub(crate) fn on_large_stack<R: Send + 'static>(f: impl FnOnce() -> R + Send + 'static) -> R {
    std::thread::Builder::new()
        .name("large-stack-cli".to_string())
        .stack_size(16 * 1024 * 1024)
        .spawn(f)
        .expect("spawn large-stack-cli thread")
        .join()
        .unwrap_or_else(|panic| std::panic::resume_unwind(panic))
}

/// `Args::try_parse_from` on a large stack; see [`on_large_stack`].
pub(crate) fn parse_args<I, T>(argv: I) -> Result<Args, clap::Error>
where
    I: IntoIterator<Item = T>,
    T: Into<std::ffi::OsString>,
{
    let owned: Vec<std::ffi::OsString> = argv.into_iter().map(Into::into).collect();
    on_large_stack(move || Args::try_parse_from(owned))
}

#[test]
fn quiet_global_flag_parses() {
    let args = parse_args(["jcode", "--quiet", "model", "list"]).unwrap();
    assert!(args.quiet);
}

#[path = "run_tests.rs"]
mod run_tests;

#[test]
fn agent_profile_name_is_forwarded_as_a_name() {
    let args = parse_args(["jcode", "--agent", "reviewer"]).unwrap();
    assert_eq!(args.agent_profile_name.as_deref(), Some("reviewer"));
}

#[test]
fn agent_profile_conflicts_with_resume() {
    assert!(parse_args(["jcode", "--agent", "reviewer", "--resume", "session"]).is_err());
    assert!(parse_args(["jcode", "--agent", "reviewer", "--resume"]).is_err());
}

#[test]
fn agent_profile_is_supported_for_remote_creation() {
    let args = parse_args(["jcode", "--ssh", "host", "--agent", "reviewer"]).unwrap();
    assert_eq!(args.agent_profile_name.as_deref(), Some("reviewer"));
}

#[path = "tests_additional_tests.rs"]
mod additional_cloud_lifecycle_commands_parse_their_contracts;

#[path = "startup_cases_1_tests.rs"]
mod startup_cases_1;
