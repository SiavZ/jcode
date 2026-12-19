// Purpose: Exercise command rewriting, setup markers, process detection and Firefox extension launch.
// Invariants: Ignore exited processes and report missing executables instead of claiming successful installation.
// Outbound module/file tree:
// crates/jcode-base/src/browser_tests/launch.rs
// ├── crates/jcode-base/src/browser.rs
// ├── crates/jcode-base/src/browser/assets.rs
// ├── crates/jcode-base/src/browser/launch.rs
// ├── crates/jcode-base/src/browser/readiness.rs
// ├── crates/jcode-base/src/browser/setup.rs
// ├── crates/jcode-base/src/browser_detect.rs
// ├── crates/jcode-base/src/browser_tests.rs
// ├── crates/jcode-base/src/env.rs
// ├── crates/jcode-base/src/platform.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-env/src/lib.rs
// ├── external: std [test]
// ├── external: tempfile [test]
// ├── external: tokio [test]
// └── external: url [test]
use super::*;

#[test]
fn test_is_browser_command() {
    assert!(is_browser_command("browser ping"));
    assert!(is_browser_command(
        "browser navigate '{\"url\": \"https://example.com\"}'"
    ));
    assert!(is_browser_command("browser"));
    assert!(is_browser_command("  browser ping"));
    assert!(is_browser_command("browser\tping"));

    assert!(!is_browser_command("echo browser"));
    assert!(!is_browser_command("browsers"));
    assert!(!is_browser_command("my-browser ping"));
    assert!(!is_browser_command(""));
    assert!(!is_browser_command("browserify install"));
}

#[test]
fn test_rewrite_command_with_full_path() {
    let _guard = crate::storage::lock_test_env();

    let cmd = "browser ping";
    let result = rewrite_command_with_full_path(cmd);
    // If binary exists, it rewrites; if not, returns unchanged
    if browser_binary_path().exists() {
        assert!(result.contains("ping"));
        assert!(result.contains(".jcode/browser"));
    } else {
        assert_eq!(result, cmd);
    }
}

#[test]
fn test_paths() {
    let _guard = crate::storage::lock_test_env();

    let bdir = browser_dir();
    assert_eq!(bdir, crate::storage::jcode_dir().unwrap().join("browser"));
    assert!(bdir.to_string_lossy().ends_with("browser"));

    let bin = browser_binary_path();
    assert!(bin.to_string_lossy().contains("browser"));

    let xpi = xpi_path();
    assert!(xpi.to_string_lossy().ends_with(".xpi"));
}

#[test]
fn test_platform_asset_name() {
    let name = get_platform_asset_name();
    assert!(name.starts_with("browser-"));
    assert!(!name.is_empty());
}

#[test]
fn test_should_prompt_extension_install_only_before_setup_complete() {
    let incomplete = BrowserStatus {
        backend: "firefox_agent_bridge",
        browser: "firefox",
        detected_via: "test",
        connected_browser: None,
        setup_complete: false,
        binary_installed: true,
        responding: false,
        compatible: false,
        missing_actions: vec![],
        ready: false,
    };
    assert!(should_prompt_extension_install(&incomplete));

    // A completed setup whose bridge is healthy stays inert.
    let complete_and_healthy = BrowserStatus {
        setup_complete: true,
        responding: true,
        ..incomplete.clone()
    };
    assert!(!should_prompt_extension_install(&complete_and_healthy));

    // But a completed setup whose extension has since vanished must be able to
    // re-prompt; previously the stale .setup-complete marker suppressed the
    // installer forever (#602).
    let complete_but_dead = BrowserStatus {
        setup_complete: true,
        responding: false,
        ..incomplete
    };
    assert!(should_prompt_extension_install(&complete_but_dead));
}

#[test]
fn test_should_attempt_firefox_launch_only_when_firefox_closed_and_bridge_silent() {
    let installed_but_silent = BrowserStatus {
        backend: "firefox_agent_bridge",
        browser: "firefox",
        detected_via: "test",
        connected_browser: None,
        setup_complete: true,
        binary_installed: true,
        responding: false,
        compatible: false,
        missing_actions: vec![],
        ready: false,
    };

    // Bridge installed and silent, Firefox closed: launch Firefox rather than
    // pushing the agent toward one-time setup/repair.
    assert!(should_attempt_firefox_launch(&installed_but_silent, false));

    // Firefox already running: launching another instance will not help.
    assert!(!should_attempt_firefox_launch(&installed_but_silent, true));

    // Binaries missing: this genuinely needs setup, not a Firefox launch.
    let not_installed = BrowserStatus {
        binary_installed: false,
        setup_complete: false,
        ..installed_but_silent.clone()
    };
    assert!(!should_attempt_firefox_launch(&not_installed, false));

    // Bridge responding (even if incompatible): Firefox is clearly up.
    let responding = BrowserStatus {
        responding: true,
        ..installed_but_silent.clone()
    };
    assert!(!should_attempt_firefox_launch(&responding, false));

    // Already ready: nothing to do.
    let ready = BrowserStatus {
        responding: true,
        compatible: true,
        ready: true,
        ..installed_but_silent
    };
    assert!(!should_attempt_firefox_launch(&ready, false));
}

#[cfg(target_os = "linux")]
#[test]
fn exited_firefox_process_does_not_block_browser_autolaunch() {
    use std::io::Read;
    use std::process::Stdio;
    use std::time::{Duration, Instant};

    // A real Linux process, not a saved /proc fixture: keep it alive until the
    // parent closes stdin, then leave it unreaped to reproduce the cold start.
    let mut child = jcode_env::command("/bin/sh")
        .args([
            "-c",
            "printf firefox > /proc/self/comm; printf ready; read line || true",
        ])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .expect("spawn Firefox-named test process");
    let pid = child.id();
    let mut ready = [0; 5];
    child.stdout.take().unwrap().read_exact(&mut ready).unwrap();
    let live_matches = linux_browser_process_matches(BrowserKind::Firefox, pid);
    let other_browser_matches = linux_browser_process_matches(BrowserKind::Chrome, pid);
    drop(child.stdin.take());
    let deadline = Instant::now() + Duration::from_secs(2);
    while platform::is_process_running(pid) && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(5));
    }
    let comm = std::fs::read_to_string(format!("/proc/{pid}/comm")).unwrap();
    let zombie_matches = linux_browser_process_matches(BrowserKind::Firefox, pid);
    let status = child.wait().expect("reap Firefox-named test process");

    assert!(status.success());
    assert_eq!(ready, *b"ready");
    assert!(live_matches, "a live browser must still be detected");
    assert!(!other_browser_matches);
    assert_eq!(comm.trim(), "firefox", "zombie still has its browser name");
    assert!(!zombie_matches, "an exited browser cannot serve the bridge");
    assert!(should_attempt_firefox_launch(
        &status_fixture(true, true, false),
        zombie_matches,
    ));
    assert!(!linux_browser_process_matches(BrowserKind::Firefox, pid));
}

#[cfg(target_os = "linux")]
struct BrowserLaunchTestEnv(Vec<(&'static str, Option<std::ffi::OsString>)>);

#[cfg(target_os = "linux")]
impl BrowserLaunchTestEnv {
    fn set(values: &[(&'static str, &std::path::Path)]) -> Self {
        let previous = values
            .iter()
            .map(|(key, value)| {
                let old = jcode_env::var_os(key);
                crate::env::set_var(key, value);
                (*key, old)
            })
            .collect();
        Self(previous)
    }
}

#[cfg(target_os = "linux")]
impl Drop for BrowserLaunchTestEnv {
    fn drop(&mut self) {
        for (key, value) in &self.0 {
            if let Some(value) = value {
                crate::env::set_var(key, value);
            } else {
                crate::env::remove_var(key);
            }
        }
    }
}

#[cfg(target_os = "linux")]
#[tokio::test]
async fn browser_launch_and_extension_install_use_firefox_not_file_associations() {
    let _guard = crate::storage::lock_test_env();
    for executable in ["firefox", "firefox-esr", "flatpak"] {
        let temp = tempfile::tempdir().unwrap();
        let home = temp.path().join("jcode home");
        let _env =
            BrowserLaunchTestEnv::set(&[("JCODE_HOME", home.as_path()), ("PATH", temp.path())]);
        std::fs::create_dir_all(browser_dir()).unwrap();
        std::fs::write(xpi_path(), "test extension").unwrap();
        let calls = temp.path().join("calls");
        write_executable(
            &temp.path().join(executable),
            &format!(
                "#!/bin/sh\nprintf 'firefox:<%s>:argc=%s\\n' \"$*\" \"$#\" >> '{}'\n",
                calls.display()
            ),
        );
        write_executable(
            &temp.path().join("xdg-open"),
            &format!(
                "#!/bin/sh\nprintf 'WRONG OPENER\\n' >> '{}'\n",
                calls.display()
            ),
        );
        assert!(launch_browser_detached(BrowserKind::Firefox, None));
        let message = install_extension().await.unwrap();
        let url = url::Url::from_file_path(xpi_path()).unwrap();
        let (expected_launch, expected_install) = if executable == "flatpak" {
            (
                "firefox:<run org.mozilla.firefox>:argc=2\n",
                format!("firefox:<run org.mozilla.firefox {url}>:argc=3\n"),
            )
        } else {
            ("firefox:<>:argc=0\n", format!("firefox:<{url}>:argc=1\n"))
        };
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(2);
        let recorded = loop {
            let recorded = std::fs::read_to_string(&calls).unwrap_or_default();
            if recorded.lines().count() >= 2 || std::time::Instant::now() >= deadline {
                break recorded;
            }
            tokio::time::sleep(std::time::Duration::from_millis(5)).await;
        };
        assert!(recorded.contains(expected_launch), "{recorded}");
        assert!(recorded.contains(&expected_install), "{recorded}");
        assert!(!recorded.contains("WRONG OPENER"), "{recorded}");
        assert!(message.contains("Opened Firefox"));
    }
}

#[cfg(target_os = "linux")]
#[tokio::test]
async fn extension_install_reports_missing_firefox_instead_of_claiming_success() {
    let _guard = crate::storage::lock_test_env();
    let temp = tempfile::tempdir().unwrap();
    let _env = BrowserLaunchTestEnv::set(&[("JCODE_HOME", temp.path()), ("PATH", temp.path())]);
    std::fs::create_dir_all(browser_dir()).unwrap();
    std::fs::write(xpi_path(), "test extension").unwrap();
    let error = install_extension().await.unwrap_err();
    assert!(error.to_string().contains("Could not launch Firefox"));
}

#[test]
fn setup_complete_requires_native_host_binary() {
    let _guard = crate::storage::lock_test_env();
    let prev_home = jcode_env::var_os("JCODE_HOME");
    let temp = tempfile::TempDir::new().expect("create temp dir");
    crate::env::set_var("JCODE_HOME", temp.path());

    std::fs::create_dir_all(browser_dir()).expect("create browser dir");
    std::fs::write(setup_marker_path(), "test").expect("write setup marker");
    std::fs::write(browser_binary_path(), "browser").expect("write browser binary");

    assert!(browser_binary_path().exists());
    assert!(!host_binary_path().exists());
    assert!(!is_setup_complete());

    std::fs::write(host_binary_path(), "host").expect("write host binary");
    assert!(is_setup_complete());

    if let Some(prev_home) = prev_home {
        crate::env::set_var("JCODE_HOME", prev_home);
    } else {
        crate::env::remove_var("JCODE_HOME");
    }
}

#[tokio::test]
async fn test_inspect_browser_status_without_binary() {
    // Hold the test-env lock: this reads JCODE_HOME-derived paths, and other
    // tests mutate JCODE_HOME (and write browser fixture files) under the
    // lock. Without it, the status snapshot and the exists() check below can
    // observe different JCODE_HOME values mid-test.
    let _guard = crate::storage::lock_test_env();
    let temp = tempfile::tempdir().unwrap();
    let previous_home = jcode_env::var_os("JCODE_HOME");
    crate::env::set_var("JCODE_HOME", temp.path());
    let target = resolve_target_browser(Some("firefox")).unwrap();
    let status = inspect_browser_status_for(&target).await.unwrap();
    match previous_home {
        Some(home) => crate::env::set_var("JCODE_HOME", home),
        None => crate::env::remove_var("JCODE_HOME"),
    }
    assert_eq!(status.backend, "firefox_agent_bridge");
    assert!(!status.binary_installed);
    assert!(!status.ready);
}

#[tokio::test]
async fn test_ensure_browser_ready_noninteractive_without_binary() {
    // See test_inspect_browser_status_without_binary: serialize against tests
    // that mutate JCODE_HOME under the test-env lock.
    let _guard = crate::storage::lock_test_env();
    let temp = tempfile::tempdir().unwrap();
    let previous_home = jcode_env::var_os("JCODE_HOME");
    crate::env::set_var("JCODE_HOME", temp.path());
    let target = resolve_target_browser(Some("firefox")).unwrap();
    let status = ensure_browser_ready_noninteractive_for(&target)
        .await
        .unwrap();
    match previous_home {
        Some(home) => crate::env::set_var("JCODE_HOME", home),
        None => crate::env::remove_var("JCODE_HOME"),
    }
    assert_eq!(status.backend, "firefox_agent_bridge");
    assert!(!status.binary_installed);
    assert!(!status.ready);
    assert!(!status.setup_complete);
}

#[test]
fn setup_prompts_on_a_first_run() {
    assert!(should_prompt_extension_install(&status_fixture(
        false, false, false
    )));
}

#[test]
fn stale_marker_no_longer_blocks_reinstall_when_the_bridge_is_dead() {
    // The #602 shape: marker present from a past setup, binary installed, but
    // the extension is gone from the live profile so nothing answers.
    assert!(should_prompt_extension_install(&status_fixture(
        true, true, false
    )));
}

#[test]
fn healthy_bridge_stays_inert() {
    assert!(!should_prompt_extension_install(&status_fixture(
        true, true, true
    )));
}

#[test]
fn completed_setup_without_the_binary_does_not_prompt() {
    // Nothing to talk to yet; the binary install path handles this, so the
    // extension prompt must not fire spuriously.
    assert!(!should_prompt_extension_install(&status_fixture(
        true, false, false
    )));
}
