// Purpose: Probe automation permission, create dedicated Safari windows and bind navigation receipts.
// Invariants: Never adopt user windows and require the page token and native location to agree before accepting navigation.
// Outbound module/file tree:
// crates/jcode-base/src/browser_safari.rs
// ├── crates/jcode-base/src/browser_safari/actions.rs
// ├── crates/jcode-base/src/browser_safari/navigation_tests.rs
// ├── crates/jcode-base/src/browser_safari/tests.rs
// ├── crates/jcode-env/src/lib.rs
// ├── external: anyhow [runtime]
// ├── external: macOS osascript [runtime]
// ├── external: serde_json [runtime]
// ├── external: std [runtime]
// ├── external: tokio [runtime]
// ├── external: url [runtime]
// └── external: uuid [runtime]
// Inbound consuming file tree:
// crates/jcode-base/src/browser_safari.rs
// ├── crates/jcode-app-core/src/tool/browser_safari.rs
// ├── crates/jcode-app-core/src/tool/browser_tests/provider.rs
// ├── crates/jcode-base/src/browser/readiness.rs
// ├── crates/jcode-base/src/browser/setup.rs
// ├── crates/jcode-base/src/browser_safari/actions.rs
// ├── crates/jcode-base/src/browser_safari/navigation_tests.rs
// ├── crates/jcode-base/src/browser_safari/tests.rs
// ├── crates/jcode-base/src/lib.rs
// └── src/cli/commands/browser.rs
//! Native Safari scripting without an extension or Xcode.
//! Only dedicated single-tab windows created by this process are targetable.
//! Existing user pages are never marked or adopted. Native window identity,
//! layout, URL and a nonenumerable marker on our own page guard every action.
use anyhow::{Context, Result, bail};
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    sync::OnceLock,
    time::{Duration, Instant},
};

pub const BACKEND: &str = "safari_applescript";
pub const SETUP_HELP: &str = "Explicitly enable Safari Develop > Allow JavaScript from Apple Events (or Settings > Developer > Automation). Use setup to request normal macOS Automation consent, or authorize Jcode in System Settings > Privacy & Security > Automation. Jcode never changes Safari settings. Open a normal webpage before checking status. No Xcode or extension is required.";
const MARKER: &str = "__jcode_owned_safari_session";
const READY_SENTINEL: &str = "jcode-safari-ready";
const NAVIGATION_MARKER: &str = "__jcode_owned_safari_navigation";
const PENDING_NAVIGATION_LIMIT: Duration = Duration::from_secs(30);
fn readiness_probe_response(value: &str) -> bool {
    value == READY_SENTINEL
}

#[derive(Clone)]
struct Session {
    owner: String,
    url: String,
    token: String,
    pending_navigation: Option<(String, Instant)>,
}
fn sessions() -> &'static tokio::sync::Mutex<HashMap<i64, Session>> {
    static SESSIONS: OnceLock<tokio::sync::Mutex<HashMap<i64, Session>>> = OnceLock::new();
    SESSIONS.get_or_init(Default::default)
}

const SUPPORTED_ACTIONS: &[&str] = &[
    "listTabs",
    "newSession",
    "setActiveTab",
    "getActiveTab",
    "navigate",
    "getContent",
    "getInteractables",
    "evaluate",
    "click",
    "type",
    "fillForm",
    "waitFor",
    "scroll",
    "closeTab",
];

pub fn capabilities() -> Value {
    json!({
        "supported":SUPPORTED_ACTIONS,
        "unsupported":["screenshot","listFrames","uploadFile"],
        "tab_identity":"Jcode-session-owned dedicated single-tab window ID plus owned-page token; layout or external URL/document drift invalidates handle; handles expire with this process",
        "existing_user_tabs":"metadata-only, cannot be adopted or selected",
        "events":"synthetic DOM events, not trusted native input",
        "frames":"top frame only", "extension_required":false,
        "selection":"validates dedicated session without bringing Safari to foreground",
        "snapshot":"DOM text and selector annotations, not an accessibility tree",
        "drift_recovery":"create newSession with the desired URL; never adopt a changed document, including same-URL reloads",
        "identity_limit":"Safari exposes no durable native tab ID; concurrent user tab replacement during explicitly requested navigation, including its bounded pending phase, cannot be perfectly distinguished"
    })
}

fn quote(text: &str) -> String {
    format!(
        "\"{}\"",
        text.replace('\\', "\\\\")
            .replace('"', "\\\"")
            .replace('\r', "\\r")
            .replace('\n', "\\n")
    )
}

#[cfg(test)]
type ScriptStub = Box<dyn FnMut(Option<&str>, &str) -> Result<String>>;
#[cfg(test)]
tokio::task_local! {
    static SCRIPT_STUB: std::cell::RefCell<ScriptStub>;
}

async fn run(language: Option<&str>, source: &str, timeout_ms: u64) -> Result<String> {
    #[cfg(test)]
    if let Ok(result) = SCRIPT_STUB.try_with(|stub| stub.borrow_mut()(language, source)) {
        return result;
    }
    if !cfg!(target_os = "macos") {
        bail!("Safari AppleScript is available only on macOS");
    }
    let mut cmd = jcode_env::tokio_command("/usr/bin/osascript");
    if let Some(language) = language {
        cmd.args(["-l", language]);
    }
    cmd.arg("-e")
        .arg(source)
        .stdin(std::process::Stdio::null())
        .kill_on_drop(true);
    let output = tokio::time::timeout(
        Duration::from_millis(timeout_ms.clamp(100, 30_000)),
        cmd.output(),
    )
    .await
    .context("Safari scripting timed out; the subprocess was killed, no settings were changed")??;
    if !output.status.success() {
        bail!(
            "Safari scripting failed: {}. {}",
            String::from_utf8_lossy(&output.stderr).trim(),
            SETUP_HELP
        );
    }
    Ok(String::from_utf8(output.stdout)?.trim().to_string())
}

fn permission_script(ask: bool) -> String {
    // Explicit void-pointer binding is required for NSAppleEventDescriptor.aeDesc
    // in JXA. The inferred CoreServices struct-pointer binding is incompatible.
    format!(
        "ObjC.import('Cocoa'); ObjC.bindFunction('AEDeterminePermissionToAutomateTarget',['int',['void *','unsigned int','unsigned int','bool']]); const d=$.NSAppleEventDescriptor.descriptorWithBundleIdentifier('com.apple.Safari'); $.AEDeterminePermissionToAutomateTarget(d.aeDesc, 0x2a2a2a2a, 0x2a2a2a2a, {ask});"
    )
}
async fn automation_permission(ask: bool) -> Result<i32> {
    run(
        Some("JavaScript"),
        &permission_script(ask),
        if ask { 15_000 } else { 1500 },
    )
    .await?
    .parse()
    .context("Invalid Safari Automation preflight result")
}
fn safari(body: &str) -> String {
    format!(
        "if application \"Safari\" is not running then error \"Safari is not running\"\ntell application \"Safari\"\n{body}\nend tell"
    )
}

pub async fn status() -> Result<Value> {
    let mut result = json!({"backend":BACKEND,"browser":"safari","connected_browser":null,"ready":false,"capabilities":capabilities(),"setup_help":SETUP_HELP,"javascript_permission":"unverified"});
    if !cfg!(target_os = "macos") {
        result["reason"] = json!("macOS required");
        return Ok(result);
    }
    match automation_permission(false).await {
        Ok(code) => result["automation_permission_code"] = json!(code),
        Err(error) => {
            result["reason"] = json!(error.to_string());
            return Ok(result);
        }
    }
    if result["automation_permission_code"] != 0 {
        result["reason"] =
            json!("Automation permission not granted; status never requests permission");
        return Ok(result);
    }
    // Constant-only probe reads/mutates no user page content and creates no tabs.
    let probe = safari(&format!(
        "if (count of windows) is 0 then return \"no_document\"\nreturn do JavaScript {} in current tab of front window",
        quote(&serde_json::to_string(READY_SENTINEL)?)
    ));
    match run(None, &probe, 1500).await {
        Ok(value) if readiness_probe_response(&value) => {
            result["ready"] = json!(true);
            result["connected_browser"] = json!("safari");
            result["javascript_permission"] = json!("verified by constant nonmutating probe");
        }
        Ok(value) => result["reason"] = json!(value),
        Err(error) => result["reason"] = json!(error.to_string()),
    }
    Ok(result)
}

pub async fn setup() -> Result<Value> {
    if !cfg!(target_os = "macos") {
        return status().await;
    }
    // Only explicit setup requests normal macOS consent. Never touch Safari's
    // JavaScript setting, TCC databases, defaults, or Accessibility controls.
    match automation_permission(true).await {
        Ok(0) => status().await,
        Ok(code) => Ok(
            json!({"backend":BACKEND,"browser":"safari","ready":false,"automation_permission_code":code,"setup_help":SETUP_HELP,"capabilities":capabilities()}),
        ),
        Err(error) => Ok(
            json!({"backend":BACKEND,"browser":"safari","ready":false,"reason":error.to_string(),"setup_help":SETUP_HELP,"capabilities":capabilities()}),
        ),
    }
}

fn valid_url(value: &str) -> Result<()> {
    let url = url::Url::parse(value).context("A valid absolute URL is required")?;
    if !matches!(url.scheme(), "https" | "http" | "about" | "file") {
        bail!("Unsupported Safari navigation scheme");
    }
    if value.chars().any(char::is_control) {
        bail!("URL contains control characters");
    }
    Ok(())
}
fn validate(action: &str, params: &Value) -> Result<()> {
    if !params.is_object() {
        bail!("Safari params must be an object");
    }
    if params.get("frameId").is_some_and(|v| v != 0) || params["allFrames"] == true {
        bail!("Safari AppleScript supports only the top frame; frame targeting is unsupported");
    }
    if !SUPPORTED_ACTIONS.contains(&action) {
        bail!(
            "Safari AppleScript does not support '{action}' (screenshot, frames and upload require a different provider)"
        );
    }
    if let Some(url) = params.get("url").and_then(Value::as_str) {
        valid_url(url)?;
    }
    Ok(())
}

fn window_target_script(id: i64) -> String {
    format!(
        "set targetWindow to window id {id}\nif (count of tabs of targetWindow) is not 1 then error \"Safari session layout changed; refusing stale handle. Create new_tab at the desired URL\"\nset targetTab to current tab of targetWindow"
    )
}

fn target_script(id: i64, session: &Session) -> String {
    let check = format!("String(window[{MARKER:?}]==={})", json!(session.token));
    format!(
        "{}\nif URL of targetTab is not {} then error \"Safari session URL changed; refusing stale handle. Create new_tab at the desired URL\"\nif (do JavaScript {} in targetTab) is not \"true\" then error \"Safari session document changed; refusing stale handle, including same-URL reloads. Create new_tab at the desired URL\"",
        window_target_script(id),
        quote(&session.url),
        quote(&check)
    )
}
fn marker_script(token: &str) -> String {
    format!(
        "if(!window[{MARKER:?}])Object.defineProperty(window,{MARKER:?},{{value:{token},enumerable:false}});if(window[{MARKER:?}]!=={token})throw Error('Safari ownership marker collision');'ok'",
        token = json!(token)
    )
}

fn cleanup_script(id: i64, token: &str) -> String {
    let check = format!("String(window[{MARKER:?}]==={})", json!(token));
    safari(&format!(
        "set targetWindow to window id {id}\nif (count of tabs of targetWindow) is not 1 then return \"preserved: layout changed\"\nset targetTab to current tab of targetWindow\nif (do JavaScript {} in targetTab) is not \"true\" then return \"preserved: ownership unverified\"\nclose targetWindow\nreturn \"closed: token ownership attested\"",
        quote(&check)
    ))
}
fn create_script(bootstrap: &str, token: &str) -> String {
    // Resolve the new window by the native ID set difference, never front-window
    // index. Concurrent creations make this ambiguous and are refused.
    safari(&format!(
        "set previousIDs to id of every window\nmake new document with properties {{URL:{}}}\nset currentIDs to id of every window\nset candidates to {{}}\nrepeat with candidateID in currentIDs\nset nativeID to contents of candidateID\nif nativeID is not in previousIDs then set end of candidates to nativeID\nend repeat\nif (count of candidates) is not 1 then error \"Could not identify dedicated new Safari window safely\"\nset targetID to item 1 of candidates\nset targetWindow to window id targetID\nif (count of tabs of targetWindow) is not 1 then error \"New Safari window is not single-tab\"\nset targetTab to current tab of targetWindow\nif URL of targetTab is not {} then error \"Dedicated Safari bootstrap URL changed; refusing adoption\"\ndo JavaScript {} in targetTab\nreturn ((id of targetWindow) as text) & linefeed & (URL of targetTab)",
        quote(bootstrap),
        quote(bootstrap),
        quote(&marker_script(token))
    ))
}
const LOAD_WAIT: &str = "set lastURL to URL of targetTab\nset stableReads to 0\nrepeat 300 times\ndelay 0.1\nset thisURL to URL of targetTab\nset readyState to do JavaScript \"document.readyState\" in targetTab\nif thisURL is lastURL and readyState is \"complete\" then\nset stableReads to stableReads + 1\nelse\nset stableReads to 0\nend if\nset lastURL to thisURL\nif stableReads is greater than or equal to 5 then exit repeat\nend repeat\nif stableReads is less than 5 then error \"Safari navigation did not settle before the bounded deadline\"";

fn navigation_script(target: &str, url: &str, token: &str, wait: bool) -> String {
    let settling = if wait {
        format!("delay 0.1\n{LOAD_WAIT}\n")
    } else {
        String::new()
    };
    let marker = if wait {
        format!(
            "do JavaScript {} in targetTab\n",
            quote(&marker_script(token))
        )
    } else {
        String::new()
    };
    safari(&format!(
        "{target}\nset URL of targetTab to {}\n{settling}if (count of tabs of targetWindow) is not 1 then error \"Dedicated Safari window layout changed during navigation\"\n{marker}return URL of targetTab",
        quote(url)
    ))
}

// The receipt distinguishes a retried binding from the previous same-URL document.
fn pending_navigation_js(session: &Session, nonce: &str) -> String {
    format!(
        "JSON.stringify((()=>{{const url=String(document.URL||location.href);const own=window[{MARKER:?}]==={token};if(url!==String(location.href))return {{bound:false,url}};if(!(own&&window[{NAVIGATION_MARKER:?}]==={nonce})&&own&&url==={previous})return {{bound:false,url}};{marker};Object.defineProperty(window,{NAVIGATION_MARKER:?},{{value:{nonce},enumerable:false,configurable:true}});return {{bound:true,url}};}})())",
        token = json!(session.token),
        nonce = json!(nonce),
        previous = json!(session.url),
        marker = marker_script(&session.token)
    )
}

async fn bind_pending_navigation(
    id: i64,
    session: &mut Session,
    timeout: u64,
    wait: bool,
) -> Result<()> {
    let Some((nonce, started)) = session.pending_navigation.clone() else {
        return Ok(());
    };
    let deadline =
        (Instant::now() + Duration::from_millis(timeout)).min(started + PENDING_NAVIGATION_LIMIT);
    let source = safari(&format!(
        "{}\nset response to do JavaScript {} in targetTab\nif (count of tabs of targetWindow) is not 1 then error \"Safari session layout changed during navigation\"\nreturn response & linefeed & (URL of targetTab)",
        window_target_script(id),
        quote(&pending_navigation_js(session, &nonce))
    ));
    loop {
        let remaining = deadline.saturating_duration_since(Instant::now());
        anyhow::ensure!(
            !remaining.is_zero(),
            "Safari navigation is still pending; retry wait or create new_tab"
        );
        let value = run(None, &source, remaining.as_millis() as u64).await?;
        let (response, actual_url) = value
            .rsplit_once('\n')
            .context("Safari omitted pending navigation URL receipt")?;
        let receipt: Value = serde_json::from_str(response)?;
        if receipt["bound"]
            .as_bool()
            .context("Safari omitted navigation ownership receipt")?
        {
            anyhow::ensure!(
                receipt["url"].as_str() == Some(actual_url),
                "Safari document changed during navigation attestation"
            );
            valid_url(actual_url)?;
            session.url = actual_url.to_owned();
            session.pending_navigation = None;
            return Ok(());
        }
        anyhow::ensure!(
            wait,
            "Safari navigation is still pending; use wait or retry before page actions"
        );
        tokio::time::sleep(remaining.min(Duration::from_millis(50))).await;
    }
}

async fn create(owner: &str, params: &Value, timeout: u64) -> Result<Value> {
    let url = params
        .get("url")
        .and_then(Value::as_str)
        .unwrap_or("about:blank");
    valid_url(url)?;
    let token = uuid::Uuid::new_v4().to_string();
    let bootstrap = format!("about:blank#jcode-safari-{token}");
    let identity = run(None, &create_script(&bootstrap, &token), timeout).await.with_context(|| format!("New Safari window ownership could not be attested. A blank bootstrap window at {bootstrap} may have been left intact; no unverified window will be closed"))?;
    let (id, initial_url) = identity
        .split_once('\n')
        .context("Safari omitted new window identity")?;
    if initial_url != bootstrap {
        bail!(
            "Safari bootstrap URL changed before initialization; refusing to adopt or close the window"
        );
    }
    let id: i64 = id.parse().context("Invalid Safari window ID")?;
    let bootstrap_session = Session {
        owner: owner.into(),
        url: bootstrap,
        token: token.clone(),
        pending_navigation: None,
    };
    let target = target_script(id, &bootstrap_session);
    let wait = params["wait"].as_bool().unwrap_or(true);
    let pending = (!wait).then(|| (uuid::Uuid::new_v4().to_string(), Instant::now()));
    let initialize = navigation_script(&target, url, &token, wait);
    match run(None, &initialize, timeout).await {
        Ok(actual_url) => {
            sessions().lock().await.insert(
                id,
                Session {
                    owner: owner.into(),
                    url: if wait {
                        actual_url.clone()
                    } else {
                        bootstrap_session.url
                    },
                    token,
                    pending_navigation: pending,
                },
            );
            let mut result = json!({"tabId":id,"windowId":id,"url":if wait { actual_url } else { url.to_owned() }});
            if !wait {
                result["pending"] = json!(true);
            }
            Ok(result)
        }
        Err(error) => {
            // Attest token ownership, not merely URL equality. If permission
            // or identity is unavailable, leave the window intact.
            let cleanup = run(None, &cleanup_script(id, &token), 1500).await;
            bail!(
                "Failed to initialize dedicated Safari window {id}: {error}. Cleanup result: {}",
                cleanup.unwrap_or_else(|_| {
                    "ownership/permission unavailable; window left intact to protect user tabs"
                        .into()
                })
            );
        }
    }
}

mod actions;
pub use actions::request_for;
#[cfg(test)]
use actions::{action_script, own_tabs, owned_session};

#[cfg(test)]
#[path = "browser_safari/navigation_tests.rs"]
mod navigation_tests;
#[cfg(test)]
#[path = "browser_safari/tests.rs"]
mod tests;
