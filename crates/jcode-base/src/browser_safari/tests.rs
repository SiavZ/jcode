// Purpose: Verify consent boundaries, scoped window selection, script generation and control annotations.
// Invariants: Do not target foreign tabs and redact sensitive form values in the controls fixture.
// Outbound module/file tree:
// crates/jcode-base/src/browser_safari/tests.rs
// ├── crates/jcode-base/src/browser_safari.rs
// ├── crates/jcode-base/src/browser_safari/actions.rs
// ├── crates/jcode-base/testdata/browser_safari_controls.json
// ├── crates/jcode-env/src/lib.rs
// ├── external: serde_json [test]
// ├── external: std [test]
// ├── external: tempfile [test]
// └── external: tokio [test]
use super::*;
#[test]
fn readiness_uses_exact_string_not_numeric_rendering() {
    assert!(readiness_probe_response("jcode-safari-ready"));
    for value in ["1", "1.0", "no_document", "", "jcode-safari-ready-fake"] {
        assert!(!readiness_probe_response(value));
    }
}
#[tokio::test]
async fn foreign_session_handles_are_rejected_before_permission_or_browser_access() {
    let id = -987654321;
    sessions().lock().await.insert(
        id,
        Session {
            owner: "owner-regression".into(),
            url: "https://example.com/".into(),
            token: "test-only".into(),
            pending_navigation: None,
        },
    );
    for action in [
        "evaluate",
        "click",
        "navigate",
        "closeTab",
        "setActiveTab",
        "getContent",
    ] {
        let error = request_for(
            "intruder-regression",
            action,
            json!({"tabId":id,"url":"https://example.com/"}),
        )
        .await
        .unwrap_err();
        assert!(
            error.to_string().contains("another Jcode session"),
            "{action}: {error}"
        );
    }
    {
        let owned = sessions().lock().await;
        assert!(owned_session(&owned, "owner-regression", id).is_ok());
    }
    sessions().lock().await.remove(&id);
}

#[tokio::test]
async fn missing_session_identity_is_rejected_before_browser_access() {
    for owner in ["", " "] {
        for action in ["newSession", "listTabs", "click", "evaluate"] {
            assert!(
                request_for(owner, action, json!({}))
                    .await
                    .unwrap_err()
                    .to_string()
                    .contains("require a Jcode session identity")
            );
        }
    }
}

#[test]
fn tab_lists_expose_only_callers_owned_handles() {
    let owned = HashMap::from([
        (
            1,
            Session {
                owner: "one".into(),
                url: "https://one.example/".into(),
                token: "one".into(),
                pending_navigation: None,
            },
        ),
        (
            2,
            Session {
                owner: "two".into(),
                url: "https://two.example/".into(),
                token: "two".into(),
                pending_navigation: None,
            },
        ),
    ]);
    let listed = own_tabs(&owned, "one", &[1, 2, 3]);
    assert_eq!(listed.len(), 1);
    assert_eq!(listed[0]["tabId"], 1);
    assert!(own_tabs(&owned, "unknown", &[1, 2, 3]).is_empty());
}
#[test]
fn quotes_script_literals() {
    assert_eq!(quote("a\"\\\nb"), "\"a\\\"\\\\\\nb\"");
}
#[test]
fn navigation_rejects_script_and_control_inputs() {
    assert!(valid_url("javascript:alert(1)").is_err());
    assert!(valid_url("https://example.com/\n").is_err());
    assert!(valid_url("https://example.com/\"hi").is_ok());
}
#[tokio::test]
async fn unsupported_actions_are_explicit() {
    assert!(
        request_for("test-owner", "screenshot", json!({}))
            .await
            .unwrap_err()
            .to_string()
            .contains("does not support")
    );
}
#[tokio::test]
async fn frame_targeting_is_not_ignored() {
    assert!(
        request_for("test-owner", "click", json!({"frameId":1}))
            .await
            .unwrap_err()
            .to_string()
            .contains("top frame")
    );
}
#[test]
fn status_never_requests_consent_but_setup_can() {
    assert!(permission_script(false).ends_with("false);"));
    assert!(permission_script(true).ends_with("true);"));
}
#[test]
fn owned_targets_never_fall_back_to_tab_indices() {
    let source = target_script(
        123,
        &Session {
            owner: "test-owner".into(),
            url: "https://example.com/".into(),
            token: "owned-token".into(),
            pending_navigation: None,
        },
    );
    assert!(source.contains("window id 123"));
    assert!(source.contains("layout changed"));
    assert!(source.contains("document changed"));
    assert!(source.contains("URL changed"));
    assert!(!source.contains("front window"));
    assert!(!source.contains("tab 123"));
}
#[test]
fn creation_uses_new_window_set_difference() {
    let source = create_script("about:blank#test-nonce", "test-token");
    assert!(source.contains("previousIDs"));
    assert!(source.contains("count of candidates"));
    assert!(source.contains("set currentIDs to id of every window"));
    assert!(source.contains("set nativeID to contents of candidateID"));
    assert!(source.contains("set end of candidates to nativeID"));
    assert!(source.contains("set targetWindow to window id targetID"));
    assert!(!source.contains("repeat with w in windows"));
    assert!(!source.contains("set end of candidates to w"));
    assert!(!source.contains("front window"));
    let url_guard = source.find("if URL of targetTab is not").unwrap();
    let stamp = source.find("Object.defineProperty").unwrap();
    assert!(url_guard < stamp);
    assert!(source.contains("about:blank#test-nonce"));
}
#[test]
fn failed_creation_cleanup_requires_token_not_url_equality() {
    let source = cleanup_script(123, "expected-token");
    assert!(source.contains("layout changed"));
    assert!(source.contains("ownership unverified"));
    assert!(source.find("do JavaScript").unwrap() < source.find("close targetWindow").unwrap());
    assert!(source.contains("expected-token"));
    assert!(!source.contains("URL of"));
}
#[test]
fn dynamic_scripts_are_json_encoded() {
    let source = action_script("evaluate", &json!({"script":"return '\";\\n';"})).unwrap();
    assert!(source.contains("\\\""));
    assert!(source.contains("\\\\n"));
}

#[cfg(target_os = "macos")]
#[tokio::test]
async fn subprocess_timeout_is_bounded() {
    let started = std::time::Instant::now();
    let error = run(None, "delay 5", 100).await.unwrap_err();
    assert!(error.to_string().contains("timed out"));
    assert!(started.elapsed() < Duration::from_secs(2));
}

#[cfg(target_os = "macos")]
#[tokio::test]
async fn generated_javascript_parses_without_a_browser() {
    let js = action_script("evaluate", &json!({"script":"return 1;"})).unwrap();
    let source = format!(
        "new Function({}); 'ok'",
        serde_json::to_string(&js).unwrap()
    );
    assert_eq!(run(Some("JavaScript"), &source, 1500).await.unwrap(), "ok");
}

#[cfg(target_os = "macos")]
#[tokio::test]
async fn control_annotations_redact_password_and_otp_values() {
    let fixture = "var CSS={escape:function(x){return x;}};var document={activeElement:null,querySelectorAll:function(){return [{id:'password',tagName:'INPUT',type:'password',autocomplete:'',value:'password-sentinel'},{id:'otp',tagName:'INPUT',type:'text',autocomplete:'one-time-code',value:'otp-sentinel'},{id:'name',tagName:'INPUT',type:'text',autocomplete:'off',value:'public-name'}];}};";
    let source = format!(
        "{fixture}{}",
        action_script("getInteractables", &json!({})).unwrap()
    );
    let output = run(Some("JavaScript"), &source, 1500).await.unwrap();
    assert!(!output.contains("password-sentinel"));
    assert!(!output.contains("otp-sentinel"));
    let output: Value = serde_json::from_str(&output).unwrap();
    let expected: Value =
        serde_json::from_str(include_str!("../../testdata/browser_safari_controls.json")).unwrap();
    assert_eq!(output, expected["filled"]);
    let empty = format!(
        "var document={{activeElement:null,querySelectorAll:function(){{return [];}}}};{}",
        action_script("getInteractables", &json!({})).unwrap()
    );
    let output: Value =
        serde_json::from_str(&run(Some("JavaScript"), &empty, 1500).await.unwrap()).unwrap();
    assert_eq!(output, expected["empty"]);
}

#[cfg(target_os = "macos")]
#[tokio::test]
async fn generated_applescript_compiles_without_execution() {
    let dir = tempfile::tempdir().unwrap();
    let target = target_script(
        123,
        &Session {
            owner: "test-owner".into(),
            url: "https://example.com/\"quoted".into(),
            token: "token".into(),
            pending_navigation: None,
        },
    );
    let samples = [
        create_script("about:blank#test-nonce", "test-token"),
        safari(&format!("{target}\n{LOAD_WAIT}\nreturn \"ok\"")),
        cleanup_script(123, "test-token"),
    ];
    for (index, source) in samples.iter().enumerate() {
        let path = dir.path().join(format!("{index}.applescript"));
        tokio::fs::write(&path, source).await.unwrap();
        let mut command = jcode_env::tokio_command("/usr/bin/osacompile");
        command
            .arg("-o")
            .arg(dir.path().join(format!("{index}.scpt")))
            .arg(path)
            .kill_on_drop(true);
        let output = tokio::time::timeout(Duration::from_secs(3), command.output())
            .await
            .unwrap()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
    }
}
