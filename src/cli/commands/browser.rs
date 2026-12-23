// Purpose: Run browser setup, status and web provider actions.
// Invariants: An unknown action prints the usage and exits with a failure.
// Outbound module/file tree:
// src/cli/commands/browser.rs
// ├── crates/jcode-base/src/browser.rs
// ├── crates/jcode-base/src/browser_detect.rs
// ├── crates/jcode-base/src/browser_safari.rs
// ├── crates/jcode-base/src/provider/chatgpt_web.rs
// ├── crates/jcode-base/src/provider/chatgpt_web_instance.rs
// ├── external: anyhow [runtime]
// └── external: std [runtime]
use anyhow::Result;

use crate::browser;

pub async fn run_browser(action: &str, requested: Option<&str>) -> Result<()> {
    match action {
        "setup" => browser::run_setup_command_for(requested).await?,
        "detect" => {
            let target = browser::resolve_target_browser(requested)?;
            println!("Browser detection");
            println!(
                "  target: {} ({})",
                target.kind.display_name(),
                target.source.describe()
            );
            match crate::browser_detect::system_default_browser_id() {
                Some(id) => println!("  system default: {}", id),
                None => println!("  system default: unknown"),
            }
            let installed: Vec<&str> = crate::browser_detect::ALL_BROWSERS
                .iter()
                .filter(|k| k.is_installed())
                .map(|k| k.id())
                .collect();
            println!(
                "  installed: {}",
                if installed.is_empty() {
                    "none detected".to_string()
                } else {
                    installed.join(", ")
                }
            );
            if let Some(saved) = browser::saved_browser_preference() {
                println!("  configured by setup: {}", saved.id());
            }
            println!("\nOverride with `jcode browser setup <browser>` or JCODE_BROWSER=<browser>.");
        }
        "status" => {
            let target = browser::resolve_target_browser(requested)?;
            let name = target.kind.display_name();
            let status = browser::ensure_browser_ready_noninteractive_for(&target).await?;
            if status.backend == "safari_applescript" {
                println!("Browser automation");
                println!("  backend: {}", status.backend);
                println!("  browser: {} ({})", status.browser, status.detected_via);
                println!("  ready: {}", status.ready);
                println!("  extension: not required");
                if status.ready {
                    println!("\nBuilt-in browser tool is ready in dedicated Safari windows.");
                } else {
                    println!("\n{}", crate::browser_safari::SETUP_HELP);
                    println!("Run `jcode browser setup safari` to check permissions.");
                }
                return Ok(());
            }
            println!("Browser automation");
            println!("  backend: {}", status.backend);
            println!("  browser: {} ({})", status.browser, status.detected_via);
            if let Some(connected) = &status.connected_browser {
                println!("  connected browser: {}", connected);
            }
            println!(
                "  binary: {}",
                if status.binary_installed {
                    "installed"
                } else {
                    "missing"
                }
            );
            println!(
                "  setup: {}",
                if status.setup_complete {
                    "complete"
                } else {
                    "not complete"
                }
            );
            println!(
                "  bridge: {}",
                if status.responding {
                    "responding"
                } else {
                    "not responding"
                }
            );
            println!(
                "  compatibility: {}",
                if status.compatible {
                    "ok"
                } else if !status.responding {
                    // Nothing answered, so there is no extension to compare.
                    "unknown (bridge not responding)"
                } else {
                    "extension/bridge mismatch"
                }
            );
            if !status.missing_actions.is_empty() {
                println!("  missing actions: {}", status.missing_actions.join(", "));
            }

            if status.ready && !browser::status_answered_by(&status, target.kind) {
                let answering = status
                    .connected_browser
                    .as_deref()
                    .unwrap_or("another browser");
                println!(
                    "\n{name} is not connected: the bridge that answered belongs to {answering}. Browser actions with browser={} will fail until {name} runs the Browser Agent Bridge extension. Run `jcode browser setup {}` to set it up.",
                    target.kind.id(),
                    target.kind.id()
                );
                if browser::is_browser_running(target.kind)
                    && let Some(diagnosis) = browser::diagnose_silent_chromium_bridge(target.kind)
                {
                    println!("{diagnosis}");
                }
            } else if status.ready {
                println!("\nBuilt-in browser tool is ready.");
            } else if status
                .connected_browser
                .as_deref()
                .is_some_and(|connected| connected != target.kind.id())
            {
                println!(
                    "\nThe bridge is answering from {}, not {}. Run `jcode browser setup {}` and enable the extension in the requested browser. Jcode will not send actions to a different browser.",
                    status.connected_browser.as_deref().unwrap_or("unknown"),
                    name,
                    target.kind.id()
                );
            } else if status.responding && !status.compatible {
                println!(
                    "\nThe browser bridge is connected, but the installed extension is out of date for this jcode build. Run `jcode browser setup` to repair or update it."
                );
            } else if status.binary_installed && !browser::is_browser_running(target.kind) {
                println!(
                    "\n{} is not running, so the bridge cannot respond. Start {} (or run a browser tool action, which launches it automatically), then re-check status. Setup is one-time and does not need to be re-run.",
                    name, name
                );
            } else if status.binary_installed {
                println!(
                    "\n{} is running, but the bridge is not responding. Check that the Browser Agent Bridge extension is enabled ({}). Run `jcode browser setup` only to repair the install.",
                    name,
                    target.kind.extensions_page()
                );
                if let Some(diagnosis) = browser::diagnose_silent_chromium_bridge(target.kind) {
                    println!("{diagnosis}");
                }
            } else {
                println!("\nRun `jcode browser setup` to install or repair it.");
            }
        }
        "chatgpt-login" => {
            use crate::provider::chatgpt_web_instance as web;
            let chrome = web::find_chrome().ok_or_else(|| {
                anyhow::anyhow!(
                    "ChatGPT web models need Google Chrome or Chromium for this system (on WSL: the Linux build inside WSL). Install one, or set JCODE_CHATGPT_WEB_CHROME"
                )
            })?;
            println!("ChatGPT web sign-in");
            println!("  browser: {}", chrome.display());
            println!("  private profile: {}", web::profile_dir()?.display());
            // Copies the session from your main browser through the bridge
            // when possible. A private sign-in window is the last resort.
            let (instance, page) = web::open_signed_in_page(web::SignIn::Interactive).await?;
            let _ = instance.close_page(&page).await;
            drop(instance);
            println!("\nSigned in. [web] models run invisibly.");
            let models = crate::provider::chatgpt_web::refresh_models().await?;
            let available: Vec<_> = models
                .iter()
                .filter(|m| m.available)
                .map(|m| m.model.as_str())
                .collect();
            println!(
                "  available: {}",
                if available.is_empty() {
                    "none".to_string()
                } else {
                    available.join(", ")
                }
            );
            web::shutdown().await;
        }
        "chatgpt-status" => {
            use crate::provider::chatgpt_web_instance as web;
            println!("ChatGPT web models");
            if !web::enabled() {
                println!("  turned off: {}", web::DISABLED_MESSAGE);
                return Ok(());
            }
            match web::find_chrome() {
                Some(chrome) => println!("  browser: {}", chrome.display()),
                None => {
                    println!(
                        "  browser: missing (install Google Chrome or Chromium, or set JCODE_CHATGPT_WEB_CHROME)"
                    );
                    return Ok(());
                }
            }
            println!("  private profile: {}", web::profile_dir()?.display());
            println!(
                "  sign-in window: {}",
                if web::display_available() {
                    "available"
                } else {
                    "no display (DISPLAY/WAYLAND_DISPLAY unset)"
                }
            );
            let access = web::signed_in_status().await;
            web::shutdown().await;
            println!(
                "  session: {}",
                match access {
                    Ok(web::PageAccess::SignedIn) => "signed in".to_string(),
                    Ok(web::PageAccess::SignedOut) =>
                        "signed out (run `jcode browser chatgpt-login`)".to_string(),
                    Ok(web::PageAccess::Loading) => "ChatGPT did not load".to_string(),
                    Err(error) => format!("error: {error:#}"),
                }
            );
        }
        other => {
            eprintln!("Unknown browser action: {}", other);
            eprintln!(
                "Available: setup [browser], status [browser], detect, chatgpt-login, chatgpt-status"
            );
            std::process::exit(1);
        }
    }
    Ok(())
}
