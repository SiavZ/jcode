// Purpose: Run the Gemini OAuth login or save a Gemini Developer API key.
// Invariants: The method menu appears only on an interactive terminal.
// Outbound module/file tree:
// src/cli/login/gemini.rs
// ├── crates/jcode-base/src/auth/gemini.rs
// ├── crates/jcode-base/src/auth/gemini/login.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-telemetry-core/src/lib.rs
// └── src/cli/login.rs
use super::*;

pub(super) async fn login_gemini_flow(no_browser: bool) -> Result<()> {
    // Offer the auth-method choice only on an interactive terminal so scripted
    // / piped invocations preserve the historical OAuth-only behavior.
    if io::stdin().is_terminal() {
        eprintln!("Gemini login. Choose an authentication method:");
        eprintln!(
            "  [1] Personal Google account / Google AI Pro or Ultra (via Antigravity, default)"
        );
        eprintln!(
            "  [2] Gemini Developer API key (Google AI Studio, generativelanguage.googleapis.com)"
        );
        eprintln!(
            "  [3] Paid Gemini Code Assist (Standard/Enterprise, needs GOOGLE_CLOUD_PROJECT)"
        );
        eprintln!();
        let choice = read_line_trimmed("Enter 1-3 [1]: ")?;
        match choice.as_str() {
            "2" => return login_gemini_api_key_flow(&LoginOptions::default()),
            "3" => {}
            _ => {
                eprintln!(
                    "Google retired Code Assist for individuals in third-party clients; using Antigravity."
                );
                eprintln!();
                return login_antigravity_flow(no_browser).await;
            }
        }
    }

    eprintln!("Starting native Gemini Code Assist login...");
    eprintln!(
        "Note: Code Assist for individuals is retired. Personal accounts should use `jcode login --provider antigravity`."
    );
    eprintln!(
        "If your student/education plan is attached to your Google account, use that account in the browser flow."
    );
    eprintln!(
        "If browser launch fails, or you pass `--no-browser`, jcode will prompt for the manual authorization code."
    );
    eprintln!(
        "Note: school / Workspace Google accounts may also require GOOGLE_CLOUD_PROJECT and GOOGLE_CLOUD_LOCATION for Code Assist entitlement checks."
    );
    eprintln!();

    let tokens = crate::auth::gemini::login(no_browser).await?;

    eprintln!("Successfully logged in to Gemini!");
    eprintln!(
        "Tokens saved to {}",
        crate::auth::gemini::tokens_path()?.display()
    );
    if let Some(email) = tokens.email.as_deref() {
        eprintln!("Google account: {}", email);
    }
    crate::telemetry::record_auth_success("gemini", "oauth");
    Ok(())
}

pub(super) fn login_gemini_api_key_flow(options: &LoginOptions) -> Result<()> {
    eprintln!("Setting up Gemini Developer API key...");
    eprintln!("Get your API key from: https://aistudio.google.com/apikey\n");
    let key = obtain_api_key(options, "Gemini")?;

    crate::auth::gemini::save_api_key(&key)?;
    eprintln!("\nSuccessfully saved Gemini Developer API key!");
    eprintln!(
        "Stored at {}",
        crate::storage::app_config_dir()?
            .join(crate::auth::gemini::GEMINI_API_KEY_ENV_FILE)
            .display()
    );
    eprintln!(
        "Provider: gemini (official Gemini Developer API, generativelanguage.googleapis.com)"
    );
    crate::telemetry::record_auth_success("gemini", "api_key");
    emit_key_login_success(
        options,
        "gemini",
        crate::auth::gemini::GEMINI_API_KEY_ENV_FILE,
    )
}
