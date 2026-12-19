// Purpose: Check signed application clones and the Opera GX status route.
// Invariants: Reject clone paths outside the expected user root and preserve the requested Opera variant.
// Outbound module/file tree:
// crates/jcode-base/src/browser_gx_tests.rs
// ├── crates/jcode-base/src/auth/mod.rs
// ├── crates/jcode-base/src/browser.rs
// ├── crates/jcode-base/src/browser/attestation.rs
// ├── crates/jcode-base/src/browser/readiness.rs
// ├── crates/jcode-base/src/browser_detect.rs
// ├── crates/jcode-base/src/browser_detect/resolution.rs
// ├── crates/jcode-base/src/browser_tests.rs
// ├── external: std [test]
// └── external: tokio [test]
use super::*;

#[test]
fn macos_browser_code_sign_clones_are_exact_and_scoped_to_current_user_root() {
    let root = std::path::Path::new("/private/var/folders/test/current-user/X");
    for (kind, bundle_id, app_name, nonce, executable) in [
        (
            BrowserKind::Chrome,
            "com.google.Chrome",
            "Google Chrome",
            "K0GLNn",
            "Google Chrome",
        ),
        (
            BrowserKind::Opera,
            "com.operasoftware.Opera",
            "Opera",
            "kzEn2b",
            "Opera",
        ),
        (
            BrowserKind::Opera,
            "com.operasoftware.OperaGX",
            "Opera GX",
            "GX123",
            "Opera GX",
        ),
    ] {
        let relative = format!(
            "{}.code_sign_clone/code_sign_clone.{nonce}/{}.app.bundle/Contents/MacOS/{executable}",
            bundle_id, app_name
        );
        let path = root.join(&relative);
        assert!(macos_process_is_exact_browser_with_clone_root(
            &path,
            kind,
            Some(root)
        ));
        let var_alias = PathBuf::from(path.to_str().unwrap().replacen("/private/var", "/var", 1));
        assert!(macos_process_is_exact_browser_with_clone_root(
            &var_alias,
            kind,
            Some(root)
        ));
        assert!(macos_process_is_exact_browser_with_clone_root(
            &path,
            kind,
            Some(std::path::Path::new("/var/folders/test/current-user/X"))
        ));
        assert!(!macos_process_is_exact_browser_with_clone_root(
            &path, kind, None
        ));
        assert!(!macos_process_is_exact_browser_with_clone_root(
            &path,
            BrowserKind::Brave,
            Some(root)
        ));
        let outside =
            std::path::Path::new("/private/var/folders/test/other-user/X").join(&relative);
        assert!(!macos_process_is_exact_browser_with_clone_root(
            &outside,
            kind,
            Some(root)
        ));
        for invalid in [
            relative.replace(bundle_id, "com.invalid.Browser"),
            relative.replace(&format!("code_sign_clone.{nonce}"), "code_sign_clone."),
            relative.replace(
                &format!("code_sign_clone.{nonce}"),
                "code_sign_clone.invalid-nonce",
            ),
            relative.replace(".app.bundle/", ".app/"),
            relative.replace(".app.bundle/", ".app.bundle.extra/"),
            relative.replace("/Contents/", "/nested/Contents/"),
            relative.replace("/Contents/", "/./Contents/"),
            relative.replace("/Contents/", "/../Contents/"),
            format!("{relative}/extra"),
            format!("{relative}wrong-executable"),
            format!("nested/{relative}"),
        ] {
            let invalid = root.join(invalid);
            assert!(
                !macos_process_is_exact_browser_with_clone_root(&invalid, kind, Some(root)),
                "{}",
                invalid.display()
            );
        }
        assert!(!macos_process_is_exact_browser_with_clone_root(
            std::path::Path::new(&relative),
            kind,
            Some(root)
        ));
        let installed = PathBuf::from(format!(
            "/Applications/{}.app/Contents/MacOS/{executable}",
            app_name
        ));
        assert!(macos_process_is_exact_browser_with_clone_root(
            &installed,
            kind,
            Some(root)
        ));
        assert!(macos_process_is_exact_browser_with_clone_root(
            &installed, kind, None
        ));
    }
}

#[cfg(unix)]
#[cfg(unix)]
#[tokio::test]
async fn opera_gx_native_attestation_keeps_the_requested_status_route() {
    let _home = crate::auth::test_sandbox::AuthTestSandbox::new().unwrap();
    let target = resolve_target_browser(Some("opera-gx")).unwrap();
    assert_eq!(target.kind, BrowserKind::Opera);
    assert_eq!(
        crate::browser_detect::browser_from_macos_bundle_id("com.operasoftware.OperaGX"),
        Some(target.kind)
    );
    let mut endpoint = firefox_endpoint_fixture();
    endpoint.parent_executable =
        PathBuf::from("/Applications/Opera GX.app/Contents/MacOS/Opera GX");
    endpoint.entry.process = Some(endpoint.parent_executable.to_string_lossy().into_owned());
    endpoint.entry.browser = Some("opera".into());
    let attests = |entry: &RegisteredBridgeHost, kind, parent: &std::path::Path, same_user| {
        native_host_entry_matches_process_evidence(
            entry,
            kind,
            &endpoint.host_executable,
            &endpoint.host_executable,
            parent,
            same_user,
        )
    };
    assert!(attests(
        &endpoint.entry,
        target.kind,
        &endpoint.parent_executable,
        true
    ));
    assert!(!attests(
        &endpoint.entry,
        BrowserKind::Chrome,
        &endpoint.parent_executable,
        true
    ));
    assert!(!attests(
        &endpoint.entry,
        target.kind,
        &endpoint.parent_executable,
        false
    ));
    for path in [
        "/Applications/Fake Opera GX.app/Contents/MacOS/Opera GX",
        "/Applications/Opera GX.app/Contents/MacOS/Opera",
        "/Applications/Opera GX.app/Contents/MacOS/Opera GX Helper",
        "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome",
    ] {
        let mut entry = endpoint.entry.clone();
        entry.process = Some(path.into());
        assert!(
            !attests(&entry, target.kind, std::path::Path::new(path), true),
            "{path}"
        );
    }
    std::fs::create_dir_all(browser_dir()).unwrap();
    write_executable(
        &browser_binary_path(),
        r#"#!/bin/sh
echo '{"pong":true,"browser":"opera","extensionVersion":"0.10.1"}'
"#,
    );
    let status = inspect_browser_status_for(&target).await.unwrap();
    assert!(status.ready);
    assert_eq!(status.connected_browser.as_deref(), Some("opera"));
    assert!(status_answered_by(&status, target.kind));
    assert!(!status_answered_by(&status, BrowserKind::Chrome));
}
