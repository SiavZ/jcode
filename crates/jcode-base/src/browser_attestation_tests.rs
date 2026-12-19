// Purpose: Check Chromium identity correction using a browser detector and native host evidence.
// Invariants: Only an unchanged matching endpoint may correct a Chrome alias to Chromium.
// Outbound module/file tree:
// crates/jcode-base/src/browser_attestation_tests.rs
// ├── crates/jcode-base/src/browser.rs
// ├── crates/jcode-base/src/browser/assets.rs
// ├── crates/jcode-base/src/browser/attestation.rs
// ├── crates/jcode-base/src/browser_detect.rs
// ├── crates/jcode-base/src/browser_native_host.rs
// ├── crates/jcode-env/src/lib.rs
// ├── external: serde_json [test]
// └── external: std [test]
use super::*;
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

#[cfg(unix)]
#[test]
fn chromium_registry_alias_requires_exact_native_process_evidence() {
    let mut endpoint = firefox_endpoint_fixture();
    endpoint.parent_executable =
        PathBuf::from("/Applications/Chromium.app/Contents/MacOS/Chromium");
    endpoint.entry.process = Some(endpoint.parent_executable.to_string_lossy().into_owned());
    endpoint.entry.browser = Some("chrome".into());
    assert!(native_host_entry_matches_process_evidence(
        &endpoint.entry,
        BrowserKind::Chromium,
        &endpoint.host_executable,
        &endpoint.host_executable,
        &endpoint.parent_executable,
        true,
    ));
    for wrong_parent in [
        "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome",
        "/Applications/Brave Browser.app/Contents/MacOS/Brave Browser",
    ] {
        assert!(!native_host_entry_matches_process_evidence(
            &endpoint.entry,
            BrowserKind::Chromium,
            &endpoint.host_executable,
            &endpoint.host_executable,
            std::path::Path::new(wrong_parent),
            true,
        ));
    }
}

#[cfg(unix)]
#[test]
fn chromium_detector_ping_requires_unchanged_exact_native_attestation() {
    let detector = patch_chromium_browser_identity_source(LEGACY_CHROMIUM_BROWSER_DETECTOR)
        .unwrap()
        .unwrap();
    let javascript = format!(
        "const vm=require('vm');process.stdout.write(vm.runInNewContext({}+\"\\ndetectBrowserName()\",{{IS_GECKO:false,navigator:{{userAgent:'Mozilla/5.0 Chrome/140.0 Safari/537.36'}}}}));",
        serde_json::to_string(&detector).unwrap()
    );
    let report = match jcode_env::command("node")
        .args(["-e", &javascript])
        .output()
    {
        Ok(output) => {
            assert!(
                output.status.success(),
                "{}",
                String::from_utf8_lossy(&output.stderr)
            );
            String::from_utf8(output.stdout).unwrap()
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            // Native attestation controls still run on hosts without Node.
            "chrome".into()
        }
        Err(error) => panic!("Node identity fixture failed: {error}"),
    };
    assert_eq!(report, "chrome");
    let raw = serde_json::json!({"pong":true,"browser":report});
    let mut endpoint = firefox_endpoint_fixture();
    endpoint.parent_executable =
        PathBuf::from("/Applications/Chromium.app/Contents/MacOS/Chromium");
    endpoint.entry.process = Some(endpoint.parent_executable.to_string_lossy().into_owned());
    endpoint.entry.browser = Some("chrome".into());
    for (before, after) in [(None, None), (Some(&endpoint), None)] {
        let mut info = raw.clone();
        assert!(!accept_attested_browser_ping(
            &mut info,
            BrowserKind::Chromium,
            before,
            after
        ));
        assert!(!ping_matches(&info, BrowserKind::Chromium));
    }
    let mut changed = endpoint.clone();
    changed.host_started.0 += 1;
    let mut info = raw.clone();
    assert!(!accept_attested_browser_ping(
        &mut info,
        BrowserKind::Chromium,
        Some(&endpoint),
        Some(&changed)
    ));
    let mut info = raw.clone();
    assert!(accept_attested_browser_ping(
        &mut info,
        BrowserKind::Chromium,
        Some(&endpoint),
        Some(&endpoint)
    ));
    assert!(ping_matches(&info, BrowserKind::Chromium));
    assert!(!ping_matches(&info, BrowserKind::Chrome));
    assert!(!ping_matches(&info, BrowserKind::Brave));
    let mut wrong = endpoint.clone();
    wrong.parent_executable =
        PathBuf::from("/Applications/Google Chrome.app/Contents/MacOS/Google Chrome");
    let mut info = raw;
    assert!(!accept_attested_browser_ping(
        &mut info,
        BrowserKind::Chromium,
        Some(&wrong),
        Some(&wrong)
    ));
}
