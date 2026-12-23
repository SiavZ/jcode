// Purpose: Validate native command scope, invoke the browser CLI and attach captured images.
// Invariants: Never inherit an unverified session. Retry stale implicit targets only once and keep page payloads out of diagnostic logs.
// Outbound module/file tree:
// crates/jcode-app-core/src/tool/browser/bridge.rs
// ├── crates/jcode-base/src/browser.rs
// ├── crates/jcode-base/src/browser/bridge_cli.rs
// ├── crates/jcode-base/src/browser_session.rs
// ├── crates/jcode-env/src/process.rs
// ├── crates/jcode-logging/src/sink.rs
// ├── crates/jcode-tool-core/src/lib.rs
// ├── crates/jcode-tool-types/src/lib.rs
// ├── external: anyhow [runtime]
// ├── external: browser-agent-bridge [runtime]
// ├── external: serde_json [runtime]
// └── external: tokio [runtime]
// Inbound consuming file tree:
// crates/jcode-app-core/src/tool/browser/bridge.rs
// ├── crates/jcode-app-core/src/tool/browser.rs
// ├── crates/jcode-app-core/src/tool/browser/dispatch.rs
// ├── crates/jcode-app-core/src/tool/browser/firefox.rs
// ├── crates/jcode-app-core/src/tool/browser_session_tests.rs
// ├── crates/jcode-app-core/src/tool/browser_tests.rs
// ├── crates/jcode-app-core/src/tool/browser_tests/targeting.rs
// └── crates/jcode-app-core/src/tool/browser_user_browser_tests.rs
use crate::tool::{ToolContext, ToolOutput};
use anyhow::{Context, Result};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use serde_json::{Value, json};
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

/// An unavailable managed session must not turn a page action into a command
/// against the user's current tab. Explicit concrete WebExtension IDs are a
/// deliberate caller-selected scope for known atomic commands only. Composite
/// and unknown raw commands may ignore outer scope and require a managed session.
/// Negative current-window/tab sentinels,
/// floats and malformed IDs are not a bound context.
#[cfg(any(all(unix, not(target_os = "macos")), test))]
pub(super) fn require_safe_bridge_session_fallback(action: &str, params: &Value) -> Result<()> {
    let mut has_scope = false;
    let mut all_concrete = true;
    for key in ["tabId", "windowId"] {
        if let Some(value) = params.get(key) {
            has_scope = true;
            all_concrete &= value
                .as_i64()
                .is_some_and(|id| id > 0 && id <= i32::MAX as i64);
        }
    }
    let atomic = matches!(
        action,
        "navigate"
            | "getContent"
            | "getInteractables"
            | "evaluate"
            | "click"
            | "type"
            | "fillForm"
            | "waitFor"
            | "scroll"
            | "uploadFile"
            | "screenshot"
            | "listFrames"
            | "getActiveTab"
            | "setActiveTab"
    );
    if params.get("fork").is_none()
        && ((atomic && has_scope && all_concrete) || matches!(action, "newSession" | "listTabs"))
    {
        return Ok(());
    }
    anyhow::bail!(
        "Managed browser session could not be established. Refusing unscoped browser action '{action}' rather than falling back to the user's current tab. Create a dedicated tab with action='new_tab', then pass its explicit tab_id/window_id, or repair the managed session runtime path/startup. Raw provider fallback is limited to known atomic scope-honoring actions with concrete tabId/windowId. Composite, fork-routed and unknown raw commands require a managed session because outer target fields do not scope their effective commands."
    )
}

/// The installed macOS CLI can ignore BROWSER_SESSION. A live daemon and
/// startup windowId therefore cannot authorize access to the user's page.
/// Upload drops tabId. Screenshot's captureVisibleTab fallback races active tabs.
#[cfg(any(target_os = "macos", test))]
pub(super) fn require_safe_macos_bridge_command(action: &str, params: &Value) -> Result<()> {
    let concrete = |value: &Value| {
        value
            .as_i64()
            .is_some_and(|id| id > 0 && id <= i32::MAX as i64)
    };
    let valid_ids = ["tabId", "windowId"]
        .iter()
        .all(|key| params.get(*key).is_none_or(concrete));
    let page_action = matches!(
        action,
        "navigate"
            | "getContent"
            | "getInteractables"
            | "evaluate"
            | "click"
            | "type"
            | "fillForm"
            | "waitFor"
            | "scroll"
            | "listFrames"
            | "setActiveTab"
    );
    let creator = matches!(action, "newSession" | "newWindow");
    let metadata = matches!(action, "listTabs" | "getActiveTab");
    let safe_metadata = !metadata
        || params.as_object().is_some_and(|map| {
            map.keys()
                .all(|key| matches!(key.as_str(), "tabId" | "windowId"))
        });
    let safe_creator = !creator
        || params.as_object().is_some_and(|map| {
            map.iter().all(|(key, value)| {
                matches!(
                    key.as_str(),
                    "url" | "focus" | "timeoutMs" | "returnContent" | "tabId" | "windowId"
                ) && !value.is_object()
                    && !value.is_array()
            })
        });
    if params.is_object()
        && safe_creator
        && safe_metadata
        && params.get("fork").is_none()
        && valid_ids
        && (matches!(
            action,
            "newSession" | "newWindow" | "listTabs" | "getActiveTab"
        ) || (page_action && params.get("tabId").is_some_and(concrete)))
    {
        return Ok(());
    }
    anyhow::bail!(
        "Refusing unscoped or unsafe macOS browser action '{action}'. Page actions require a concrete positive tabId, not windowId alone. Create a tab with action='new_tab' and pass its tab_id. Managed bridge sessions do not prove macOS page isolation. Composite, unknown and fork-routed commands are not allowed."
    )
}

/// Build the actual outgoing native CLI argument, not just a preflight check.
#[cfg(any(target_os = "macos", test))]
pub(super) fn macos_bridge_params_json(action: &str, mut params: Value) -> Result<String> {
    if params.is_null() {
        params = json!({});
    }
    require_safe_macos_bridge_command(action, &params)?;
    if action == "newSession" {
        params["returnContent"] = json!(false);
    }
    Ok(serde_json::to_string(&params)?)
}

pub(super) async fn firefox_run_bridge_command(
    action: &str,
    params: Value,
    browser: Option<&str>,
    _ctx: &ToolContext,
) -> Result<Value> {
    #[cfg(target_os = "macos")]
    let params_json = macos_bridge_params_json(action, params.clone())?;

    let bin = crate::browser::browser_binary_path();
    if !bin.exists() {
        anyhow::bail!(
            "Browser bridge binary is not installed yet. Use action='status' to confirm readiness, then run action='setup' only for first-time install or repair."
        );
    }

    #[cfg(not(target_os = "macos"))]
    let params_json = serde_json::to_string(&params)?;
    // jcode always owns the session daemon on non-macOS Unix (an inherited
    // BROWSER_SESSION is not trusted routing). macOS never uses sessions.
    let managed_session = cfg!(all(unix, not(target_os = "macos")));
    // A session bound to its own window scopes untargeted listings to that
    // window, which hid every tab the user already had open (and logged in)
    // from the agent (#1743). List all windows instead. Explicit tab_id
    // targets still go through the session afterwards.
    let unscoped_listing = action == "listTabs" && params.get("windowId").is_none();
    let use_session = managed_session && !unscoped_listing;

    let first = run_bridge_cli(&bin, action, &params_json, browser, use_session, _ctx).await?;
    let result = match first {
        Err(details)
            if use_session
                && params.get("tabId").is_none()
                && crate::browser::is_stale_session_target_error(&details) =>
        {
            // The user closed the agent's window or tab. The daemon would keep
            // targeting it forever, so start a fresh one and retry once.
            reset_session_off_worker(&_ctx.session_id, browser).await;
            run_bridge_cli(&bin, action, &params_json, browser, use_session, _ctx).await?
        }
        other => other,
    };
    let stdout = match result {
        Ok(stdout) => stdout,
        Err(details) => {
            if details.contains("Unknown action:") {
                anyhow::bail!(
                    "The connected browser bridge extension is missing required support for action '{}'. This usually means the installed extension is older than the browser CLI expected by jcode. Use browser action='status' to confirm, then action='setup' to repair or update the extension.\n\nOriginal bridge error: {}",
                    action,
                    details
                );
            }
            anyhow::bail!(explain_bridge_error(action, &details));
        }
    };

    if stdout.is_empty() {
        return Ok(json!({ "ok": true }));
    }

    let mut value: Value =
        serde_json::from_str(&stdout).unwrap_or_else(|_| json!({ "raw": stdout }));
    if unscoped_listing
        && managed_session
        && let Some(window) = agent_window_id(&bin, browser, _ctx).await
        && let Some(map) = value.as_object_mut()
    {
        map.insert("agentWindowId".into(), json!(window));
        map.insert(
            "note".into(),
            json!("All browser windows are listed, including tabs the user already has open and signed in. agentWindowId is the agent's own window. Pass tab_id to act on one of the user's tabs."),
        );
    }
    Ok(value)
}

async fn reset_session_off_worker(session_id: &str, browser: Option<&str>) {
    let session_id = session_id.to_owned();
    let browser = browser.map(str::to_owned);
    // Reset is best-effort after a bridge failure, but a worker panic matters.
    if let Err(error) = tokio::task::spawn_blocking(move || {
        crate::browser::reset_browser_session_for(&session_id, browser.as_deref())
    })
    .await
    {
        crate::logging::warn(&format!("Browser session reset worker failed: {error}"));
    }
}

/// Window the agent's session daemon is bound to. Never starts a daemon (that
/// would open a window just to list tabs).
async fn agent_window_id(
    bin: &std::path::Path,
    browser: Option<&str>,
    ctx: &ToolContext,
) -> Option<i64> {
    let (session_id, owned_browser) = (ctx.session_id.clone(), browser.map(str::to_owned));
    let running = tokio::task::spawn_blocking(move || {
        crate::browser::browser_session_running(&session_id, owned_browser.as_deref())
    })
    .await
    .unwrap_or(false);
    if !running {
        return None;
    }
    // Window attribution is optional. A failed lookup must not prevent listing
    // tabs, but retain diagnostics for both transport and bridge failures.
    let out = match run_bridge_cli(bin, "getActiveTab", "{}", browser, true, ctx).await {
        Ok(Ok(out)) => out,
        Ok(Err(error)) => {
            crate::logging::debug(&format!(
                "Browser window lookup failed: {}",
                browser_error_diagnostic(&anyhow::Error::msg(error))
            ));
            return None;
        }
        Err(error) => {
            crate::logging::debug(&format!(
                "Browser window lookup transport failed: {}",
                browser_error_diagnostic(&error)
            ));
            return None;
        }
    };
    match serde_json::from_str::<Value>(&out) {
        Ok(value) => value["windowId"].as_i64(),
        Err(error) => {
            crate::logging::debug(&format!(
                "Browser window lookup returned invalid JSON: {error}"
            ));
            None
        }
    }
}

/// Turn bare bridge failures into errors the agent can act on.
pub(super) fn explain_bridge_error(action: &str, details: &str) -> String {
    let lower = details.to_ascii_lowercase();
    if lower.contains("timed out waiting for page load") {
        return format!(
            "{details}\nThe page started loading but never reported complete, which is common on dashboards that keep network requests open. It is usually usable already: read it with action='snapshot' or action='get_content' before retrying, or pass wait=false to open."
        );
    }
    if lower.contains("websocket error") || lower.contains("connection refused") {
        return format!(
            "Could not reach the browser bridge for action '{action}': {details}\nThe browser may have closed or the extension may be disabled. Check action='status'."
        );
    }
    if lower.contains("cannot access a chrome://")
        || lower.contains("cannot access contents of")
        || lower.contains("extensions gallery cannot be scripted")
    {
        return format!(
            "{details}\nBrowsers do not let extensions script their own internal pages (chrome://, about:, the extension store). Open a normal web page or target another tab_id."
        );
    }
    if lower.contains("receiving end does not exist") {
        return format!(
            "{details}\nThe page's content script is not loaded yet (the tab may still be loading, or it was open before the extension started). Wait briefly and retry, or reload the tab with action='open'."
        );
    }
    details.to_string()
}

/// Run one bridge CLI call. `Ok(Err(details))` is a bridge-reported failure.
async fn run_bridge_cli(
    bin: &std::path::Path,
    action: &str,
    params_json: &str,
    browser: Option<&str>,
    _use_session: bool,
    _ctx: &ToolContext,
) -> Result<std::result::Result<String, String>> {
    let mut command = jcode_env::tokio_command(bin);
    command.arg(action).arg(params_json);
    command.kill_on_drop(true);
    command.stdin(std::process::Stdio::null());
    command.stdout(std::process::Stdio::piped());
    command.stderr(std::process::Stdio::piped());
    crate::browser::apply_bridge_browser_env(&mut command, browser);

    // macOS uses explicit native tab scope, not the CLI's broken session route.
    #[cfg(target_os = "macos")]
    {
        command.env_remove("BROWSER_SESSION");
    }

    #[cfg(all(unix, not(target_os = "macos")))]
    if _use_session
        && let Some(session_name) =
            crate::browser::ensure_browser_session_for_async(&_ctx.session_id, browser).await
    {
        command.env("BROWSER_SESSION", session_name);
    } else {
        command.env_remove("BROWSER_SESSION");
        require_safe_bridge_session_fallback(action, &serde_json::from_str::<Value>(params_json)?)?;
    }

    let output = command
        .output()
        .await
        .with_context(|| format!("Failed to run browser bridge action '{}'.", action))?;

    let stdout = String::from_utf8_lossy(&output.stdout).trim().to_string();
    let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();

    if !output.status.success() {
        let details = if stderr.is_empty() {
            stdout
        } else if stdout.is_empty() {
            stderr
        } else {
            format!("{}\n{}", stderr, stdout)
        };
        return Ok(Err(details
            .strip_prefix("Error: ")
            .unwrap_or(&details)
            .to_string()));
    }
    Ok(Ok(stdout))
}

pub(super) async fn screenshot_via_bridge(
    params: &Value,
    title: String,
    browser: Option<&str>,
    ctx: &ToolContext,
) -> Result<ToolOutput> {
    let filename = temp_screenshot_path();
    let mut screenshot_params = params.clone();
    if let Some(map) = screenshot_params.as_object_mut() {
        map.insert(
            "filename".into(),
            json!(filename.to_string_lossy().to_string()),
        );
    }

    let result = firefox_run_bridge_command("screenshot", screenshot_params, browser, ctx).await?;
    let saved = result
        .get("saved")
        .and_then(|v| v.as_str())
        .map(PathBuf::from)
        .unwrap_or(filename);

    let mut output = ToolOutput::new(format!(
        "Captured browser screenshot to {}.",
        saved.display()
    ))
    .with_title(title)
    .with_metadata(result.clone());

    if let Ok(bytes) = tokio::fs::read(&saved).await {
        output = output.with_labeled_image(
            "image/png",
            STANDARD.encode(&bytes),
            format!("browser screenshot: {}", saved.display()),
        );
        // The image is already attached. Cleanup failure must not discard it.
        if let Err(error) = tokio::fs::remove_file(&saved).await {
            crate::logging::debug(&format!(
                "Could not remove attached browser screenshot: {error}"
            ));
        }
    }

    Ok(output)
}

fn temp_screenshot_path() -> PathBuf {
    let ts = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0);
    std::env::temp_dir().join(format!("jcode-browser-{}.png", ts))
}

/// Bridge errors can contain URLs, page text and scripts. Persist only typed
/// failure categories, never arbitrary stdout/stderr or an anyhow error chain.
pub(super) fn browser_error_diagnostic(error: &anyhow::Error) -> String {
    if let Some(error) = error.downcast_ref::<std::io::Error>() {
        return format!(
            "I/O failure ({:?}, OS code {:?})",
            error.kind(),
            error.raw_os_error()
        );
    }
    if let Some(error) = error.downcast_ref::<serde_json::Error>() {
        return format!(
            "JSON failure ({:?}, line {}, column {})",
            error.classify(),
            error.line(),
            error.column()
        );
    }
    "bridge command failed (page-provided details omitted for privacy)".to_string()
}
