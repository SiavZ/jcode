// Purpose: Check environment parsing, auth doctor focus and bootstrap detection, and load the launch tests.
// Invariants: Environment changes hold the shared test lock and are restored.
// Outbound module/file tree:
// src/cli/dispatch_tests.rs
// ├── crates/jcode-base/src/env.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-env/src/lib.rs
// ├── external: std [test]
// ├── external: tempfile [test]
// ├── src/cli/dispatch.rs
// ├── src/cli/dispatch/tests/model_selection.rs
// ├── src/cli/dispatch/tests/server_lifecycle.rs
// └── src/cli/dispatch/tests/serverless_startup.rs
use super::*;

#[path = "dispatch/tests/model_selection.rs"]
mod model_selection_tests;
#[path = "dispatch/tests/server_lifecycle.rs"]
mod server_lifecycle_tests;
#[path = "dispatch/tests/serverless_startup.rs"]
mod serverless_startup_tests;

#[test]
fn optional_configuration_env_distinguishes_absence_and_values() {
    let _lock = crate::storage::lock_test_env();
    const KEY: &str = "JCODE_TEST_OPTIONAL_RELEASE_CONFIGURATION";
    let previous = jcode_env::var_os(KEY);
    crate::env::remove_var(KEY);
    let absent = optional_env(KEY);
    crate::env::set_var(KEY, "configured");
    let configured = optional_env(KEY);
    crate::env::set_var(KEY, "");
    let empty = optional_env(KEY);
    if let Some(previous) = previous {
        crate::env::set_var(KEY, previous);
    } else {
        crate::env::remove_var(KEY);
    }
    assert_eq!(absent, None);
    assert_eq!(configured.as_deref(), Some("configured"));
    assert_eq!(empty.as_deref(), Some(""));
}

#[cfg(unix)]
#[test]
fn optional_configuration_env_rejects_invalid_unicode() {
    use std::os::unix::ffi::OsStringExt;
    let _lock = crate::storage::lock_test_env();
    const KEY: &str = "JCODE_TEST_OPTIONAL_RELEASE_UNICODE";
    let previous = jcode_env::var_os(KEY);
    crate::env::set_var(KEY, std::ffi::OsString::from_vec(vec![0xff]));
    let invalid = optional_env(KEY);
    if let Some(previous) = previous {
        crate::env::set_var(KEY, previous);
    } else {
        crate::env::remove_var(KEY);
    }
    assert_eq!(invalid, None);
}

#[tokio::test]
async fn login_default_is_refused_before_the_login_runs() {
    let sandbox = crate::auth::test_sandbox::AuthTestSandbox::new().unwrap();
    let args = crate::cli::args::parse_args([
        "jcode",
        "login",
        "openrouter",
        "--default",
        "--api-key",
        "sk-or-test",
        "--no-validate",
    ])
    .unwrap();

    let error = login_command::run_login_command(args.command.unwrap(), args.provider, None)
        .await
        .expect_err("--default does not apply to OpenRouter");

    assert!(error.to_string().contains("--default applies"), "{error}");
    assert!(!sandbox.env_file_path("openrouter.env").exists());
}

#[test]
fn only_file_controlled_debug_clients_need_parent_lifetime_binding() {
    let _lock = crate::storage::lock_test_env();
    let previous = jcode_env::var_os("JCODE_DEBUG_CMD_PATH");
    crate::env::remove_var("JCODE_DEBUG_CMD_PATH");
    assert!(!is_file_controlled_debug_client());

    crate::env::set_var("JCODE_DEBUG_CMD_PATH", "/tmp/jcode-test-debug-command");
    assert!(is_file_controlled_debug_client());

    if let Some(previous) = previous {
        crate::env::set_var("JCODE_DEBUG_CMD_PATH", previous);
    } else {
        crate::env::remove_var("JCODE_DEBUG_CMD_PATH");
    }
}

#[cfg(target_os = "linux")]
#[test]
fn init_and_systemd_are_recognized_as_orphan_adopters() {
    assert!(is_orphan_adopter_name("init\n"));
    assert!(is_orphan_adopter_name("systemd\n"));
    assert!(!is_orphan_adopter_name("bash\n"));
    assert!(!is_orphan_adopter_name("jcode\n"));
}

#[test]
fn auth_doctor_provider_focus_uses_global_provider_when_positional_is_absent() {
    assert_eq!(
        auth_doctor_provider_arg(None, &ProviderChoice::Cerebras),
        Some("cerebras")
    );
    assert_eq!(
        auth_doctor_provider_arg(None, &ProviderChoice::Auto),
        None,
        "auto should keep the default doctor behavior of checking configured providers"
    );
}

#[test]
fn auth_doctor_positional_provider_wins_over_global_provider() {
    assert_eq!(
        auth_doctor_provider_arg(Some("openai"), &ProviderChoice::Cerebras),
        Some("openai"),
        "`jcode --provider cerebras auth doctor openai` should diagnose the explicit positional provider"
    );
}

#[test]
fn interactive_startup_skips_bootstrap_credential_detection() {
    assert!(!should_detect_cli_bootstrap_credentials(
        &ProviderChoice::Auto,
        false
    ));
    assert!(!should_detect_cli_bootstrap_credentials(
        &ProviderChoice::Openai,
        true
    ));
    assert!(should_detect_cli_bootstrap_credentials(
        &ProviderChoice::Auto,
        true
    ));
}

#[cfg(unix)]
#[test]
fn spawn_lock_creates_missing_runtime_directory() {
    let root = tempfile::tempdir().expect("tempdir");
    let path = root.path().join("missing/nested/jcode.sock.spawning");
    assert!(!path.parent().unwrap().exists());

    let guard = try_acquire_spawn_lock(&path)
        .expect("create runtime directory and acquire lock")
        .expect("first lock should succeed");
    assert!(path.is_file());
    assert!(try_acquire_spawn_lock(&path).unwrap().is_none());

    drop(guard);
    assert!(!path.exists());
    assert!(path.parent().unwrap().is_dir());
}
