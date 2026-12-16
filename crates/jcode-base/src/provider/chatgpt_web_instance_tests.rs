// Purpose: Check browser discovery, exported credentials, and DevTools pipe framing.
// Invariants: Tests cover invalid session data, cookie chunking, matching responses by ID and failure of pending commands on disconnect.
// Outbound module/file tree:
// crates/jcode-base/src/provider/chatgpt_web_instance_tests.rs
// ├── crates/jcode-base/src/provider/chatgpt_web_instance.rs
// ├── external: serde_json [test]
// ├── external: std [test]
// ├── external: tempfile [test]
// └── external: tokio [test]

use super::*;

#[test]
fn headless_args_never_open_a_window_or_a_port() {
    let args = chrome_args(Path::new("/p"), true, Some("UA"));
    assert!(args.contains(&"--headless=new".to_string()));
    assert!(args.contains(&"--user-agent=UA".to_string()));
    assert!(args.contains(&"--user-data-dir=/p".to_string()));
    assert!(args.contains(&"--remote-debugging-pipe".to_string()));
    assert!(
        !args
            .iter()
            .any(|arg| arg.starts_with("--remote-debugging-port"))
    );
    let visible = chrome_args(Path::new("/p"), false, None);
    assert!(!visible.iter().any(|arg| arg.starts_with("--headless")));
}

#[test]
fn headless_identity_is_desktop_chrome_of_the_same_major_version() {
    for output in ["Brave Browser 154.1.96.61", "Google Chrome 154.0.7000.12\n"] {
        let user_agent = desktop_user_agent(output).unwrap();
        assert!(user_agent.contains(" Chrome/154.0.0.0 "), "{user_agent}");
        assert!(!user_agent.contains("Headless"));
    }
    assert_eq!(desktop_user_agent("no version here"), None);
}

#[test]
fn access_requires_composer_and_picker_and_detects_sign_out() {
    let signed_in = json!({"ready":true,"composer":true,"picker":true,"login":false});
    assert_eq!(classify_access(&signed_in), PageAccess::SignedIn);
    let signed_out = json!({"ready":true,"composer":true,"picker":false,"login":true});
    assert_eq!(classify_access(&signed_out), PageAccess::SignedOut);
    let loading = json!({"ready":false,"composer":false,"picker":false,"login":true});
    assert_eq!(classify_access(&loading), PageAccess::Loading);
    assert_eq!(classify_access(&Value::Null), PageAccess::Loading);
}

#[test]
fn chrome_discovery_prefers_override_then_path_then_newest_playwright() {
    let temp = tempfile::tempdir().unwrap();
    let bin = temp.path().join("bin");
    std::fs::create_dir_all(&bin).unwrap();
    let home = temp.path().join("home");
    for (build, layout) in [
        ("chromium-1208", "chrome-linux64/chrome"),
        ("chromium-1243", "chrome-linux/chrome"),
    ] {
        let binary = home.join(".cache/ms-playwright").join(build).join(layout);
        std::fs::create_dir_all(binary.parent().unwrap()).unwrap();
        std::fs::write(&binary, "").unwrap();
    }
    let newest = home.join(".cache/ms-playwright/chromium-1243/chrome-linux/chrome");
    assert_eq!(
        find_chrome_in(None, Some(bin.clone().into()), &[], Some(home.clone())),
        Some(newest)
    );
    std::fs::write(bin.join("chromium"), "").unwrap();
    assert_eq!(
        find_chrome_in(None, Some(bin.clone().into()), &[], Some(home.clone())),
        Some(bin.join("chromium"))
    );
    let explicit = temp.path().join("custom-chrome");
    std::fs::write(&explicit, "").unwrap();
    assert_eq!(
        find_chrome_in(
            Some(explicit.clone()),
            Some(bin.clone().into()),
            &[],
            Some(home.clone())
        ),
        Some(explicit)
    );
    assert_eq!(
        find_chrome_in(
            Some(temp.path().join("missing")),
            Some(bin.into()),
            &[],
            Some(home)
        ),
        None
    );
}

#[test]
fn exported_session_parses_redacts_and_splits_long_tokens_like_next_auth() {
    let token = "a".repeat(4649);
    let probe = json!({
        "signedIn": true, "sessionToken": token, "expires": "2027-01-12T08:43:44.404Z",
        "cookies": {"oai-did": "device", "_account": "workspace", "evil": "x", "_account_residency_region": "bad value"}
    });
    let session = ExportedSession::parse(&probe).unwrap();
    assert!(
        !format!("{session:?}").contains("aaaa"),
        "Debug must never show the token"
    );
    // "Now" is before the token's 2027 expiry, so the real expiry is used.
    let cookies = session.cdp_cookies(1_790_000_000);
    let names: Vec<&str> = cookies
        .iter()
        .map(|c| c["name"].as_str().unwrap())
        .collect();
    assert_eq!(
        names,
        [
            "__Secure-next-auth.session-token.0",
            "__Secure-next-auth.session-token.1",
            "_account",
            "oai-did"
        ]
    );
    let joined: String = cookies[..2]
        .iter()
        .map(|c| c["value"].as_str().unwrap())
        .collect();
    assert_eq!(joined, token);
    for cookie in &cookies {
        assert_eq!(cookie["domain"], ".chatgpt.com");
        assert_eq!(cookie["secure"], true);
        assert_eq!(cookie["expires"], 1_799_743_424);
    }
    assert_eq!(cookies[0]["httpOnly"], true);
    assert_eq!(cookies[2]["httpOnly"], false);

    let short =
        ExportedSession::parse(&json!({"signedIn": true, "sessionToken": "short"})).unwrap();
    let cookies = short.cdp_cookies(1_800_000_000);
    assert_eq!(cookies.len(), 1);
    assert_eq!(cookies[0]["name"], "__Secure-next-auth.session-token");
    // Missing or past expiry falls back to 30 days.
    assert_eq!(cookies[0]["expires"], 1_800_000_000 + 30 * 24 * 60 * 60);
}

#[test]
fn exported_session_rejects_signed_out_and_malformed_tokens() {
    assert!(ExportedSession::parse(&json!({"signedIn": false, "reason": "signed out"})).is_err());
    assert!(ExportedSession::parse(&json!({"signedIn": true})).is_err());
    assert!(ExportedSession::parse(&json!({"signedIn": true, "sessionToken": ""})).is_err());
    assert!(
        ExportedSession::parse(&json!({"signedIn": true, "sessionToken": "has space"})).is_err()
    );
    assert!(
        ExportedSession::parse(&json!({"signedIn": true, "sessionToken": "x".repeat(70_000)}))
            .is_err()
    );
    assert!(ExportedSession::parse(&Value::Null).is_err());
}

#[test]
fn wsl_windows_mounts_are_never_used_as_chrome() {
    assert!(is_windows_mount(Path::new(
        "/mnt/c/Program Files/Google/Chrome/Application"
    )));
    assert!(is_windows_mount(Path::new("/mnt/d")));
    assert!(!is_windows_mount(Path::new("/mnt/wslg/runtime-dir")));
    assert!(!is_windows_mount(Path::new("/usr/bin")));
    assert!(!is_windows_mount(Path::new("mnt/c")));
}

#[test]
fn sign_in_window_needs_a_display_except_on_macos() {
    assert!(display_available_with(true, None, None));
    assert!(display_available_with(false, Some(":0".into()), None));
    assert!(display_available_with(
        false,
        None,
        Some("wayland-0".into())
    ));
    assert!(!display_available_with(false, Some("".into()), None));
    assert!(!display_available_with(false, None, None));
}

#[tokio::test]
async fn devtools_pipe_frames_are_nul_delimited_and_matched_by_id() {
    let (client_end, browser_end) = tokio::io::duplex(4096);
    let (client_read, client_write) = tokio::io::split(client_end);
    let cdp = Cdp::spawn_io(client_write, client_read);
    let browser = tokio::spawn(async move {
        use tokio::io::{AsyncBufReadExt, AsyncWriteExt};
        let (read, mut write) = tokio::io::split(browser_end);
        let mut read = tokio::io::BufReader::new(read);
        let mut frame = Vec::new();
        read.read_until(0, &mut frame).await.unwrap();
        frame.pop();
        let request: Value = serde_json::from_slice(&frame).unwrap();
        assert_eq!(request["method"], "Runtime.evaluate");
        assert_eq!(request["sessionId"], "s1");
        let id = request["id"].as_u64().unwrap();
        // An unrelated event and an unknown reply id are ignored.
        write
            .write_all(b"{\"method\":\"Target.targetCreated\",\"params\":{}}\0")
            .await
            .unwrap();
        write
            .write_all(format!("{{\"id\":{},\"result\":{{}}}}\0", id + 100).as_bytes())
            .await
            .unwrap();
        write
            .write_all(
                format!("{{\"id\":{id},\"result\":{{\"result\":{{\"value\":7}}}}}}\0").as_bytes(),
            )
            .await
            .unwrap();
        frame.clear();
        read.read_until(0, &mut frame).await.unwrap();
        frame.pop();
        let failing: Value = serde_json::from_slice(&frame).unwrap();
        write
            .write_all(
                format!(
                    "{{\"id\":{},\"error\":{{\"message\":\"nope\"}}}}\0",
                    failing["id"]
                )
                .as_bytes(),
            )
            .await
            .unwrap();
    });
    let reply = cdp
        .send("Runtime.evaluate", json!({"expression":"7"}), Some("s1"))
        .await
        .unwrap();
    assert_eq!(reply.pointer("/result/value"), Some(&json!(7)));
    let error = cdp
        .send("Target.closeTarget", json!({}), None)
        .await
        .unwrap_err();
    assert!(format!("{error:#}").contains("nope"));
    browser.await.unwrap();
}

#[tokio::test]
async fn closed_pipe_fails_pending_and_later_commands() {
    let (client_end, browser_end) = tokio::io::duplex(1024);
    let (client_read, client_write) = tokio::io::split(client_end);
    let cdp = Cdp::spawn_io(client_write, client_read);
    let pending = cdp.send("Browser.getVersion", json!({}), None);
    drop(browser_end);
    assert!(pending.await.is_err());
    tokio::time::sleep(Duration::from_millis(20)).await;
    assert!(cdp.is_closed());
    assert!(
        cdp.send("Browser.getVersion", json!({}), None)
            .await
            .is_err()
    );
}
