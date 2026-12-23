// Purpose: Select Safari or the extension bridge and route status, setup, direct actions and handoffs.
// Invariants: Reject disabled handoffs and unsafe macOS targets before setup. Bind a new task tab only from returned metadata.
// Outbound module/file tree:
// crates/jcode-app-core/src/tool/browser/dispatch.rs
// ├── crates/jcode-app-core/src/tool/browser.rs
// ├── crates/jcode-app-core/src/tool/browser/bridge.rs
// ├── crates/jcode-app-core/src/tool/browser/firefox.rs
// ├── crates/jcode-app-core/src/tool/browser_fast.rs
// ├── crates/jcode-app-core/src/tool/browser_jev.rs
// ├── crates/jcode-app-core/src/tool/browser_request.rs
// ├── crates/jcode-app-core/src/tool/browser_safari.rs
// ├── crates/jcode-base/src/browser.rs
// ├── crates/jcode-base/src/browser_detect.rs
// ├── crates/jcode-base/src/jev.rs
// ├── crates/jcode-tool-core/src/lib.rs
// ├── crates/jcode-tool-types/src/lib.rs
// ├── external: anyhow [runtime]
// ├── external: async-trait [runtime]
// └── external: serde_json [runtime]
// Inbound consuming file tree:
// crates/jcode-app-core/src/tool/browser/dispatch.rs
// ├── crates/jcode-app-core/src/tool/browser.rs
// ├── crates/jcode-app-core/src/tool/browser_fast_live_tests.rs
// ├── crates/jcode-app-core/src/tool/browser_live_1743_tests.rs
// ├── crates/jcode-app-core/src/tool/browser_macos_live_tests.rs
// ├── crates/jcode-app-core/src/tool/browser_task_contract_tests.rs
// ├── crates/jcode-app-core/src/tool/browser_tests.rs
// ├── crates/jcode-app-core/src/tool/browser_tests/provider.rs
// └── crates/jcode-app-core/src/tool/browser_tests/targeting.rs
use super::firefox::FirefoxBridgeProvider;
use super::*;
#[cfg(target_os = "macos")]
use super::{bridge::require_safe_macos_bridge_command, request::bridge_request};

static SAFARI_PROVIDER: safari_provider::SafariProvider = safari_provider::SafariProvider;

pub(super) static FIREFOX_PROVIDER: FirefoxBridgeProvider = FirefoxBridgeProvider;

#[async_trait]
impl Tool for BrowserTool {
    fn name(&self) -> &str {
        "browser"
    }

    fn description(&self) -> &str {
        browser_tool_description_text()
    }

    fn parameters_schema(&self) -> Value {
        browser_schema()
    }

    async fn execute(&self, input: Value, ctx: ToolContext) -> Result<ToolOutput> {
        let mut params: BrowserInput = serde_json::from_value(input)?;
        if params.action == "handoff" && browser_handoff_disabled() {
            anyhow::bail!(
                "Browser handoff is disabled. Use direct browser actions instead. To opt in, set [tools] browser_handoff = true in ~/.jcode/config.toml or JCODE_BROWSER_HANDOFF=1. JCODE_BROWSER_HANDOFF_DISABLED=1 overrides opt-in."
            );
        }
        let provider = resolve_provider(params.browser.as_deref())?;

        #[cfg(target_os = "macos")]
        if provider.id() == "firefox_agent_bridge"
            && !matches!(params.action.as_str(), "status" | "setup")
        {
            // Deny before readiness probes, setup or any native-host dispatch.
            let (action, scope) = if params.action == "handoff" {
                let mut scope = json!({"tabId": params.tab_id});
                if let Some(window_id) = params.window_id {
                    scope["windowId"] = json!(window_id);
                }
                ("getContent".to_string(), scope)
            } else {
                let (action, scope, _) = bridge_request(&params.action, &params)?;
                (action, scope)
            };
            let scope = if scope.is_null() { json!({}) } else { scope };
            require_safe_macos_bridge_command(&action, &scope)?;
        }

        match params.action.as_str() {
            "status" => provider.status_for(params.browser.as_deref(), &ctx).await,
            "setup" => provider.setup_for(params.browser.as_deref()).await,
            "handoff" => {
                prepare_handoff_tab(provider, &mut params, &ctx).await?;
                handoff(provider, &params, &ctx).await
            }
            other => {
                let setup_message = provider.ensure_ready_for(params.browser.as_deref()).await?;
                let output = provider.execute(other, &params, &ctx).await?;
                Ok(match setup_message {
                    Some(message) if !message.is_empty() => prepend_setup_message(output, &message),
                    _ => output,
                })
            }
        }
    }
}

/// Create and bind the task tab before Jev observes anything. Never carry an
/// old tab/frame target into a newly created tab, even if the caller supplied it.
pub(super) async fn prepare_handoff_tab(
    provider: &dyn BrowserProvider,
    input: &mut BrowserInput,
    ctx: &ToolContext,
) -> Result<()> {
    let create = input.new_tab == Some(true)
        || (input.tab_id.is_none() && input.url.is_some() && input.new_tab != Some(false));
    if !create {
        return Ok(());
    }
    anyhow::ensure!(
        input
            .goal
            .as_deref()
            .is_some_and(|goal| !goal.trim().is_empty()),
        "handoff requires a non-empty goal before opening a task tab"
    );
    provider.ensure_ready_for(input.browser.as_deref()).await?;
    let creation = BrowserInput {
        action: "new_tab".into(),
        browser: input.browser.clone(),
        url: input.url.clone(),
        window_id: input.window_id,
        timeout_ms: input.timeout_ms,
        ..Default::default()
    };
    let output = provider.execute("new_tab", &creation, ctx).await?;
    bind_created_handoff_tab(input, output.metadata.as_ref())
}

pub(super) fn bind_created_handoff_tab(
    input: &mut BrowserInput,
    result: Option<&Value>,
) -> Result<()> {
    let result =
        result.context("New browser tab returned no metadata; refusing to use an old tab")?;
    let tab_id = result["tabId"]
        .as_i64()
        .context("New browser tab returned no tabId; refusing to use an old tab")?;
    input.tab_id = Some(tab_id);
    input.window_id = result["windowId"].as_i64();
    input.frame_id = Some(0);
    input.all_frames = Some(false);
    input.new_tab = Some(false);
    Ok(())
}

pub(super) fn prepend_setup_message(mut output: ToolOutput, message: &str) -> ToolOutput {
    output.output = format!("{}\n\n{}", message, output.output);
    if output.title.is_none() {
        output.title = Some("browser".to_string());
    }

    let mut metadata = match output.metadata.take() {
        Some(Value::Object(map)) => map,
        Some(other) => {
            let mut map = Map::new();
            map.insert("result".into(), other);
            map
        }
        None => Map::new(),
    };
    metadata.insert("setup_ran".into(), json!(true));
    output.metadata = Some(Value::Object(metadata));
    output
}

pub(super) fn resolve_provider(browser: Option<&str>) -> Result<&'static dyn BrowserProvider> {
    let browser = browser.unwrap_or("auto");
    if browser == "safari"
        || (browser == "auto"
            && crate::browser::resolve_target_browser(None)
                .is_ok_and(|target| target.kind == BrowserKind::Safari))
    {
        return Ok(&SAFARI_PROVIDER);
    }
    if FIREFOX_PROVIDER.supported_browsers().contains(&browser) {
        return Ok(&FIREFOX_PROVIDER);
    }

    anyhow::bail!(
        "Unknown browser '{}'. Supported: {}.",
        browser,
        FIREFOX_PROVIDER.supported_browsers().join(", ")
    )
}

async fn handoff(
    provider: &dyn BrowserProvider,
    input: &BrowserInput,
    ctx: &ToolContext,
) -> Result<ToolOutput> {
    match browser_fast::JevTransport::new() {
        Ok(transport) => {
            let mut output = browser_fast::run(provider, &transport, input, ctx).await?;
            if let Some(metadata) = output.metadata.as_mut() {
                metadata["decision_provider"] = json!(transport.provider_name());
                output.output = serde_json::to_string(metadata)?;
            }
            Ok(output)
        }
        Err(error) => Ok(browser_fast::outcome(
            "hand_back",
            &format!(
                "The fast browser agent (handoff) is unavailable: {error}. The browser itself still works: complete this task with direct browser actions (snapshot, click, type, open) in the same tab."
            ),
            &[],
            &Value::Null,
            &crate::jev::browser_jev_model_label(),
            Some("direct_actions"),
        )),
    }
}
