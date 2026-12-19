// Purpose: Exercise endpoint proof, manifest validation, Chromium detector repair and wrong-target responses.
// Invariants: Reject stale listeners and unexpected browser replies while retaining shared executable and status fixtures.
// Outbound module/file tree:
// crates/jcode-base/src/browser_tests.rs
// ├── crates/jcode-base/src/browser.rs
// ├── crates/jcode-base/src/browser/assets.rs
// ├── crates/jcode-base/src/browser/attestation.rs
// ├── crates/jcode-base/src/browser/bridge_cli.rs
// ├── crates/jcode-base/src/browser/readiness.rs
// ├── crates/jcode-base/src/browser_detect.rs
// ├── crates/jcode-base/src/browser_gx_tests.rs
// ├── crates/jcode-base/src/browser_native_host.rs
// ├── crates/jcode-base/src/browser_tests/installation.rs
// ├── crates/jcode-base/src/browser_tests/launch.rs
// ├── crates/jcode-base/src/browser_tests/probes.rs
// ├── crates/jcode-base/src/env.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-env/src/lib.rs
// ├── external: serde_json [test]
// ├── external: std [test]
// ├── external: tempfile [test]
// └── external: tokio [test]
// Inbound consuming file tree:
// crates/jcode-base/src/browser_tests.rs
// ├── crates/jcode-base/src/browser.rs
// ├── crates/jcode-base/src/browser_gx_tests.rs
// ├── crates/jcode-base/src/browser_tests/installation.rs
// ├── crates/jcode-base/src/browser_tests/launch.rs
// └── crates/jcode-base/src/browser_tests/probes.rs
use super::*;
use crate::browser_detect::BrowserKind;

#[path = "browser_gx_tests.rs"]
mod exact_native_host;

fn firefox_endpoint_fixture() -> NativeHostEndpoint {
    NativeHostEndpoint {
        entry: RegisteredBridgeHost {
            port: 8770,
            pid: 1234,
            browser: None,
            process: Some("/Applications/Firefox.app/Contents/MacOS/firefox".into()),
        },
        host_executable: PathBuf::from("/fixture/firefox-agent-bridge-host"),
        parent_executable: PathBuf::from("/Applications/Firefox.app/Contents/MacOS/firefox"),
        parent_pid: 1233,
        host_started: (100, 200),
    }
}

#[test]
fn kernel_listener_fixture_rejects_stale_ports_wrong_pids_and_non_loopback() {
    // Even if a corrupt registry claims Opera owns 8766, the kernel mapping
    // proves that PID 222 actually owns 8769 and PID 111 owns 8766.
    let output = "p111\nn127.0.0.1:8766\np222\nn127.0.0.1:8769\np333\nn127.0.0.1:8770\nn127.0.0.1:8770\nn127.0.0.1:8767\nn0.0.0.0:8768\nn192.168.1.2:8771\nn127.0.0.1:9000\npinvalid\nn127.0.0.1:8772\n";
    let listeners = lsof_loopback_listeners(output);
    assert_eq!(
        listeners
            .iter()
            .map(|entry| (entry.pid, entry.port))
            .collect::<Vec<_>>(),
        vec![(111, 8766), (222, 8769), (333, 8770)]
    );
    assert!(lsof_proves_loopback_listener(output, 333, 8770));
    assert!(!lsof_proves_loopback_listener(output, 222, 8766));
    assert!(!lsof_proves_loopback_listener(output, 999, 8770));
    assert!(!lsof_proves_loopback_listener(output, 333, 8767));
}

#[test]
fn native_host_process_evidence_must_match_exact_browser_executable_and_user() {
    let endpoint = firefox_endpoint_fixture();
    let valid = |entry: &RegisteredBridgeHost,
                 kind,
                 host: &std::path::Path,
                 parent: &std::path::Path,
                 same_user| {
        native_host_entry_matches_process_evidence(
            entry,
            kind,
            host,
            &endpoint.host_executable,
            parent,
            same_user,
        )
    };
    assert!(valid(
        &endpoint.entry,
        BrowserKind::Firefox,
        &endpoint.host_executable,
        &endpoint.parent_executable,
        true
    ));
    assert!(!valid(
        &endpoint.entry,
        BrowserKind::Chrome,
        &endpoint.host_executable,
        &endpoint.parent_executable,
        true
    ));
    assert!(!valid(
        &endpoint.entry,
        BrowserKind::Firefox,
        &endpoint.host_executable,
        &endpoint.parent_executable,
        false
    ));
    assert!(!valid(
        &endpoint.entry,
        BrowserKind::Firefox,
        std::path::Path::new("/wrong/host"),
        &endpoint.parent_executable,
        true
    ));
    for parent in [
        "/Applications/FakeFirefox.app/Contents/MacOS/firefox",
        "/Applications/Firefox.app/Contents/MacOS/other",
        "Firefox.app/Contents/MacOS/firefox",
        "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome",
    ] {
        assert!(!valid(
            &endpoint.entry,
            BrowserKind::Firefox,
            &endpoint.host_executable,
            std::path::Path::new(parent),
            true
        ));
    }
    for port in [0, 8767, 8776, 65535] {
        let mut entry = endpoint.entry.clone();
        entry.port = port;
        assert!(!valid(
            &entry,
            BrowserKind::Firefox,
            &endpoint.host_executable,
            &endpoint.parent_executable,
            true
        ));
    }
    let mut entry = endpoint.entry.clone();
    entry.browser = Some("brave".into());
    assert!(!valid(
        &entry,
        BrowserKind::Firefox,
        &endpoint.host_executable,
        &endpoint.parent_executable,
        true
    ));
    entry = endpoint.entry.clone();
    entry.pid = 0;
    assert!(!valid(
        &entry,
        BrowserKind::Firefox,
        &endpoint.host_executable,
        &endpoint.parent_executable,
        true
    ));
}

#[test]
fn anonymous_firefox_identity_requires_unchanged_native_listener_attestation() {
    let endpoint = firefox_endpoint_fixture();
    let anonymous = serde_json::json!({"pong":true,"time":1});
    let mut info = anonymous.clone();
    assert!(!accept_attested_browser_ping(
        &mut info,
        BrowserKind::Firefox,
        None,
        None
    ));
    assert!(!ping_matches(&info, BrowserKind::Firefox));
    assert!(accept_attested_browser_ping(
        &mut info,
        BrowserKind::Firefox,
        Some(&endpoint),
        Some(&endpoint)
    ));
    assert!(ping_matches(&info, BrowserKind::Firefox));
    assert_eq!(info["identity_evidence"], "native_host_process");
    assert_eq!(info["attested_port"], 8770);
    let mut changed = endpoint.clone();
    changed.host_started.0 += 1;
    let mut info = anonymous.clone();
    assert!(!accept_attested_browser_ping(
        &mut info,
        BrowserKind::Firefox,
        Some(&endpoint),
        Some(&changed)
    ));
    assert!(!accept_attested_browser_ping(
        &mut info,
        BrowserKind::Chrome,
        Some(&endpoint),
        Some(&endpoint)
    ));
    for browser in ["chrome", "brave", "opera", "unknown"] {
        let mut info = serde_json::json!({"pong":true,"browser":browser});
        assert!(!accept_attested_browser_ping(
            &mut info,
            BrowserKind::Firefox,
            Some(&endpoint),
            Some(&endpoint)
        ));
        assert_eq!(info["browser"], browser);
    }
}

#[cfg(target_os = "macos")]
#[test]
fn explicit_targets_override_inherited_websocket_urls_and_missing_targets_fail_closed() {
    let endpoint = firefox_endpoint_fixture();
    let mut command = jcode_env::command("unused-fixture");
    command.env("FAB_WS_URL", "ws://127.0.0.1:8766");
    apply_bridge_browser_env_with_endpoint(&mut command, Some("firefox"), Some(&endpoint));
    assert!(command.get_envs().any(|(key, value)| key == "FAB_WS_URL"
        && value == Some(std::ffi::OsStr::new("ws://127.0.0.1:8770"))));
    apply_bridge_browser_env_with_endpoint(&mut command, Some("opera"), None);
    assert!(command.get_envs().any(|(key, value)| key == "FAB_WS_URL"
        && value == Some(std::ffi::OsStr::new("ws://127.0.0.1:0"))));
}

#[cfg(unix)]
#[test]
fn bounded_listener_subprocess_does_not_hang() {
    let temp = tempfile::tempdir().unwrap();
    let fixture = temp.path().join("listener-fixture");
    write_executable(&fixture, "#!/bin/sh\nexec sleep 600\n");
    let start = std::time::Instant::now();
    assert!(bounded_process_output(&fixture, &[], std::time::Duration::from_millis(100)).is_none());
    assert!(start.elapsed() < std::time::Duration::from_secs(1));
}

#[test]
fn chromium_opera_identity_patch_is_checked_idempotent_and_preserves_manifest() {
    let temp = tempfile::tempdir().unwrap();
    let background = temp.path().join("background.js");
    let manifest = temp.path().join("manifest.json");
    std::fs::write(&manifest, "{\"key\":\"stable-extension-key\"}").unwrap();
    let source = format!("// before\n{LEGACY_CHROMIUM_BROWSER_DETECTOR}\n// after\n");
    std::fs::write(&background, &source).unwrap();
    assert!(repair_chromium_browser_identity(temp.path()).unwrap());
    let repaired = std::fs::read_to_string(&background).unwrap();
    assert!(repaired.starts_with("// before\n"));
    assert!(repaired.ends_with("\n// after\n"));
    assert!(repaired.contains("if (/OPR\\//.test(ua)) return \"opera\";"));
    assert!(!repair_chromium_browser_identity(temp.path()).unwrap());
    assert_eq!(std::fs::read_to_string(&background).unwrap(), repaired);
    assert_eq!(
        std::fs::read_to_string(&manifest).unwrap(),
        "{\"key\":\"stable-extension-key\"}"
    );
    for unknown in [
        "// no detector".to_string(),
        source.replace("return \"unknown\"", "return \"different\""),
        format!("{source}{source}"),
    ] {
        std::fs::write(&background, &unknown).unwrap();
        assert!(repair_chromium_browser_identity(temp.path()).is_err());
        assert_eq!(std::fs::read_to_string(&background).unwrap(), unknown);
    }
}

#[test]
fn chromium_opera_detector_identifies_browsers_in_javascript() {
    let detector = patch_chromium_browser_identity_source(LEGACY_CHROMIUM_BROWSER_DETECTOR)
        .unwrap()
        .unwrap();
    let cases = serde_json::json!([
        {"ua":"Mozilla/5.0 Chrome/140.0 Safari/537.36 OPR/123.0", "brave":false, "gecko":false, "expected":"opera"},
        {"ua":"Mozilla/5.0 Chrome/140.0 Safari/537.36", "brave":false, "gecko":false, "expected":"chrome"},
        {"ua":"Mozilla/5.0 Chrome/140.0 Safari/537.36", "brave":true, "gecko":false, "expected":"brave"},
        {"ua":"Mozilla/5.0 Chrome/140.0 Safari/537.36 Edg/140.0", "brave":false, "gecko":false, "expected":"edge"},
        {"ua":"Mozilla/5.0 Firefox/140.0", "brave":false, "gecko":true, "expected":"firefox"},
        {"ua":"Mozilla/5.0 Safari/605.1", "brave":false, "gecko":false, "expected":"safari"}
    ]);
    let script = format!(
        "const vm=require('vm');const detector={};const cases={cases};for(const c of cases){{const actual=vm.runInNewContext(detector+'\\ndetectBrowserName()',{{IS_GECKO:c.gecko,navigator:{{userAgent:c.ua,brave:c.brave}}}});if(actual!==c.expected)throw Error(c.expected+' got '+actual);}}",
        serde_json::to_string(&detector).unwrap()
    );
    match jcode_env::command("node").args(["-e", &script]).output() {
        Ok(output) => assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        ),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            // Pure patch regressions still run on hosts without Node.
            assert!(detector.find("/OPR\\/").unwrap() < detector.find("/Chrome\\/").unwrap());
        }
        Err(error) => panic!("Node identity fixture failed: {error}"),
    }
}

#[test]
fn darwin_temp_directory_parser_rejects_invalid_confstr_results() {
    let path = b"/var/folders/user/T/\0";
    assert_eq!(
        parse_macos_temp_directory(path, path.len()),
        Some(PathBuf::from("/var/folders/user/T/"))
    );
    for (bytes, length) in [
        (&b"\0"[..], 1),
        (&b"relative\0"[..], 9),
        (&b"/missing-terminator"[..], 19),
        (&b"/embedded\0nul\0"[..], 14),
        (&b"/\xff\0"[..], 3),
        (&b"/ok\0"[..], 0),
        (&b"/ok\0"[..], 100),
    ] {
        assert!(parse_macos_temp_directory(bytes, length).is_none());
    }
}

#[cfg(target_os = "macos")]
#[tokio::test]
async fn macos_bridge_children_use_system_temp_and_preserve_explicit_xdg_override() {
    let _guard = crate::storage::lock_test_env();
    let previous_tmp = jcode_env::var_os("TMPDIR");
    let previous_xdg = jcode_env::var_os("XDG_RUNTIME_DIR");
    let temp = tempfile::tempdir().unwrap();
    let bin = temp.path().join("browser-fixture");
    write_executable(
        &bin,
        "#!/bin/sh\nprintf '%s\\n%s\\n' \"$TMPDIR\" \"$XDG_RUNTIME_DIR\"\n",
    );
    let mut command = jcode_env::tokio_command(&bin);
    command.env("TMPDIR", temp.path().join("agent-scratch"));
    command.env("XDG_RUNTIME_DIR", temp.path());
    apply_bridge_browser_env(&mut command, Some("chrome"));
    let output = command.output().await.unwrap();
    let text = String::from_utf8(output.stdout).unwrap();
    let lines: Vec<&str> = text.lines().collect();
    assert_eq!(lines[0], macos_native_host_temp_dir().to_str().unwrap());
    assert_ne!(PathBuf::from(lines[0]), temp.path().join("agent-scratch"));
    assert_eq!(PathBuf::from(lines[1]), temp.path());
    assert_eq!(jcode_env::var_os("TMPDIR"), previous_tmp);
    assert_eq!(jcode_env::var_os("XDG_RUNTIME_DIR"), previous_xdg);
    let mut session_command = jcode_env::command("unused-fixture");
    apply_bridge_browser_env(&mut session_command, Some("firefox"));
    assert!(
        session_command
            .get_envs()
            .any(|(key, value)| key == "TMPDIR"
                && value == Some(macos_native_host_temp_dir().as_os_str()))
    );
}

#[cfg(unix)]
#[tokio::test]
async fn wrong_browser_reply_is_not_ready_and_is_not_probed() {
    let _guard = crate::storage::lock_test_env();
    let previous_home = jcode_env::var_os("JCODE_HOME");
    let temp = tempfile::tempdir().unwrap();
    crate::env::set_var("JCODE_HOME", temp.path());
    std::fs::create_dir_all(browser_dir()).unwrap();
    let calls = temp.path().join("calls");
    write_executable(
        &browser_binary_path(),
        &format!(
            "#!/bin/sh\necho \"$1\" >> '{}'\necho '{{\"pong\":true,\"browser\":\"brave\"}}'\n",
            calls.display()
        ),
    );
    for name in ["chrome", "firefox", "opera"] {
        let target = resolve_target_browser(Some(name)).unwrap();
        let status = inspect_browser_status_for(&target).await.unwrap();
        assert_eq!(status.connected_browser.as_deref(), Some("brave"));
        assert!(status.responding);
        assert!(!status.ready);
        assert!(!status.compatible);
        assert!(status.missing_actions.is_empty());
    }
    assert_eq!(
        std::fs::read_to_string(calls).unwrap(),
        "ping\nping\nping\n"
    );
    match previous_home {
        Some(home) => crate::env::set_var("JCODE_HOME", home),
        None => crate::env::remove_var("JCODE_HOME"),
    }
}

#[cfg(unix)]
#[test]
fn native_host_manifest_rejects_wrong_identity_path_permissions_and_allowlist() {
    let temp = tempfile::tempdir().unwrap();
    let host = temp.path().join("host");
    write_executable(&host, "#!/bin/sh\nexit 0\n");
    for kind in [
        BrowserKind::Firefox,
        BrowserKind::Chrome,
        BrowserKind::Brave,
        BrowserKind::Opera,
    ] {
        let valid = native_host_manifest_json(kind, &host.to_string_lossy());
        assert!(native_host_manifest_is_valid_for_path(kind, &valid, &host));
        for (key, value) in [
            ("name", serde_json::json!("different_host")),
            ("type", serde_json::json!("socket")),
            ("path", serde_json::json!("host")),
            ("path", serde_json::json!(temp.path().to_string_lossy())),
        ] {
            let mut invalid = valid.clone();
            invalid[key] = value;
            assert!(
                !native_host_manifest_is_valid_for_path(kind, &invalid, &host),
                "{key}"
            );
        }
        let other = temp.path().join("other-host");
        write_executable(&other, "#!/bin/sh\nexit 0\n");
        let mut invalid = valid.clone();
        invalid["path"] = serde_json::json!(other.to_string_lossy());
        assert!(!native_host_manifest_is_valid_for_path(
            kind, &invalid, &host
        ));
        let key = if kind == BrowserKind::Firefox {
            "allowed_extensions"
        } else {
            "allowed_origins"
        };
        let mut invalid = valid.clone();
        invalid[key]
            .as_array_mut()
            .unwrap()
            .push(serde_json::json!("*"));
        assert!(!native_host_manifest_is_valid_for_path(
            kind, &invalid, &host
        ));
        invalid[key] = serde_json::json!([]);
        assert!(!native_host_manifest_is_valid_for_path(
            kind, &invalid, &host
        ));
    }
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(&host, std::fs::Permissions::from_mode(0o644)).unwrap();
    let invalid = native_host_manifest_json(BrowserKind::Chrome, &host.to_string_lossy());
    assert!(!native_host_manifest_is_valid_for_path(
        BrowserKind::Chrome,
        &invalid,
        &host
    ));
}

// Regression coverage for #602.
//
// Bug A: the bridge ping had no timeout. The browser CLI round-trips to the
// Firefox extension over ws://127.0.0.1:8766, so when the extension is missing
// the CLI never returns and `browser status` / `browser setup` hang for
// minutes (measured: 2m14s and a full 3-minute cap).
//
// Bug B: once ~/.jcode/browser/.setup-complete existed, setup could never
// reinstall a vanished extension.

#[cfg(unix)]
fn write_executable(path: &std::path::Path, script: &str) {
    use std::os::unix::fs::PermissionsExt;
    std::fs::write(path, script).expect("write script");
    let mut perms = std::fs::metadata(path).expect("stat script").permissions();
    perms.set_mode(0o755);
    std::fs::set_permissions(path, perms).expect("chmod script");
}

fn status_fixture(setup_complete: bool, binary_installed: bool, responding: bool) -> BrowserStatus {
    BrowserStatus {
        backend: "test",
        browser: "firefox",
        detected_via: "test",
        connected_browser: None,
        setup_complete,
        binary_installed,
        responding,
        compatible: true,
        missing_actions: Vec::new(),
        ready: setup_complete && binary_installed && responding,
    }
}

#[path = "browser_tests/launch.rs"]
mod launch;

#[path = "browser_tests/installation.rs"]
mod installation;

#[path = "browser_tests/probes.rs"]
mod probes;
