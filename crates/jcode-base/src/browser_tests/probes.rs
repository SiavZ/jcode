// Purpose: Check CLI timeouts, early daemon exits, captured endpoint reuse and capability results.
// Invariants: Bound slow probes, omit response bodies from diagnostics and separate unavailable evidence from unsupported actions.
// Outbound module/file tree:
// crates/jcode-base/src/browser_tests/probes.rs
// ├── crates/jcode-base/src/browser.rs
// ├── crates/jcode-base/src/browser/attestation.rs
// ├── crates/jcode-base/src/browser/bridge_cli.rs
// ├── crates/jcode-base/src/browser/readiness.rs
// ├── crates/jcode-base/src/browser_detect.rs
// ├── crates/jcode-base/src/browser_session.rs
// ├── crates/jcode-base/src/browser_tests.rs
// ├── crates/jcode-base/src/env.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-env/src/lib.rs
// ├── external: serde_json [test]
// ├── external: std [test]
// ├── external: tempfile [test]
// └── external: tokio [test]
use super::*;

#[cfg(unix)]
#[test]
fn ensure_browser_session_fails_fast_when_session_process_exits_immediately() {
    use std::os::unix::fs::PermissionsExt;
    use std::time::{Duration, Instant};

    let _guard = crate::storage::lock_test_env();
    let prev_home = jcode_env::var_os("JCODE_HOME");
    let temp = tempfile::TempDir::new().expect("create temp dir");
    crate::env::set_var("JCODE_HOME", temp.path());

    let browser_dir = temp.path().join("browser");
    std::fs::create_dir_all(&browser_dir).expect("create browser dir");
    let bin = browser_dir.join("browser");
    std::fs::write(&bin, "#!/bin/sh\nexit 2\n").expect("write fake browser binary");
    let mut perms = std::fs::metadata(&bin)
        .expect("stat fake browser binary")
        .permissions();
    perms.set_mode(0o755);
    std::fs::set_permissions(&bin, perms).expect("chmod fake browser binary");

    let start = Instant::now();
    let session = ensure_browser_session("fast-fail-session");
    let elapsed = start.elapsed();

    assert!(session.is_none());
    assert!(
        // The wait for a session that never starts is ten seconds.
        elapsed < Duration::from_secs(9),
        "expected immediate failure, got {:?}",
        elapsed
    );

    if let Some(prev_home) = prev_home {
        crate::env::set_var("JCODE_HOME", prev_home);
    } else {
        crate::env::remove_var("JCODE_HOME");
    }
}

#[cfg(unix)]
#[test]
fn ensure_browser_session_does_not_pass_unsupported_bind_window_flag() {
    use std::os::unix::fs::PermissionsExt;

    let _guard = crate::storage::lock_test_env();
    let prev_home = jcode_env::var_os("JCODE_HOME");
    let temp = tempfile::TempDir::new().expect("create temp dir");
    crate::env::set_var("JCODE_HOME", temp.path());

    let browser_dir = temp.path().join("browser");
    std::fs::create_dir_all(&browser_dir).expect("create browser dir");
    let bin = browser_dir.join("browser");
    let invocations = temp.path().join("invocations");
    std::fs::write(
        &bin,
        format!(
            "#!/bin/sh\nprintf '%s\\n' \"$*\" >> '{}'\nif [ \"$1 $2 $3\" = \"session start --help\" ]; then\n  echo 'Usage: browser session start [NAME]'\nfi\nexit 2\n",
            invocations.display()
        ),
    )
    .expect("write fake browser binary");
    let mut perms = std::fs::metadata(&bin)
        .expect("stat fake browser binary")
        .permissions();
    perms.set_mode(0o755);
    std::fs::set_permissions(&bin, perms).expect("chmod fake browser binary");

    assert!(ensure_browser_session("legacy-session").is_none());
    let calls = std::fs::read_to_string(invocations).expect("read invocations");
    assert!(calls.contains("session start --help"), "{calls}");
    assert!(calls.contains("session start legacy-session"), "{calls}");
    assert!(!calls.contains("--bind-window"), "{calls}");

    if let Some(prev_home) = prev_home {
        crate::env::set_var("JCODE_HOME", prev_home);
    } else {
        crate::env::remove_var("JCODE_HOME");
    }
}

#[cfg(unix)]
#[tokio::test]
async fn hanging_browser_cli_times_out_instead_of_blocking_forever() {
    let temp = tempfile::tempdir().expect("temp dir");
    let bin = temp.path().join("browser");
    // Stands in for a CLI waiting on a bridge that will never answer. `exec` keeps it one
    // process: kill_on_drop kills only the direct child, so a forked sleep outlived the test.
    write_executable(&bin, "#!/bin/sh\nexec sleep 600\n");

    let started = std::time::Instant::now();
    let result =
        run_browser_cli_capped(&bin, &["ping"], std::time::Duration::from_millis(300), None)
            .await
            .expect("capped call should not error");
    let elapsed = started.elapsed();

    assert!(result.is_none(), "a hanging CLI must report a timeout");
    assert!(
        elapsed < std::time::Duration::from_secs(5),
        "must fail fast, took {elapsed:?}"
    );
}

#[cfg(unix)]
#[tokio::test]
async fn responsive_browser_cli_still_returns_its_output() {
    let temp = tempfile::tempdir().expect("temp dir");
    let bin = temp.path().join("browser");
    write_executable(&bin, "#!/bin/sh\necho pong\n");

    let output = run_browser_cli_capped(&bin, &["ping"], std::time::Duration::from_secs(5), None)
        .await
        .expect("capped call should not error")
        .expect("a responsive CLI must not report a timeout");

    assert!(output.status.success());
    assert!(String::from_utf8_lossy(&output.stdout).contains("pong"));
}

#[test]
#[cfg(unix)]
fn listener_budget_accepts_measured_slow_enumeration_without_retry() {
    let output = bounded_process_output(
        std::path::Path::new("/bin/sh"),
        &["-c", "sleep 0.7; printf 'p42\\nn127.0.0.1:8770\\n'"],
        LISTENER_DISCOVERY_TIMEOUT,
    )
    .unwrap();
    assert!(captured_listener_entry(&output, 42, 8770).is_some());
}

#[test]
fn captured_listener_does_not_reselect_lower_port() {
    let output = "p99\nn127.0.0.1:8766\np42\nn127.0.0.1:8770\n";
    assert_eq!(captured_listener_entry(output, 42, 8770).unwrap().pid, 42);
}

#[test]
fn captured_listener_rejects_reused_port_owned_by_another_pid() {
    assert!(captured_listener_entry("p99\nn127.0.0.1:8770\n", 42, 8770).is_none());
}

#[test]
fn captured_listener_rejects_same_pid_on_different_port() {
    assert!(captured_listener_entry("p42\nn127.0.0.1:8768\n", 42, 8770).is_none());
}

#[test]
#[cfg(unix)]
fn probe_diagnostics_do_not_log_secret_response_bodies() {
    use std::os::unix::process::ExitStatusExt;
    let output = std::process::Output {
        status: std::process::ExitStatus::from_raw(256),
        stdout: b"{\"password\":\"stdout-secret\"}".to_vec(),
        stderr: b"stderr-secret".to_vec(),
    };
    let diagnostic = safe_probe_output_summary(&output);
    assert!(!diagnostic.contains("secret"));
    assert!(diagnostic.contains("stdout_bytes="));
}

#[test]
fn unavailable_attestation_does_not_claim_evaluate_is_unsupported() {
    assert!(
        bridge_capabilities_from_probes(&[("evaluate", BridgeActionSupport::Unavailable)])
            .is_none()
    );
}

#[test]
fn genuinely_unsupported_action_remains_reported() {
    assert_eq!(
        bridge_capabilities_from_probes(&[("evaluate", BridgeActionSupport::Unsupported)]),
        Some(vec!["evaluate".to_string()])
    );
}

#[test]
fn supported_probe_has_no_missing_actions() {
    assert_eq!(
        bridge_capabilities_from_probes(&[("evaluate", BridgeActionSupport::Supported)]),
        Some(Vec::new())
    );
}

// #1743: readiness probes ran in the user's focused tab before every action.
#[test]
fn current_extensions_skip_the_per_action_probes() {
    let ping = |v: &str| serde_json::json!({"pong": true, "extensionVersion": v});
    assert!(ping_reports_current_extension(&ping("0.10.1")));
    assert!(ping_reports_current_extension(&ping("1.0.0")));
    assert!(!ping_reports_current_extension(&ping("0.9.7")));
    assert!(!ping_reports_current_extension(
        &serde_json::json!({"pong": true})
    ));
}

#[test]
fn capability_probes_do_not_move_the_users_page() {
    for (action, params) in REQUIRED_BRIDGE_ACTION_PROBES {
        let params: serde_json::Value = serde_json::from_str(params).unwrap();
        if *action == "scroll" {
            assert!(params.get("position").is_none(), "{params}");
            assert!(params["selector"].as_str().unwrap().contains("jcode"));
        }
    }
}

#[test]
fn stale_session_errors_are_recognized() {
    assert!(is_stale_session_target_error("No tab with id: 1251116074."));
    assert!(is_stale_session_target_error(
        "Error: No active tab found in window 1251116073"
    ));
    assert!(!is_stale_session_target_error("Element not found: #save"));
}

// #1743: with Chrome requested, a ping answered by the Firefox host must not
// count as Chrome being ready.
#[test]
fn a_bridge_answered_by_another_browser_is_not_the_requested_one() {
    let mut status = status_fixture(true, true, true);
    status.connected_browser = Some("firefox".into());
    assert!(!status_answered_by(&status, BrowserKind::Chrome));
    assert!(status_answered_by(&status, BrowserKind::Firefox));
    status.connected_browser = Some("chrome".into());
    assert!(status_answered_by(&status, BrowserKind::Chrome));
    assert!(
        !status_answered_by(&status, BrowserKind::Brave),
        "a shared Chromium family is not the requested browser"
    );
}
