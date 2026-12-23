// Purpose: Check browser identity and bridge readiness, then execute extension actions and recover slow navigation.
// Invariants: Refuse an explicit browser mismatch. Recover a timed out navigation only for an existing tab with content on the requested host.
// Outbound module/file tree:
// crates/jcode-app-core/src/tool/browser/firefox.rs
// ├── crates/jcode-app-core/src/tool/browser.rs
// ├── crates/jcode-app-core/src/tool/browser/bridge.rs
// ├── crates/jcode-app-core/src/tool/browser/output.rs
// ├── crates/jcode-app-core/src/tool/browser_request.rs
// ├── crates/jcode-base/src/browser.rs
// ├── crates/jcode-base/src/browser/launch.rs
// ├── crates/jcode-base/src/browser/readiness.rs
// ├── crates/jcode-base/src/browser/setup.rs
// ├── crates/jcode-base/src/browser_chromium_diag.rs
// ├── crates/jcode-base/src/browser_detect.rs
// ├── crates/jcode-base/src/browser_update.rs
// ├── crates/jcode-base/src/companion_client.rs
// ├── crates/jcode-logging/src/sink.rs
// ├── crates/jcode-tool-core/src/lib.rs
// ├── crates/jcode-tool-types/src/lib.rs
// ├── external: anyhow [runtime]
// ├── external: async-trait [runtime]
// ├── external: serde_json [runtime]
// ├── external: tokio [runtime]
// └── external: url [runtime]
// Inbound consuming file tree:
// crates/jcode-app-core/src/tool/browser/firefox.rs
// ├── crates/jcode-app-core/src/tool/browser.rs
// ├── crates/jcode-app-core/src/tool/browser/dispatch.rs
// ├── crates/jcode-app-core/src/tool/browser_tests/provider.rs
// └── crates/jcode-app-core/src/tool/browser_tests/targeting.rs
use super::*;

use super::{bridge::*, output::*, request::bridge_request};
pub(super) struct FirefoxBridgeProvider;

#[async_trait]
impl BrowserProvider for FirefoxBridgeProvider {
    fn id(&self) -> &'static str {
        "firefox_agent_bridge"
    }

    fn supported_browsers(&self) -> &'static [&'static str] {
        &[
            "auto", "firefox", "chrome", "chromium", "edge", "brave", "opera", "safari",
        ]
    }

    async fn status(&self, ctx: &ToolContext) -> Result<ToolOutput> {
        self.status_for(None, ctx).await
    }

    async fn setup(&self) -> Result<ToolOutput> {
        self.setup_for(None).await
    }

    async fn ensure_ready(&self) -> Result<Option<String>> {
        self.ensure_ready_for(None).await
    }

    async fn status_for(&self, browser: Option<&str>, ctx: &ToolContext) -> Result<ToolOutput> {
        let target = crate::browser::resolve_target_browser(browser)?;
        let browser_id = target.kind.id();
        Ok(attach_browser_metadata(
            firefox_status(self, &target, ctx).await?,
            self.id(),
            browser_id,
        ))
    }

    async fn setup_for(&self, browser: Option<&str>) -> Result<ToolOutput> {
        let target = crate::browser::resolve_target_browser(browser)?;
        let browser_id = target.kind.id();
        Ok(attach_browser_metadata(
            firefox_setup(self, target).await?,
            self.id(),
            browser_id,
        ))
    }

    async fn ensure_ready_for(&self, browser: Option<&str>) -> Result<Option<String>> {
        let target = crate::browser::resolve_target_browser(browser)?;
        ensure_firefox_ready(&target, browser.is_some_and(|b| b != "auto")).await
    }

    async fn execute(
        &self,
        action: &str,
        input: &BrowserInput,
        ctx: &ToolContext,
    ) -> Result<ToolOutput> {
        let browser = crate::browser::resolve_target_browser(input.browser.as_deref())
            .map(|t| t.kind.id())
            .unwrap_or("firefox");
        Ok(attach_browser_metadata(
            execute_firefox_action(self, action, input, ctx).await?,
            self.id(),
            browser,
        ))
    }
}

fn status_metadata(
    provider: &FirefoxBridgeProvider,
    status: &crate::browser::BrowserStatus,
) -> Value {
    json!({
        "setup_complete": status.setup_complete,
        "binary_installed": status.binary_installed,
        "responding": status.responding,
        "compatible": status.compatible,
        "missing_actions": status.missing_actions,
        "ready": status.ready,
        "backend": if status.binary_installed || status.setup_complete || status.ready {
            provider.id()
        } else {
            "unconfigured"
        },
        "browser": status.browser,
        "detected_via": status.detected_via,
        "connected_browser": status.connected_browser,
    })
}

/// Name of the browser that actually answers the bridge, falling back to the
/// detected target when nothing answered.
fn answering_browser_name(
    status: &crate::browser::BrowserStatus,
    target: BrowserKind,
) -> &'static str {
    status
        .connected_browser
        .as_deref()
        .and_then(BrowserKind::parse)
        .unwrap_or(target)
        .display_name()
}

async fn firefox_status(
    provider: &FirefoxBridgeProvider,
    target: &crate::browser_detect::BrowserDetection,
    _ctx: &ToolContext,
) -> Result<ToolOutput> {
    let status = crate::browser::ensure_browser_ready_noninteractive_for(target).await?;
    let mut metadata = status_metadata(provider, &status);
    let name = target.kind.display_name();
    if status.responding
        && status.connected_browser.is_some()
        && let Err(error) = ready_in_requested_browser(&status, target.kind, true)
    {
        metadata["ready"] = json!(false);
        metadata["browser_mismatch"] = json!(true);
        return Ok(ToolOutput::new(error.to_string())
            .with_title("browser status")
            .with_metadata(metadata));
    }

    if status.ready {
        let answering = answering_browser_name(&status, target.kind);
        let body = if answering == name {
            format!("Browser bridge is installed and responding in {}.", name)
        } else {
            format!(
                "Browser bridge is installed and responding in {} (jcode's detected browser is {}; actions run in {}).",
                answering, name, answering
            )
        };
        return Ok(ToolOutput::new(body)
            .with_title("browser status")
            .with_metadata(metadata));
    }

    if status.responding && !status.compatible {
        let missing = if status.missing_actions.is_empty() {
            "unknown required actions".to_string()
        } else {
            status.missing_actions.join(", ")
        };
        return Ok(ToolOutput::new(format!(
            "Browser bridge is connected, but the live {} extension is out of date and does not support required actions: {}. Use action='setup' only to repair or update the existing install. You do not need to run setup before every browser task.",
            answering_browser_name(&status, target.kind),
            missing
        ))
        .with_title("browser status")
        .with_metadata(metadata));
    }

    if status.binary_installed {
        let running = crate::browser::is_browser_running(target.kind);
        metadata["browser_running"] = json!(running);
        metadata["firefox_running"] = json!(crate::browser::is_firefox_running());
        let body = if running {
            let diagnosis = crate::browser::diagnose_silent_chromium_bridge(target.kind)
                .map(|d| format!(" {d}"))
                .unwrap_or_default();
            format!(
                "Browser bridge binaries are installed and {} is running, but the live bridge is not responding. Check that the Browser Agent Bridge extension is enabled in {} ({}).{} Use action='setup' only if you want to repair the existing install. You do not need to run setup before every browser task.",
                name,
                name,
                target.kind.extensions_page(),
                diagnosis
            )
        } else {
            format!(
                "Browser bridge binaries are installed, but {} is not running, so the bridge cannot respond. This is not a setup problem: setup is one-time. Run any normal browser action (for example action='open') and {} will be launched automatically, or start it yourself and re-check status.",
                name, name
            )
        };
        return Ok(ToolOutput::new(body)
            .with_title("browser status")
            .with_metadata(metadata));
    }

    metadata["backend"] = json!("unconfigured");
    Ok(ToolOutput::new(format!(
        "Browser bridge is not installed yet (detected browser: {}, {}). Use action='setup' only for first-time install or repair. You do not need to run setup before every browser task.",
        name,
        target.source.describe()
    ))
    .with_title("browser status")
    .with_metadata(metadata))
}

async fn firefox_setup(
    provider: &FirefoxBridgeProvider,
    target: crate::browser_detect::BrowserDetection,
) -> Result<ToolOutput> {
    let log = crate::browser::ensure_browser_setup_for(target.clone()).await?;
    let status = crate::browser::ensure_browser_ready_noninteractive_for(&target).await?;
    let title = if status.ready {
        "browser setup"
    } else {
        "browser setup (incomplete)"
    };
    let mut metadata = status_metadata(provider, &status);
    metadata["backend"] = json!(provider.id());
    Ok(ToolOutput::new(log)
        .with_title(title)
        .with_metadata(metadata))
}

async fn companion_updates_bridge() -> bool {
    tokio::task::spawn_blocking(crate::companion_client::is_running)
        .await
        .unwrap_or(false)
}

pub(super) async fn ensure_firefox_ready(
    target: &crate::browser_detect::BrowserDetection,
    explicit: bool,
) -> Result<Option<String>> {
    // A setup marker only proves that installation once completed. Always
    // verify the live bridge before launching an action because the browser or
    // the extension may have stopped or become incompatible since then.
    let name = target.kind.display_name();
    // Bridge updates are installer work that `jcode companion` does in the
    // background. Only without a companion (headless/standalone) check here,
    // still throttled to every few hours.
    let update_note = if companion_updates_bridge().await {
        None
    } else {
        crate::browser::auto_update_before_action(target.kind).await
    };
    let mut status = crate::browser::ensure_browser_ready_noninteractive_for(target).await?;
    if status.responding && status.connected_browser.is_some() {
        ready_in_requested_browser(&status, target.kind, explicit)?;
    }
    if status.ready {
        return ready_in_requested_browser(&status, target.kind, explicit)
            .map(|note| note.or(update_note));
    }

    // The most common "not responding" cause after a completed setup is that
    // the browser simply is not running. That is not a setup problem, so
    // launch it and re-check instead of steering toward one-time setup/repair.
    let mut launched = false;
    if let Some(refreshed) =
        crate::browser::try_launch_browser_for_bridge_with(&status, target.kind).await?
    {
        launched = true;
        if refreshed.responding && refreshed.connected_browser.is_some() {
            ready_in_requested_browser(&refreshed, target.kind, explicit)?;
        }
        if refreshed.ready {
            ready_in_requested_browser(&refreshed, target.kind, explicit)?;
            return Ok(Some(format!(
                "{} was not running, so it was launched automatically and the browser bridge reconnected.",
                name
            )));
        }
        status = refreshed;
    }

    let mut message = String::from(
        "Browser automation is not ready yet. Use the browser tool with action='status' to confirm current state. Only run action='setup' or `jcode browser setup` for first-time install or repair when the bridge is not already ready.\n",
    );
    if !status.binary_installed {
        message.push_str("Browser bridge binary is not installed yet.\n");
    } else if status.responding && !status.compatible {
        message.push_str(&format!(
            "Browser bridge is connected, but the live {} extension is missing required actions.",
            answering_browser_name(&status, target.kind)
        ));
        if !status.missing_actions.is_empty() {
            message.push_str(&format!(
                " Missing actions: {}.",
                status.missing_actions.join(", ")
            ));
        }
        message.push('\n');
    } else if launched {
        message.push_str(&format!("{} was not running, so it was launched automatically, but the browser bridge is still not responding. The Browser Agent Bridge extension may be disabled or missing in this {} profile. This is not fixed by re-running setup unless the extension is actually missing.\n", name, name));
    } else if crate::browser::is_browser_running(target.kind) {
        message.push_str(&format!("{} is running, but the browser bridge extension is not responding. Check that the Browser Agent Bridge extension is installed and enabled ({}). Do not re-run setup just because the bridge is silent.\n", name, target.kind.extensions_page()));
        if let Some(diagnosis) = crate::browser::diagnose_silent_chromium_bridge(target.kind) {
            message.push_str(&diagnosis);
            message.push('\n');
        }
    } else {
        message.push_str(&format!("{} is not running, so the browser bridge is not responding. Start {}, then retry the browser action. Setup is one-time and is not needed again.\n", name, name));
    }
    message.push_str(
        "Normal browser tool calls will not reopen the installer automatically anymore. Do not retry browser actions until status reports ready. Continue with another available capability; if the goal requires an external capability unavailable in this session, use capability discovery.",
    );
    anyhow::bail!(message)
}

/// When the caller explicitly asked for a browser, refuse to silently drive a
/// different one that happens to own the bridge.
pub(super) fn ready_in_requested_browser(
    status: &crate::browser::BrowserStatus,
    requested: BrowserKind,
    explicit: bool,
) -> Result<Option<String>> {
    if !explicit {
        return Ok(None);
    }
    let answering = status
        .connected_browser
        .as_deref()
        .and_then(BrowserKind::parse)
        .ok_or_else(|| anyhow::anyhow!("The browser bridge did not report a recognizable browser identity. Refusing to control an unverified browser when browser='{}' was explicitly requested.", requested.id()))?;
    if answering == requested {
        return Ok(None);
    }
    anyhow::bail!(
        "The browser bridge is currently connected to {}, not {}. Refusing to control a different browser. Check action='status' with browser='{}' and repair that browser's integration only if needed. No unrelated browsers or tabs need to be closed.",
        answering.display_name(),
        requested.display_name(),
        requested.id()
    )
}

async fn execute_firefox_action(
    _provider: &FirefoxBridgeProvider,
    action: &str,
    input: &BrowserInput,
    ctx: &ToolContext,
) -> Result<ToolOutput> {
    let (bridge_action, bridge_params, title) = bridge_request(action, input)?;
    // Several browsers can run the bridge at once; talk to the target's host.
    let browser = match crate::browser::resolve_target_browser(input.browser.as_deref()) {
        Ok(target) => Some(crate::browser::bridge_browser_name(target.kind)),
        Err(_) => None,
    };

    if bridge_action == "screenshot" {
        return screenshot_via_bridge(&bridge_params, title, browser, ctx).await;
    }

    let result =
        match firefox_run_bridge_command(&bridge_action, bridge_params.clone(), browser, ctx).await
        {
            Ok(result) => result,
            Err(error)
                if bridge_action == "navigate"
                    && format!("{error:#}").contains("Timed out waiting for page load") =>
            {
                recover_slow_navigation(&bridge_params, browser, ctx)
                    .await
                    .ok_or(error)?
            }
            Err(error) => return Err(error),
        };
    Ok(render_browser_output(action, title, result))
}

/// SaaS dashboards often keep a request open forever, so the tab never reports
/// "complete" and navigate fails after 15s even though the page rendered
/// (#1743, Zoom Marketplace). Read the page instead: if it has the requested
/// URL and content, report success with a note.
pub(super) async fn recover_slow_navigation(
    params: &Value,
    browser: Option<&str>,
    ctx: &ToolContext,
) -> Option<Value> {
    // A timed-out new-tab navigation never returned its new tab ID. The
    // session can still point at the previous tab, even on the same host.
    if params["newTab"] == true {
        return None;
    }
    let mut read = Map::new();
    read.insert("format".into(), json!("annotated"));
    if let Some(tab) = params.get("tabId") {
        read.insert("tabId".into(), tab.clone());
    }
    // This is recovery for an already failed navigation, so retain that original
    // error if the read-only fallback also fails.
    let content =
        match firefox_run_bridge_command("getContent", Value::Object(read), browser, ctx).await {
            Ok(content) => content,
            Err(error) => {
                crate::logging::debug(&format!(
                    "Slow-navigation content recovery failed: {}",
                    browser_error_diagnostic(&error)
                ));
                return None;
            }
        };
    let text = content
        .get("content")
        .and_then(|v| v.as_str())
        .unwrap_or("");
    if text.trim().is_empty() {
        return None;
    }
    // Never report the previous page as the navigation result.
    let host = |u: &str| match url::Url::parse(u) {
        Ok(url) => url.host_str().map(str::to_owned),
        Err(error) => {
            // Do not log the URL, which may contain credentials.
            crate::logging::debug(&format!(
                "Cannot verify slow-navigation destination: {error}"
            ));
            None
        }
    };
    let landed = content.get("url").and_then(|v| v.as_str()).and_then(host);
    if landed.is_none() || landed != params["url"].as_str().and_then(host) {
        return None;
    }
    Some(json!({
        "url": content.get("url").cloned().unwrap_or_else(|| params["url"].clone()),
        "content": content,
        "loadWarning": "The page did not finish loading within the timeout (it may keep network requests open), but it has rendered content, shown here. Verify the expected elements are present before acting.",
    }))
}
