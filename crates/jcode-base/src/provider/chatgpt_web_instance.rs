// Purpose: Manage the private browser, user-initiated sign-in, access checks and owned page operations.
// Invariants: Serialize instance replacement and interactive sign-in. Background requests cannot open sign-in windows and loading alone never proves sign-out.
// Outbound module/file tree:
// crates/jcode-base/src/provider/chatgpt_web_instance.rs
// ├── crates/jcode-base/src/bus.rs
// ├── crates/jcode-base/src/config.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/provider/chatgpt_web_instance/chrome.rs
// ├── crates/jcode-base/src/provider/chatgpt_web_instance/process.rs
// ├── crates/jcode-base/src/provider/chatgpt_web_instance/session.rs
// ├── crates/jcode-base/src/provider/chatgpt_web_instance_profile_tests.rs
// ├── crates/jcode-base/src/provider/chatgpt_web_instance_tests.rs
// ├── crates/jcode-base/src/provider/chatgpt_web_stream.js
// ├── crates/jcode-base/src/provider/chatgpt_web_ui.js
// ├── external: anyhow [runtime]
// ├── external: serde_json [runtime]
// ├── external: std [runtime]
// └── external: tokio [runtime]
// Inbound consuming file tree:
// crates/jcode-base/src/provider/chatgpt_web_instance.rs
// ├── crates/jcode-app-core/src/server/runtime_ssh_accounts.rs
// ├── crates/jcode-base/src/provider/catalog_refresh.rs
// ├── crates/jcode-base/src/provider/chatgpt_web.rs
// ├── crates/jcode-base/src/provider/chatgpt_web_instance_profile_tests.rs
// ├── crates/jcode-base/src/provider/chatgpt_web_instance_tests.rs
// ├── crates/jcode-base/src/provider/chatgpt_web_tests.rs
// ├── crates/jcode-base/src/provider/mod.rs
// ├── crates/jcode-provider-openai-runtime/src/chatgpt_web.rs
// ├── crates/jcode-provider-openai-runtime/src/chatgpt_web/page.rs
// ├── crates/jcode-provider-openai-runtime/src/chatgpt_web/turn.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_catalog_prefetch.rs
// └── src/cli/commands/browser.rs
//! Private, invisible Chrome instance for ChatGPT web turns.
//!
//! Prompts never run in the user's own browser. jcode keeps a dedicated
//! profile under its data directory (`~/.jcode/chatgpt-web/profile` by
//! default) and drives a headless Chrome or Chromium over the DevTools pipe.
//! A visible window opens only when ChatGPT is signed out, so the user can
//! sign in. jcode closes it and continues headless.
//!
//! Portable by design: no TCP ports, no browser extension, no particular
//! browser vendor or install path. Works on Linux, macOS and WSL2 (WSLg or any
//! X11/Wayland display for the sign-in window). On WSL the Linux build of
//! Chrome or Chromium is required, Windows browsers are never driven.

use anyhow::{Context, Result};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::Duration;
use tokio::sync::{Mutex, oneshot};

pub const CHATGPT_WEB_URL: &str = "https://chatgpt.com/?temporary-chat=true";
const SIGN_IN_TIMEOUT: Duration = Duration::from_secs(10 * 60);
const PAGE_ACCESS_TIMEOUT: Duration = Duration::from_secs(45);

/// What a freshly loaded ChatGPT page shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PageAccess {
    SignedIn,
    SignedOut,
    Loading,
}

/// Classifies [`ACCESS_PROBE_SCRIPT`] output. The composer and the model
/// picker together prove a usable signed-in session. Visible Log in or Sign up
/// buttons on a loaded page mean signed out.
pub fn classify_access(probe: &Value) -> PageAccess {
    let flag = |key: &str| probe.get(key).and_then(Value::as_bool) == Some(true);
    if flag("composer") && flag("picker") && !flag("login") {
        PageAccess::SignedIn
    } else if flag("login") && flag("ready") {
        PageAccess::SignedOut
    } else {
        PageAccess::Loading
    }
}

pub const ACCESS_PROBE_SCRIPT: &str = r#"(() => {
  const visible = e => !!e && e.getClientRects().length > 0;
  return {
    ready: document.readyState === 'complete',
    composer: !!document.querySelector('[contenteditable=true][data-composer-markdown], [contenteditable=true][aria-label="Chat with ChatGPT"]'),
    picker: Array.from(document.querySelectorAll('button[aria-label="Select ChatGPT model"]')).some(visible),
    login: Array.from(document.querySelectorAll('button,a')).some(e => visible(e) && /^(log in|sign up)$/i.test((e.innerText || '').trim()))
  };
})()"#;

mod chrome;
mod process;
mod session;
use chrome::*;
pub use chrome::{chrome_args, display_available, find_chrome, profile_dir};
pub use process::{Cdp, Instance, Page};
use session::SIGN_IN_URL;
pub use session::{
    EXPORT_SESSION_SCRIPT, ExportedSession, export_session_from_main_browser, import_session,
};

/// Shared browser DOM logic, also used by the OpenAI browser runtime.
pub const UI_SCRIPT: &str = concat!(
    include_str!("chatgpt_web_stream.js"),
    "\n",
    include_str!("chatgpt_web_ui.js")
);

static INSTANCE: std::sync::LazyLock<Mutex<Option<Instance>>> =
    std::sync::LazyLock::new(|| Mutex::new(None));
static SIGN_IN: std::sync::LazyLock<Mutex<()>> = std::sync::LazyLock::new(|| Mutex::new(()));
static LAST_USED: std::sync::LazyLock<std::sync::Mutex<tokio::time::Instant>> =
    std::sync::LazyLock::new(|| std::sync::Mutex::new(tokio::time::Instant::now()));
static IDLE_REAPER: std::sync::Once = std::sync::Once::new();
/// The hidden browser exits after this long without ChatGPT web activity.
const IDLE_SHUTDOWN: Duration = Duration::from_secs(10 * 60);

fn touch() {
    *LAST_USED.lock().unwrap_or_else(|e| e.into_inner()) = tokio::time::Instant::now();
}

fn start_idle_reaper() {
    IDLE_REAPER.call_once(|| {
        tokio::spawn(async {
            loop {
                tokio::time::sleep(Duration::from_millis(500)).await;
                let idle = LAST_USED
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .elapsed();
                let wanted = profile_dir().is_ok_and(|profile| handoff_requested(&profile));
                if idle < IDLE_SHUTDOWN && !wanted {
                    continue;
                }
                // Only stop an instance nobody is using right now. A busy
                // instance keeps the profile until its turn is done.
                if let Ok(mut guard) = INSTANCE.try_lock()
                    && let Some(instance) = guard.take()
                {
                    instance.shutdown().await;
                    crate::logging::info(if wanted {
                        "Handed the private ChatGPT web browser to another jcode process"
                    } else {
                        "Stopped the idle private ChatGPT web browser"
                    });
                }
            }
        });
    });
}

/// Whether the user opted in to ChatGPT `[web]` models. Off by default, so
/// jcode never starts a browser the user did not ask for.
pub fn enabled() -> bool {
    crate::config::config().provider.chatgpt_web_enabled
}

pub const DISABLED_MESSAGE: &str = "ChatGPT web models are turned off. Turn them on with `/accounts openai web on` (or set `chatgpt_web_enabled = true` under [provider] in config.toml)";

/// Saves the opt-in, refreshes model lists, and stops a running private
/// browser when turning it off.
pub fn set_enabled(enabled: bool) -> Result<()> {
    crate::config::Config::set_chatgpt_web_enabled(enabled)?;
    crate::config::Config::invalidate_cache();
    crate::bus::Bus::global().publish_models_updated();
    if !enabled && let Ok(runtime) = tokio::runtime::Handle::try_current() {
        runtime.spawn(shutdown());
    }
    Ok(())
}

/// Every browser launch goes through here, so the opt-in gates all of them.
fn require_chrome() -> Result<PathBuf> {
    anyhow::ensure!(enabled(), DISABLED_MESSAGE);
    find_chrome().context(
        "ChatGPT web models run in a private, invisible Chrome. Install Google Chrome or Chromium for this system (on WSL: the Linux build inside WSL), or set JCODE_CHATGPT_WEB_CHROME to its executable",
    )
}

/// Exclusive access to the headless instance, starting it if needed.
pub async fn headless() -> Result<tokio::sync::MappedMutexGuard<'static, Instance>> {
    let mut guard = INSTANCE.lock().await;
    if guard
        .as_ref()
        .is_some_and(|instance| instance.cdp.is_closed() || !instance.headless)
        && let Some(instance) = guard.take()
    {
        instance.shutdown().await;
    }
    if guard.is_none() {
        *guard = Some(Instance::launch(&require_chrome()?, &profile_dir()?, true).await?);
        start_idle_reaper();
    }
    touch();
    Ok(tokio::sync::MutexGuard::map(guard, |instance| {
        instance.as_mut().expect("instance was just started")
    }))
}

/// Polls a page until ChatGPT shows a signed-in or signed-out state.
pub async fn wait_for_access(instance: &Instance, page: &Page, timeout: Duration) -> PageAccess {
    let deadline = tokio::time::Instant::now() + timeout;
    loop {
        let access = instance
            .evaluate(page, ACCESS_PROBE_SCRIPT)
            .await
            .map(|probe| classify_access(&probe))
            .unwrap_or(PageAccess::Loading);
        if access != PageAccess::Loading || tokio::time::Instant::now() >= deadline {
            return access;
        }
        tokio::time::sleep(Duration::from_millis(500)).await;
    }
}

/// Opens one visible window on the private profile so the user can sign in
/// to ChatGPT, waits until the session works, then closes it. The headless
/// instance stops first because Chrome allows one process per profile.
pub async fn sign_in_interactively() -> Result<()> {
    anyhow::ensure!(
        display_available(),
        "ChatGPT web needs a one-time sign-in, but no display is available for the sign-in window. Run `jcode browser chatgpt-login` from a desktop session (WSLg, X11 or Wayland)"
    );
    let _only_one_window = SIGN_IN.lock().await;
    if let Some(instance) = INSTANCE.lock().await.take() {
        instance.shutdown().await;
    }
    crate::logging::info("ChatGPT web is signed out: opening a visible sign-in window");
    let visible = Instance::launch(&require_chrome()?, &profile_dir()?, false).await?;
    let result = async {
        let page = visible.open_page(SIGN_IN_URL).await?;
        let deadline = tokio::time::Instant::now() + SIGN_IN_TIMEOUT;
        loop {
            let probe = visible
                .evaluate(&page, ACCESS_PROBE_SCRIPT)
                .await
                .unwrap_or(Value::Null);
            if classify_access(&probe) == PageAccess::SignedIn {
                return Ok(());
            }
            anyhow::ensure!(
                !visible.cdp.is_closed(),
                "The ChatGPT sign-in window was closed before sign-in finished"
            );
            anyhow::ensure!(
                tokio::time::Instant::now() < deadline,
                "ChatGPT sign-in was not finished within 10 minutes"
            );
            tokio::time::sleep(Duration::from_secs(1)).await;
        }
    }
    .await;
    visible.shutdown().await;
    crate::logging::info(&format!(
        "ChatGPT web sign-in window closed ({})",
        if result.is_ok() {
            "signed in"
        } else {
            "not signed in"
        }
    ));
    result
}

/// Whether a signed-out page may open the visible sign-in window.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SignIn {
    /// A user-initiated chat turn or explicit refresh.
    Interactive,
    /// Background catalog refresh. Never shows a window or opens a tab.
    Never,
}

/// Signs the private instance in by copying the session from the user's main
/// browser. Returns `false` when no connected bridge is available.
async fn sign_in_from_main_browser() -> Result<bool> {
    let Some(session) = export_session_from_main_browser().await? else {
        return Ok(false);
    };
    let instance = headless().await?;
    import_session(&instance, &session).await?;
    crate::logging::info(
        "Copied the ChatGPT session from the main browser into jcode's private browser",
    );
    Ok(true)
}

/// A timeout cannot prove sign-out, so it must never trigger cookie replacement.
fn ensure_page_loaded(access: PageAccess) -> Result<()> {
    anyhow::ensure!(
        access != PageAccess::Loading,
        "ChatGPT did not finish loading in jcode's private browser within {} seconds (it may be showing a Cloudflare check). Run `jcode browser chatgpt-login` to sign in in a visible window.",
        PAGE_ACCESS_TIMEOUT.as_secs()
    );
    Ok(())
}

/// Opens an owned, signed-in Temporary Chat page in the invisible instance.
/// When signed out and the caller is interactive, first copies the session
/// from the user's main browser through the bridge (a short-lived tab there),
/// and only if that is impossible shows the private sign-in window once.
pub async fn open_signed_in_page(
    sign_in: SignIn,
) -> Result<(tokio::sync::MappedMutexGuard<'static, Instance>, Page)> {
    let mut imported = false;
    let mut shown_window = false;
    loop {
        let instance = headless().await?;
        let page = instance.open_page(CHATGPT_WEB_URL).await?;
        let access = wait_for_access(&instance, &page, PAGE_ACCESS_TIMEOUT).await;
        if access == PageAccess::SignedIn {
            return Ok((instance, page));
        }
        let _ = instance.close_page(&page).await;
        drop(instance);
        ensure_page_loaded(access)?;
        // The copy opens a tab in the user's browser; background work never does.
        if !imported && sign_in == SignIn::Interactive {
            imported = true;
            match sign_in_from_main_browser().await {
                Ok(true) => continue,
                Ok(false) => {}
                Err(error) => crate::logging::info(&format!(
                    "Could not copy the ChatGPT session from the main browser: {error:#}"
                )),
            }
        }
        if sign_in == SignIn::Interactive && !shown_window {
            shown_window = true;
            sign_in_interactively().await?;
            continue;
        }
        anyhow::bail!(
            "ChatGPT is signed out. Sign in to chatgpt.com in your browser (with the jcode browser bridge connected), or run `jcode browser chatgpt-login`"
        );
    }
}

/// Reports whether the private profile is signed in, without showing anything.
pub async fn signed_in_status() -> Result<PageAccess> {
    let instance = headless().await?;
    let page = instance.open_page(CHATGPT_WEB_URL).await?;
    let access = wait_for_access(&instance, &page, PAGE_ACCESS_TIMEOUT).await;
    let _ = instance.close_page(&page).await;
    Ok(access)
}

/// Runs one `chatgpt_web_ui.js` operation on an owned page.
pub async fn ui_request(instance: &Instance, page: &Page, request: &Value) -> Result<Value> {
    let op = request
        .get("op")
        .and_then(Value::as_str)
        .unwrap_or("unknown");
    let script = format!(
        "(async () => {{ const request={request};\n{} }})()",
        UI_SCRIPT
    );
    instance
        .evaluate(page, &script)
        .await
        .with_context(|| format!("ChatGPT UI step '{op}'"))
}

/// Stops the private instance.
pub async fn shutdown() {
    if let Some(instance) = INSTANCE.lock().await.take() {
        instance.shutdown().await;
    }
}

#[cfg(test)]
#[path = "chatgpt_web_instance_profile_tests.rs"]
mod profile_tests;

#[cfg(test)]
#[path = "chatgpt_web_instance_tests.rs"]
mod tests;
