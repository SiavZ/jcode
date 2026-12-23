// Purpose: Check macOS preflight, private diagnostics, handoff switches, nested scrolling and explicit tab isolation.
// Invariants: Restore process overrides after tests and leave the real two-tab workflow ignored unless explicitly selected.
// Outbound module/file tree:
// crates/jcode-app-core/src/tool/browser_tests.rs
// ├── crates/jcode-app-core/src/tool/browser.rs
// ├── crates/jcode-app-core/src/tool/browser/bridge.rs
// ├── crates/jcode-app-core/src/tool/browser/dispatch.rs
// ├── crates/jcode-app-core/src/tool/browser_live_1743_tests.rs
// ├── crates/jcode-app-core/src/tool/browser_request.rs
// ├── crates/jcode-app-core/src/tool/browser_session_tests.rs
// ├── crates/jcode-app-core/src/tool/browser_tests/provider.rs
// ├── crates/jcode-app-core/src/tool/browser_tests/targeting.rs
// ├── crates/jcode-app-core/src/tool/browser_user_browser_tests.rs
// ├── crates/jcode-base/src/storage/test_support.rs
// ├── crates/jcode-env/src/overlay.rs
// ├── crates/jcode-env/src/unicode.rs
// ├── crates/jcode-tool-core/src/lib.rs
// ├── external: anyhow [test]
// ├── external: serde_json [test]
// ├── external: tempfile [test]
// └── external: tokio [test]
// Inbound consuming file tree:
// crates/jcode-app-core/src/tool/browser_tests.rs
// ├── crates/jcode-app-core/src/tool/browser.rs
// ├── crates/jcode-app-core/src/tool/browser_task_contract_tests.rs
// └── crates/jcode-app-core/src/tool/browser_tests/provider.rs
#![cfg_attr(test, allow(clippy::await_holding_lock))]
use super::bridge::*;
use super::*;

#[path = "browser_tests/provider.rs"]
mod provider;
#[path = "browser_tests/targeting.rs"]
mod targeting;

#[cfg(target_os = "macos")]
#[tokio::test]
async fn macos_bridge_public_tool_denies_before_dispatch_despite_live_session() {
    use std::os::unix::net::UnixListener;
    let _guard = jcode_base::storage::lock_test_env();
    struct RestoreEnv(Vec<(&'static str, Option<std::ffi::OsString>)>);
    impl Drop for RestoreEnv {
        fn drop(&mut self) {
            for (key, value) in &self.0 {
                match value {
                    Some(value) => jcode_base::env::set_var(key, value),
                    None => jcode_base::env::remove_var(key),
                }
            }
        }
    }
    let _restore = RestoreEnv(
        [
            "XDG_RUNTIME_DIR",
            "BROWSER_SESSION",
            "JCODE_BROWSER_HANDOFF",
            "JCODE_BROWSER_HANDOFF_DISABLED",
        ]
        .into_iter()
        .map(|key| (key, jcode_env::var_os(key)))
        .collect(),
    );
    jcode_base::env::set_var("JCODE_BROWSER_HANDOFF", "1");
    jcode_base::env::remove_var("JCODE_BROWSER_HANDOFF_DISABLED");
    let temp = tempfile::Builder::new()
        .prefix("jcode-tab-guard-")
        .tempdir_in("/tmp")
        .unwrap();
    let socket = temp
        .path()
        .join("browser-session-guard-firefox-target-v4.sock");
    let listener = UnixListener::bind(&socket).unwrap();
    listener.set_nonblocking(true).unwrap();
    std::fs::write(
        temp.path()
            .join("browser-session-guard-firefox-target-v4.pid"),
        std::process::id().to_string(),
    )
    .unwrap();
    jcode_base::env::set_var("XDG_RUNTIME_DIR", temp.path());
    jcode_base::env::set_var("BROWSER_SESSION", "guard-firefox-target-v4");
    for request in [
        json!({"action":"get_content"}),
        json!({"action":"get_content","window_id":123}),
        json!({"action":"provider_command","provider_action":"getContent","params":{"tabId":0}}),
        json!({"action":"provider_command","provider_action":"batch","params":{"tabId":123}}),
        json!({"action":"provider_command","provider_action":"getContent","params":[]}),
        json!({"action":"provider_command","provider_action":"listTabs","params":{"commands":[]}}),
        json!({"action":"provider_command","provider_action":"getActiveTab","params":{"params":{"tabId":123}}}),
        json!({"action":"provider_command","provider_action":"getContent","params":{"tabId":123,"fork":null}}),
        json!({"action":"handoff","window_id":123}),
        json!({"action":"handoff","tab_id":123,"window_id":-1}),
        json!({"action":"handoff","tab_id":123,"window_id":i64::MAX}),
    ] {
        let mut request = request;
        request["browser"] = json!("firefox");
        let ctx = ToolContext {
            session_id: "guard".into(),
            message_id: "m".into(),
            tool_call_id: "t".into(),
            working_dir: None,
            stdin_request_tx: None,
            graceful_shutdown_signal: None,
            execution_mode: super::super::ToolExecutionMode::Direct,
        };
        let error = BrowserTool::new().execute(request, ctx).await.unwrap_err();
        assert!(
            error
                .to_string()
                .contains("Refusing unscoped or unsafe macOS browser action"),
            "{error}"
        );
    }
    assert_eq!(
        listener.accept().unwrap_err().kind(),
        std::io::ErrorKind::WouldBlock
    );
}

// Managed CLI sessions remain the non-macOS Unix policy.
#[cfg(all(unix, not(target_os = "macos")))]
#[path = "browser_session_tests.rs"]
mod browser_session_tests;

#[test]
fn best_effort_bridge_diagnostics_never_persist_page_payloads() {
    let secret = "https://private.example/?token=secret-token page text and script contents";
    let bridge = anyhow::anyhow!(secret.to_string()).context("getContent failed");
    let transport = anyhow::Error::new(std::io::Error::other(secret))
        .context(format!("getActiveTab failed: {secret}"));
    let json = anyhow::Error::new(
        serde_json::from_str::<Value>("not json with secret-token").unwrap_err(),
    )
    .context(secret);
    for error in [bridge, transport, json] {
        let diagnostic = browser_error_diagnostic(&error);
        assert!(!diagnostic.contains("secret-token"), "{diagnostic}");
        assert!(!diagnostic.contains("private.example"), "{diagnostic}");
        assert!(!diagnostic.contains("page text"), "{diagnostic}");
        assert!(!diagnostic.contains("script contents"), "{diagnostic}");
        assert!(diagnostic.contains("failure") || diagnostic.contains("failed"));
    }
}

// Session-daemon regressions (#1743); macOS never starts bridge sessions.
#[cfg(all(unix, not(target_os = "macos")))]
#[path = "browser_user_browser_tests.rs"]
mod browser_user_browser_tests;

pub(super) struct HandoffEnvGuard(&'static str, Option<std::ffi::OsString>);

impl HandoffEnvGuard {
    pub(super) fn set(key: &'static str, value: &str) -> Self {
        let previous = jcode_env::var_os(key);
        jcode_base::env::set_var(key, value);
        Self(key, previous)
    }
}

impl Drop for HandoffEnvGuard {
    fn drop(&mut self) {
        match &self.1 {
            Some(value) => jcode_base::env::set_var(self.0, value),
            None => jcode_base::env::remove_var(self.0),
        }
    }
}

#[test]
fn handoff_schema_keeps_eval_primary_and_bounds_inputs() {
    let _guard = jcode_base::storage::lock_test_env();
    let _enabled = HandoffEnvGuard::set("JCODE_BROWSER_HANDOFF", "1");
    let _disabled = HandoffEnvGuard::set("JCODE_BROWSER_HANDOFF_DISABLED", "0");
    let tool = BrowserTool::new();
    assert!(
        tool.description()
            .contains("Use eval as the primary interaction method")
    );
    let schema = tool.parameters_schema();
    assert!(schema["properties"]["action"].get("description").is_none());
    assert_eq!(schema["properties"]["max_steps"]["default"], 40);
    assert_eq!(schema["properties"]["max_steps"]["maximum"], 100);
    assert_eq!(schema["properties"]["confidence_threshold"]["default"], 0.8);
    for key in ["goal", "context", "candidates", "text_values"] {
        assert!(schema["properties"].get(key).is_some());
    }
}

#[tokio::test]
async fn handoff_disabled_switch_removes_schema_and_rejects_execution_before_provider_setup() {
    const KEY: &str = "JCODE_BROWSER_HANDOFF_DISABLED";
    struct RestoreEnv(Option<std::ffi::OsString>);
    impl Drop for RestoreEnv {
        fn drop(&mut self) {
            match &self.0 {
                Some(value) => jcode_base::env::set_var(KEY, value),
                None => jcode_base::env::remove_var(KEY),
            }
        }
    }

    let _guard = jcode_base::storage::lock_test_env();
    let _restore = RestoreEnv(jcode_env::var_os(KEY));
    let _enabled = HandoffEnvGuard::set("JCODE_BROWSER_HANDOFF", "1");
    let tool = BrowserTool::new();
    for (enabled, value) in [
        ("0", None),
        ("false", Some("0")),
        ("1", None),
        ("true", Some("0")),
        ("1", Some("1")),
    ] {
        jcode_base::env::set_var("JCODE_BROWSER_HANDOFF", enabled);
        match value {
            Some(value) => jcode_base::env::set_var(KEY, value),
            None => jcode_base::env::remove_var(KEY),
        }
        let disabled = value == Some("1") || matches!(enabled, "0" | "false");
        assert_eq!(browser_handoff_disabled(), disabled);
        let schema = tool.parameters_schema();
        let properties = &schema["properties"];
        let actions = properties["action"]["enum"].as_array().unwrap();
        assert_eq!(actions.contains(&json!("handoff")), !disabled);
        for action in ["status", "setup", "open", "click", "eval"] {
            assert!(actions.contains(&json!(action)));
        }
        for key in [
            "goal",
            "context",
            "max_steps",
            "confidence_threshold",
            "text_values",
            "candidates",
        ] {
            assert_eq!(properties.get(key).is_some(), !disabled, "{key}");
        }
        assert!(tool.description().contains("Use eval"));
        assert_eq!(tool.description().contains("handoff"), !disabled);
        assert!(!schema.to_string().to_lowercase().contains("disabled"));
        for action in [
            "get_content",
            "interactables",
            "fill_form",
            "select",
            "wait",
            "scroll",
        ] {
            assert!(!actions.contains(&json!(action)), "{action}");
        }
        let ctx = ToolContext {
            session_id: "browser-disable-test".into(),
            message_id: "m".into(),
            tool_call_id: "t".into(),
            working_dir: None,
            stdin_request_tx: None,
            graceful_shutdown_signal: None,
            execution_mode: super::super::ToolExecutionMode::Direct,
        };
        // An unknown browser makes the enabled branch hermetic. In the
        // disabled branch the guard must fire before even resolving a provider.
        let err = tool
            .execute(json!({"action":"handoff", "browser":"netscape"}), ctx)
            .await
            .expect_err("request must fail without browser side effects");
        if disabled {
            assert!(err.to_string().contains("JCODE_BROWSER_HANDOFF_DISABLED=1"));
        } else {
            assert!(err.to_string().contains("Unknown browser 'netscape'"));
        }
    }
}

#[test]
fn nested_scroll_uses_container_delta_without_escaping_scope() {
    let input: BrowserInput = serde_json::from_value(json!({
        "action":"scroll","selector":"#sections","y":600,"tab_id":7,"frame_id":0,"all_frames":false
    }))
    .unwrap();
    let (action, params, _) = bridge_request("scroll", &input).unwrap();
    assert_eq!(action, "evaluate");
    assert_eq!(params["tabId"], 7);
    assert_eq!(params["frameId"], 0);
    assert_eq!(params["allFrames"], false);
    let script = params["script"].as_str().unwrap();
    assert!(script.contains("element.scrollBy"));
    assert!(script.contains("top:600"));
    assert!(script.contains("return {scrolled:true"));
}

#[cfg(target_os = "macos")]
#[tokio::test]
#[ignore = "requires approved Chrome or Firefox native bridge; creates two fresh loopback fixture tabs, leaves them open"]
async fn live_macos_bridge_explicit_tab_ignores_selected_decoy() -> Result<()> {
    use anyhow::{Context, ensure};
    use std::time::{Duration, SystemTime, UNIX_EPOCH};
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let browser = jcode_env::var("JCODE_BROWSER_LIVE_BROWSER")?;
    ensure!(
        matches!(browser.as_str(), "chrome" | "firefox"),
        "Only Chrome and Firefox are approved"
    );
    let nonce = SystemTime::now()
        .duration_since(UNIX_EPOCH)?
        .as_nanos()
        .to_string();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
    let base = format!("http://{}/", listener.local_addr()?);
    let receipt = nonce.clone();
    let server = tokio::spawn(async move {
        while let Ok((mut stream, _)) = listener.accept().await {
            let mut request = [0u8; 4096];
            if !matches!(tokio::time::timeout(Duration::from_secs(2), stream.read(&mut request)).await, Ok(Ok(n)) if n > 0)
            {
                continue;
            }
            let path = String::from_utf8_lossy(&request)
                .split_whitespace()
                .nth(1)
                .unwrap_or("/")
                .to_string();
            let body = format!(
                "<!doctype html><title>{receipt}</title><p>{receipt}{path}</p><input id='owned' autocomplete='off'>"
            );
            let response = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
            let _ = stream.write_all(response.as_bytes()).await;
        }
    });
    struct StopServer(tokio::task::JoinHandle<()>);
    impl Drop for StopServer {
        fn drop(&mut self) {
            self.0.abort();
        }
    }
    let _server = StopServer(server);
    let ctx = ToolContext {
        session_id: format!("owned-decoy-{nonce}"),
        message_id: "m".into(),
        tool_call_id: "t".into(),
        working_dir: None,
        stdin_request_tx: None,
        graceful_shutdown_signal: None,
        execution_mode: super::super::ToolExecutionMode::Direct,
    };
    async fn call(browser: &str, ctx: &ToolContext, mut input: Value) -> Result<Value> {
        input["browser"] = json!(browser);
        let output = tokio::time::timeout(
            Duration::from_secs(30),
            BrowserTool::new().execute(input, ctx.clone()),
        )
        .await??;
        let metadata = output.metadata.context("missing native metadata")?;
        Ok(metadata.get("result").unwrap_or(&metadata).clone())
    }
    let mut ids = Vec::new();
    for role in ["first", "decoy"] {
        let url = format!("{base}{nonce}/{role}");
        let created = call(&browser, &ctx, json!({"action":"provider_command","provider_action":"newSession","params":{"url":url,"returnContent":true}})).await?;
        ensure!(
            created.get("content").is_none()
                && created.get("text").is_none()
                && created.get("html").is_none(),
            "creator returned implicit page content: {created}"
        );
        let id = created["tabId"]
            .as_i64()
            .context("creator omitted concrete tabId")?;
        ensure!(id > 0 && id <= i32::MAX as i64, "invalid created ID");
        ids.push(id);
        eprintln!("OWNED_DECOY_FIXTURE browser={browser} tabId={id} url={url} nonce={nonce}");
        call(
            &browser,
            &ctx,
            json!({"action":"wait","tab_id":id,"selector":"#owned"}),
        )
        .await?;
        let check = call(&browser, &ctx, json!({"action":"eval","tab_id":id,"script":"return JSON.stringify({url:location.href,title:document.title,value:document.querySelector('#owned')?.value})"})).await?;
        ensure!(
            check.to_string().contains(&url) && check.to_string().contains(&nonce),
            "fresh fixture identity mismatch: {check}"
        );
    }
    ensure!(ids[0] != ids[1], "creator reused a tab");
    call(
        &browser,
        &ctx,
        json!({"action":"select_tab","tab_id":ids[1],"focus":true}),
    )
    .await?;
    let decoy_before = call(&browser, &ctx, json!({"action":"eval","tab_id":ids[1],"script":"return JSON.stringify({url:location.href,title:document.title,value:document.querySelector('#owned').value,changed:document.body.dataset.changed||''})"})).await?;
    let read = call(
        &browser,
        &ctx,
        json!({"action":"get_content","tab_id":ids[0]}),
    )
    .await?;
    ensure!(
        read.to_string().contains(&format!("{nonce}/{nonce}/first")),
        "explicit read missed first-tab receipt: {read}"
    );
    // Re-select the exact owned decoy before each target operation.
    call(
        &browser,
        &ctx,
        json!({"action":"select_tab","tab_id":ids[1],"focus":true}),
    )
    .await?;
    call(
        &browser,
        &ctx,
        json!({"action":"type","tab_id":ids[0],"selector":"#owned","text":nonce,"clear":true}),
    )
    .await?;
    call(
        &browser,
        &ctx,
        json!({"action":"select_tab","tab_id":ids[1],"focus":true}),
    )
    .await?;
    let script = format!(
        "if(location.href!=={})throw Error('wrong fixture');document.body.dataset.changed={};return JSON.stringify({{value:document.querySelector('#owned').value,changed:document.body.dataset.changed}})",
        serde_json::to_string(&format!("{base}{nonce}/first"))?,
        serde_json::to_string(&nonce)?
    );
    let changed = call(
        &browser,
        &ctx,
        json!({"action":"eval","tab_id":ids[0],"script":script}),
    )
    .await?;
    ensure!(
        changed.to_string().matches(&nonce).count() >= 2,
        "first tab was not changed: {changed}"
    );
    let decoy_after = call(&browser, &ctx, json!({"action":"eval","tab_id":ids[1],"script":"return JSON.stringify({url:location.href,title:document.title,value:document.querySelector('#owned').value,changed:document.body.dataset.changed||''})"})).await?;
    ensure!(
        decoy_before == decoy_after,
        "decoy changed: {decoy_before} -> {decoy_after}"
    );
    eprintln!(
        "Owned {browser} fixture tabs retained: first={} decoy={} nonce={nonce}",
        ids[0], ids[1]
    );
    Ok(())
}

// #1743 live acceptance (ignored by default; see the module docs).
#[cfg(unix)]
#[path = "browser_live_1743_tests.rs"]
mod browser_live_1743_tests;
