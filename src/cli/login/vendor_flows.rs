// Purpose: Run the Grok, Jcode, OpenAI, Cursor and Antigravity logins and open the browser.
// Invariants: A suppressed browser is never opened.
// Outbound module/file tree:
// src/cli/login/vendor_flows.rs
// ├── crates/jcode-base/src/auth/account_store.rs
// ├── crates/jcode-base/src/auth/antigravity.rs
// ├── crates/jcode-base/src/auth/codex.rs
// ├── crates/jcode-base/src/auth/grok_build.rs
// ├── crates/jcode-base/src/auth/mod.rs
// ├── crates/jcode-base/src/auth/oauth.rs
// ├── crates/jcode-base/src/provider/mod.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-telemetry-core/src/lib.rs
// ├── external: jcode_device [runtime]
// ├── external: open [runtime]
// └── src/cli/login.rs
use super::*;

/// Native xAI OAuth device flow with the Grok CLI client id. Tokens are stored
/// in the Grok CLI credential store (`$GROK_HOME/auth.json`), so an existing
/// `grok login` is reused and this login is visible to the Grok CLI too.
pub(super) async fn login_grok_build_flow(no_browser: bool) -> Result<()> {
    let client = crate::provider::shared_http_client();
    let authorization = crate::auth::grok_build::initiate_device_login(&client).await?;
    let url = authorization
        .verification_uri_complete
        .as_deref()
        .unwrap_or(&authorization.verification_uri);
    eprintln!("\nGrok Build login (xAI)");
    eprintln!("  Open: {url}");
    eprintln!("  Code: {}\n", authorization.user_code);
    maybe_open_browser(url, no_browser);
    eprintln!("Waiting for authorization...");
    crate::auth::grok_build::complete_device_login(&client, &authorization).await?;
    eprintln!("Grok Build login complete.");
    Ok(())
}

pub(super) async fn login_jcode_flow(no_browser: bool) -> Result<()> {
    eprintln!("Starting jcode subscription sign-in...");
    let _ = jcode_device::login_jcode_device_flow(no_browser).await?;
    Ok(())
}

pub(crate) async fn run_jcode_account_login(no_browser: bool) -> Result<()> {
    login_jcode_flow(no_browser).await
}

pub(super) async fn login_openai_flow(
    requested_label: Option<&str>,
    no_browser: bool,
) -> Result<()> {
    let label = auth::codex::login_target_label(requested_label)?;
    eprintln!("Logging in to OpenAI/Codex...");
    let tokens = auth::oauth::login_openai(no_browser).await?;
    auth::oauth::save_openai_tokens_for_account(&tokens, &label)?;
    eprintln!(
        "Successfully logged in to OpenAI! Account '{}' saved to {}",
        auth::account_store::provider_account_name("openai", &label),
        crate::storage::jcode_dir()?
            .join("openai-auth.json")
            .display()
    );
    crate::telemetry::record_auth_success("openai", "oauth");
    Ok(())
}

pub(super) fn login_cursor_flow(options: &LoginOptions) -> Result<()> {
    eprintln!("Starting Cursor API key setup...");

    eprintln!("Get your API key from: https://cursor.com/settings");
    eprintln!("(Dashboard > Integrations > User API Keys)\n");
    let key = obtain_api_key(options, "Cursor")?;

    save_named_api_key("cursor.env", "CURSOR_API_KEY", &key)?;
    crate::auth::AuthStatus::invalidate_cache();
    eprintln!("\nSuccessfully saved Cursor API key!");
    eprintln!(
        "Stored at {}",
        crate::storage::app_config_dir()?
            .join("cursor.env")
            .display()
    );
    eprintln!("jcode will use the native Cursor HTTPS transport.");
    crate::telemetry::record_auth_success("cursor", "api_key");
    emit_key_login_success(options, "cursor", "cursor.env")
}

pub(super) async fn login_antigravity_flow(no_browser: bool) -> Result<()> {
    eprintln!("Starting official Antigravity CLI login...");
    crate::auth::antigravity::login_official_cli(no_browser).await?;
    crate::telemetry::record_auth_success("antigravity", "official_cli");
    Ok(())
}

pub(super) fn maybe_open_browser(target: &str, no_browser: bool) -> bool {
    if crate::auth::browser_suppressed(no_browser) {
        false
    } else {
        open::that(target).is_ok()
    }
}
