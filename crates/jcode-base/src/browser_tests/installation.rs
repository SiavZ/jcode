// Purpose: Verify native manifest repair, archive extraction, per-browser daemon routing and release updates.
// Invariants: Preserve valid manifests, reject traversal and stop only processes running the replaced binary.
// Outbound module/file tree:
// crates/jcode-base/src/browser_tests/installation.rs
// ├── crates/jcode-base/src/browser.rs
// ├── crates/jcode-base/src/browser/assets.rs
// ├── crates/jcode-base/src/browser/bridge_cli.rs
// ├── crates/jcode-base/src/browser_detect.rs
// ├── crates/jcode-base/src/browser_native_host.rs
// ├── crates/jcode-base/src/browser_session.rs
// ├── crates/jcode-base/src/browser_tests.rs
// ├── crates/jcode-base/src/browser_update.rs
// ├── crates/jcode-base/src/env.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-env/src/lib.rs
// ├── external: flate2 [test]
// ├── external: serde_json [test]
// ├── external: std [test]
// ├── external: tempfile [test]
// └── external: tokio [test]
use super::*;

#[test]
fn chromium_native_host_manifest_allows_the_stable_extension_origin() {
    let manifest = native_host_manifest_json(BrowserKind::Chrome, "/opt/host");
    assert_eq!(manifest["name"], "firefox_agent_bridge");
    assert_eq!(manifest["path"], "/opt/host");
    assert_eq!(
        manifest["allowed_origins"][0],
        "chrome-extension://ijifgeepmnbalajhfjnpbnobfobflfkk/"
    );
    assert!(manifest.get("allowed_extensions").is_none());

    let firefox = native_host_manifest_json(BrowserKind::Firefox, "/opt/host");
    assert!(firefox.get("allowed_origins").is_none());
    assert!(
        firefox["allowed_extensions"]
            .as_array()
            .unwrap()
            .iter()
            .any(|id| id == "browser-agent-bridge@1jehuang.github.io")
    );
}

#[test]
fn stale_firefox_manifest_is_not_valid_for_chrome() {
    let temp = tempfile::tempdir().unwrap();
    let host = temp.path().join("host");
    std::fs::write(&host, "x").unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&host, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    let firefox = native_host_manifest_json(BrowserKind::Firefox, &host.to_string_lossy());
    assert!(native_host_manifest_is_valid_for_path(
        BrowserKind::Firefox,
        &firefox,
        &host
    ));
    assert!(!native_host_manifest_is_valid_for_path(
        BrowserKind::Chrome,
        &firefox,
        &host
    ));
    let chrome = native_host_manifest_json(BrowserKind::Chrome, &host.to_string_lossy());
    assert!(native_host_manifest_is_valid_for_path(
        BrowserKind::Edge,
        &chrome,
        &host
    ));
    let missing_host = native_host_manifest_json(BrowserKind::Chrome, "/definitely/missing/host");
    assert!(!native_host_manifest_is_valid_for_path(
        BrowserKind::Chrome,
        &missing_host,
        &host
    ));
}

#[cfg(unix)]
#[test]
fn invalid_native_manifests_are_repaired_and_valid_ones_preserved() {
    let temp = tempfile::tempdir().unwrap();
    let host = temp.path().join("host");
    write_executable(&host, "#!/bin/sh\nexit 0\n");
    let dir = temp.path().join("NativeMessagingHosts");
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join(format!("{NATIVE_HOST_NAME}.json"));
    for invalid in ["not json", "{}", "{\"name\":\"wrong\",\"type\":\"stdio\"}"] {
        std::fs::write(&path, invalid).unwrap();
        assert!(write_native_host_manifests(BrowserKind::Brave, vec![dir.clone()], &host).unwrap());
        let contents = std::fs::read_to_string(&path).unwrap();
        let repaired = serde_json::from_str(&contents).unwrap();
        assert!(native_host_manifest_is_valid_for_path(
            BrowserKind::Brave,
            &repaired,
            &host
        ));
        assert!(
            !write_native_host_manifests(BrowserKind::Chrome, vec![dir.clone()], &host).unwrap()
        );
        assert_eq!(std::fs::read_to_string(&path).unwrap(), contents);
    }
}

#[test]
fn ping_reports_are_matched_by_exact_browser() {
    let chrome = serde_json::json!({"pong": true, "browser": "chrome"});
    assert!(ping_matches(&chrome, BrowserKind::Chrome));
    assert!(!ping_matches(&chrome, BrowserKind::Brave));
    assert!(!ping_matches(&chrome, BrowserKind::Firefox));
    // Legacy identity-less replies cannot safely identify a requested browser.
    let legacy = serde_json::json!({"pong": true});
    assert!(!ping_matches(&legacy, BrowserKind::Firefox));
    assert!(!ping_matches(&legacy, BrowserKind::Safari));
}

#[test]
fn extract_zip_unpacks_deflate_and_rejects_traversal() {
    use std::io::Write;
    fn build_zip(entries: &[(&str, &[u8])]) -> Vec<u8> {
        let mut out = Vec::new();
        let mut central = Vec::new();
        for (name, data) in entries {
            let mut enc =
                flate2::write::DeflateEncoder::new(Vec::new(), flate2::Compression::default());
            enc.write_all(data).unwrap();
            let compressed = enc.finish().unwrap();
            let offset = out.len() as u32;
            let crc = 0u32; // extractor does not verify CRCs
            out.extend_from_slice(&[0x50, 0x4b, 0x03, 0x04, 20, 0, 0, 0, 8, 0, 0, 0, 0, 0]);
            out.extend_from_slice(&crc.to_le_bytes());
            out.extend_from_slice(&(compressed.len() as u32).to_le_bytes());
            out.extend_from_slice(&(data.len() as u32).to_le_bytes());
            out.extend_from_slice(&(name.len() as u16).to_le_bytes());
            out.extend_from_slice(&0u16.to_le_bytes());
            out.extend_from_slice(name.as_bytes());
            out.extend_from_slice(&compressed);
            central
                .extend_from_slice(&[0x50, 0x4b, 0x01, 0x02, 20, 0, 20, 0, 0, 0, 8, 0, 0, 0, 0, 0]);
            central.extend_from_slice(&crc.to_le_bytes());
            central.extend_from_slice(&(compressed.len() as u32).to_le_bytes());
            central.extend_from_slice(&(data.len() as u32).to_le_bytes());
            central.extend_from_slice(&(name.len() as u16).to_le_bytes());
            central.extend_from_slice(&[0; 12]);
            central.extend_from_slice(&offset.to_le_bytes());
            central.extend_from_slice(name.as_bytes());
        }
        let cd_offset = out.len() as u32;
        out.extend_from_slice(&central);
        out.extend_from_slice(&[0x50, 0x4b, 0x05, 0x06, 0, 0, 0, 0]);
        out.extend_from_slice(&(entries.len() as u16).to_le_bytes());
        out.extend_from_slice(&(entries.len() as u16).to_le_bytes());
        out.extend_from_slice(&(central.len() as u32).to_le_bytes());
        out.extend_from_slice(&cd_offset.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out
    }

    let temp = tempfile::tempdir().unwrap();
    let zip = build_zip(&[
        ("manifest.json", b"{\"manifest_version\":3}"),
        ("icons/a.png", b"png"),
    ]);
    extract_zip(&zip, temp.path()).unwrap();
    assert_eq!(
        std::fs::read_to_string(temp.path().join("manifest.json")).unwrap(),
        "{\"manifest_version\":3}"
    );
    assert_eq!(
        std::fs::read(temp.path().join("icons/a.png")).unwrap(),
        b"png"
    );

    let evil = build_zip(&[("../escape.txt", b"x")]);
    assert!(extract_zip(&evil, &temp.path().join("sub")).is_err());
    assert!(!temp.path().join("escape.txt").exists());

    let extension = temp.path().join("chromium-staged");
    let zip = build_zip(&[
        ("manifest.json", b"{\"key\":\"stable\"}"),
        ("background.js", LEGACY_CHROMIUM_BROWSER_DETECTOR.as_bytes()),
    ]);
    replace_dir_with_zip(&extension, &zip, true).unwrap();
    let repaired = std::fs::read_to_string(extension.join("background.js")).unwrap();
    assert_eq!(repaired, opera_aware_chromium_browser_detector());
    assert_eq!(
        std::fs::read_to_string(extension.join("manifest.json")).unwrap(),
        "{\"key\":\"stable\"}"
    );
    let unknown = build_zip(&[("background.js", b"unknown detector")]);
    assert!(replace_dir_with_zip(&extension, &unknown, true).is_err());
    assert_eq!(
        std::fs::read_to_string(extension.join("background.js")).unwrap(),
        repaired
    );
}

#[test]
fn session_daemon_name_includes_the_target_browser() {
    let _guard = crate::storage::lock_test_env();
    use super::browser_session::session_name_for;
    assert_eq!(session_name_for("session_fox_1", None), "session_fox_1");
    assert_eq!(
        session_name_for("session_fox_1", Some("chrome")),
        "session_fox_1-chrome-target-v4"
    );
    assert_ne!(
        session_name_for("s", Some("chrome")),
        session_name_for("s", Some("firefox"))
    );
}

#[test]
fn extra_native_host_dirs_come_from_a_path_list() {
    assert!(extra_native_messaging_dirs(None).is_empty());
    let joined =
        std::env::join_paths(["/a/NativeMessagingHosts", "/b/NativeMessagingHosts"]).unwrap();
    assert_eq!(
        extra_native_messaging_dirs(Some(&joined)),
        vec![
            PathBuf::from("/a/NativeMessagingHosts"),
            PathBuf::from("/b/NativeMessagingHosts")
        ]
    );
}

/// Each browser's native host takes its own port (#1720); jcode must tell the
/// bridge CLI which browser's host to use.
#[cfg(unix)]
#[tokio::test]
async fn bridge_cli_is_pointed_at_the_target_browsers_host() {
    let _guard = crate::storage::lock_test_env();
    let prev = jcode_env::var_os("FAB_BROWSER");
    crate::env::remove_var("FAB_BROWSER");
    let temp = tempfile::tempdir().expect("temp dir");
    let bin = temp.path().join("browser");
    write_executable(&bin, "#!/bin/sh\necho \"target=$FAB_BROWSER\"\n");

    let run = |kind| {
        let bin = bin.clone();
        async move {
            let out =
                run_browser_cli_capped(&bin, &["ping"], std::time::Duration::from_secs(5), kind)
                    .await
                    .unwrap()
                    .unwrap();
            String::from_utf8_lossy(&out.stdout).trim().to_string()
        }
    };
    assert_eq!(run(Some(BrowserKind::Chrome)).await, "target=chrome");
    assert_eq!(run(Some(BrowserKind::Firefox)).await, "target=firefox");
    assert_eq!(run(None).await, "target=");

    // An explicit target wins without mutating the parent environment.
    crate::env::set_var("FAB_BROWSER", "helium");
    let (chrome, firefox) = tokio::join!(
        run(Some(BrowserKind::Chrome)),
        run(Some(BrowserKind::Firefox))
    );
    assert_eq!(chrome, "target=chrome");
    assert_eq!(firefox, "target=firefox");
    assert_eq!(run(None).await, "target=helium");
    assert_eq!(jcode_env::var("FAB_BROWSER").unwrap(), "helium");
    match prev {
        Some(v) => crate::env::set_var("FAB_BROWSER", v),
        None => crate::env::remove_var("FAB_BROWSER"),
    }
}

#[test]
fn bridge_updates_only_to_strictly_newer_releases() {
    use super::browser_update::is_newer_release;
    assert!(is_newer_release(Some("v0.10.0"), "v0.10.1"));
    assert!(is_newer_release(Some("v0.9.9"), "v0.10.0"));
    assert!(!is_newer_release(Some("v0.10.1"), "v0.10.1"));
    assert!(!is_newer_release(Some("v0.10.1"), "v0.10.0"));
    // Installs from before jcode recorded a version update once.
    assert!(is_newer_release(None, "v0.10.1"));
    assert!(is_newer_release(Some("garbage"), "v0.10.1"));
    // A malformed latest tag never triggers a download.
    assert!(!is_newer_release(None, "nightly"));
}

#[test]
fn bridge_update_check_is_throttled() {
    use super::browser_update::check_due;
    let now = std::time::SystemTime::now();
    let hour = std::time::Duration::from_secs(60 * 60);
    assert!(check_due(None, now));
    assert!(!check_due(Some(now - hour), now));
    assert!(check_due(Some(now - 7 * hour), now));
    // A clock that moved backwards must not block checks forever.
    assert!(check_due(Some(now + hour), now));
}

#[test]
fn bridge_update_is_skipped_until_the_bridge_is_installed() {
    let _guard = crate::storage::lock_test_env();
    let prev_home = jcode_env::var_os("JCODE_HOME");
    let temp = tempfile::TempDir::new().expect("create temp dir");
    crate::env::set_var("JCODE_HOME", temp.path());
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    // No network call happens: first-time installs stay an explicit setup.
    let update = rt
        .block_on(update_bridge_if_newer(BrowserKind::Firefox, true))
        .unwrap();
    assert_eq!(update, BridgeUpdate::Skipped);
    assert_eq!(installed_bridge_version(), None);
    match prev_home {
        Some(v) => crate::env::set_var("JCODE_HOME", v),
        None => crate::env::remove_var("JCODE_HOME"),
    }
}

/// After an update only hosts still running the replaced binary are stopped;
/// a host the reloaded extension already started from the new file survives.
#[cfg(target_os = "linux")]
#[test]
fn update_stops_only_hosts_running_the_replaced_binary() {
    let temp = tempfile::tempdir().expect("temp dir");
    let host = temp.path().join("firefox-agent-bridge-host");
    let sleep = std::path::Path::new("/bin/sleep");
    std::fs::copy(sleep, &host).expect("copy sleep");
    let mut old = jcode_env::command(&host)
        .arg("30")
        .spawn()
        .expect("old host");
    // Replace the binary the way the updater does (rename over it).
    let staged = temp.path().join(".staged");
    std::fs::copy(sleep, &staged).expect("stage");
    std::fs::rename(&staged, &host).expect("replace");
    let mut new = jcode_env::command(&host)
        .arg("30")
        .spawn()
        .expect("new host");
    std::thread::sleep(std::time::Duration::from_millis(100));

    super::browser_update::stop_hosts_running(&host);
    std::thread::sleep(std::time::Duration::from_millis(300));

    let old_exited = old.try_wait().expect("poll old").is_some();
    let new_running = new.try_wait().expect("poll new").is_none();
    let _ = new.kill();
    let _ = new.wait();
    let _ = old.kill();
    let _ = old.wait();
    assert!(
        old_exited,
        "host running the replaced binary must be stopped"
    );
    assert!(new_running, "host running the new binary must be kept");
}
