// Purpose: Run the interactive Google login, choose services and stage the OAuth client.
// Invariants: A new OAuth client replaces the saved one only after login succeeds.
// Outbound module/file tree:
// src/cli/login/google.rs
// ├── crates/jcode-base/src/auth/google.rs
// ├── crates/jcode-base/src/auth/google/setup.rs
// ├── crates/jcode-env/src/lib.rs
// ├── crates/jcode-telemetry-core/src/lib.rs
// ├── external: anyhow [runtime]
// ├── external: std [runtime]
// ├── src/cli/login.rs
// ├── src/cli/login/google/client_setup.rs
// └── src/cli/login/google/transactional_tests.rs
//! `jcode login google`: guided bring-your-own OAuth app setup and login.
//!
//! The setup mirrors (and goes beyond) `gog auth setup`: it automates project
//! creation and API enabling through `gcloud` when available, opens console
//! pages with the project preselected otherwise, picks up the OAuth client
//! JSON from the Downloads folder automatically, and warns about the 7-day
//! Testing-mode token expiry.

use super::*;
use auth::google::setup;
use auth::google::{GmailAccessTier, GoogleCredentials, GoogleService};

mod client_setup;
#[cfg(test)]
mod transactional_tests;

use client_setup::run_client_setup;

pub(super) async fn login_google_flow(
    no_browser: bool,
    access_tier: Option<GmailAccessTier>,
    requested_services: Option<Vec<GoogleService>>,
    force_setup: bool,
    client_json: Option<&str>,
) -> Result<()> {
    eprintln!("╔══════════════════════════════════════════╗");
    eprintln!("║       Google Integration Setup           ║");
    eprintln!("╚══════════════════════════════════════════╝\n");

    let existing = auth::google::load_tokens().ok();
    let services = match requested_services {
        Some(services) => auth::google::normalize_services(services),
        None => prompt_google_services(existing.as_ref().map(|t| t.services.as_slice()))?,
    };

    let staged = client_json
        .map(|source| import_google_client_json(source, false))
        .transpose()?;
    let have_creds = staged.or_else(|| auth::google::load_credentials().ok());
    let creds = match have_creds {
        Some(creds) if !force_setup || client_json.is_some() => {
            eprintln!(
                "✓ Google OAuth client selected ({}...)\n",
                creds.client_id.chars().take(20).collect::<String>()
            );
            creds
        }
        _ => {
            if have_creds.is_some() {
                eprintln!(
                    "Re-running setup. The OAuth client is replaced only after login succeeds.\n"
                );
            } else {
                eprintln!("No Google OAuth client yet. jcode uses your own Google Cloud app,");
                eprintln!("so your data goes straight from your machine to Google.\n");
            }
            run_client_setup(&services, no_browser)?
        }
    };

    let tier = choose_gmail_tier(&services, access_tier, existing.as_ref())?;

    eprintln!(
        "\nAuthorizing: {}",
        auth::google::describe_services(&services, tier)
    );
    eprintln!("Google will warn \"Google hasn't verified this app\". That is expected for your");
    eprintln!("own app: click Advanced, then Go to <app name>, then keep every box ticked.");
    eprintln!("\n── Logging in ──\n");

    let tokens = match auth::google::login_with_credentials(&creds, &services, tier, no_browser)
        .await
    {
        Ok(tokens) => tokens,
        Err(err) => {
            let text = format!("{err:#}");
            if text.contains("accessNotConfigured") || text.contains("has not been used") {
                eprintln!(
                    "\nAn API is not enabled yet. Enable it here, wait a minute, and retry:\n  {}",
                    setup::enable_apis_url(&services, None)
                );
            }
            return Err(err);
        }
    };

    print_summary(&services, &tokens)?;
    crate::telemetry::record_auth_success("google", "oauth");
    Ok(())
}

fn choose_gmail_tier(
    services: &[GoogleService],
    access_tier: Option<GmailAccessTier>,
    existing: Option<&auth::google::GoogleTokens>,
) -> Result<GmailAccessTier> {
    if !services.contains(&GoogleService::Gmail) {
        // Gmail scopes are not requested, so the tier is unused. Keep any
        // previous choice so re-adding Gmail later starts from it.
        return Ok(access_tier
            .or(existing.map(|t| t.tier))
            .unwrap_or(GmailAccessTier::Full));
    }
    if let Some(tier) = access_tier {
        return Ok(tier);
    }
    eprintln!("── Gmail Access Level ──\n");
    eprintln!("  [1] Full Access (recommended)");
    eprintln!("      Search, read, draft, send, and manage emails.");
    eprintln!("      Send and delete always require your confirmation.\n");
    eprintln!("  [2] Read & Draft Only");
    eprintln!("      Search, read emails, create drafts. Cannot send or delete.");
    eprintln!("      API-level restriction - impossible even if the AI tries.\n");
    let choice = prompt("Choose [1/2] (default: 1): ")?;
    Ok(match choice.as_str() {
        "" | "1" => GmailAccessTier::Full,
        "2" => GmailAccessTier::ReadOnly,
        _ => {
            eprintln!("Invalid choice, defaulting to Full Access.");
            GmailAccessTier::Full
        }
    })
}

fn print_summary(services: &[GoogleService], tokens: &auth::google::GoogleTokens) -> Result<()> {
    eprintln!("\n╔══════════════════════════════════════════╗");
    eprintln!("║  ✓ Google setup complete!                ║");
    eprintln!("╚══════════════════════════════════════════╝\n");
    if let Some(email) = &tokens.email {
        eprintln!("  Account:      {}", email);
    }
    eprintln!(
        "  Services:     {}",
        auth::google::describe_services(&tokens.services, tokens.tier)
    );
    let missing: Vec<_> = services
        .iter()
        .filter(|s| !tokens.services.contains(s))
        .map(|s| s.label())
        .collect();
    if !missing.is_empty() {
        eprintln!(
            "  Not granted:  {} (permission unticked on the consent screen)",
            missing.join(", ")
        );
    }
    eprintln!(
        "  Tokens:       {}\n",
        auth::google::tokens_path()?.display()
    );
    eprintln!("Reminder: {}", setup::PUBLISH_APP_NOTE);
    eprintln!("  {}\n", setup::audience_url(None));
    if tokens.has_service(GoogleService::Gmail) {
        eprintln!("Try asking: \"check my recent emails\" or \"search emails from ...\"");
    }
    if tokens.has_service(GoogleService::Calendar) {
        eprintln!("Try asking: \"what's on my calendar tomorrow?\" or \"remind me at 7pm to ...\"");
    }
    Ok(())
}

fn prompt(label: &str) -> Result<String> {
    eprint!("{label}");
    io::stderr().flush()?;
    let mut input = String::new();
    io::stdin().read_line(&mut input)?;
    Ok(input.trim().to_string())
}

fn pause(label: &str) -> Result<()> {
    prompt(&format!("{label} Press Enter to continue..."))?;
    Ok(())
}

pub(super) fn default_pending_google_services() -> Vec<GoogleService> {
    vec![GoogleService::Gmail]
}

/// `--google-client-json <path|auto>`: import an OAuth client JSON without
/// prompts, so an agent driving the console in a browser can hand the
/// download to jcode. Desktop clients only.
pub(super) fn import_google_client_json(source: &str, quiet: bool) -> Result<GoogleCredentials> {
    let parsed = read_google_client_json(source, &setup::default_download_dirs())?;
    if !quiet {
        eprintln!("✓ OAuth client staged until login succeeds");
    }
    Ok(parsed.credentials)
}

fn read_google_client_json(source: &str, download_dirs: &[PathBuf]) -> Result<setup::ClientJson> {
    let (path, parsed) = if source.eq_ignore_ascii_case("auto") {
        setup::find_client_json(download_dirs, None).ok_or_else(|| {
            anyhow::anyhow!(
                "No valid client_secret*.json found in Downloads. Download the OAuth client JSON \
                 from Google Cloud Console (Clients > your Desktop client > Download JSON)."
            )
        })?
    } else {
        let path = match source.strip_prefix("~/") {
            Some(rest) => jcode_env::home_dir()
                .map(|h| h.join(rest))
                .unwrap_or_else(|| PathBuf::from(source)),
            None => PathBuf::from(source),
        };
        let data = std::fs::read_to_string(&path)
            .with_context(|| format!("Could not read {}", path.display()))?;
        let parsed = setup::parse_client_json(&data)?;
        (path, parsed)
    };
    if !parsed.desktop {
        anyhow::bail!(
            "{} is a Web application client. jcode needs a Desktop app OAuth client: {}",
            path.display(),
            setup::create_client_url(parsed.project_id.as_deref())
        );
    }
    Ok(parsed)
}

/// Choose the new-login client independently of any client bound to old tokens.
pub(super) fn google_login_credentials(options: &LoginOptions) -> Result<GoogleCredentials> {
    match options.google_client_json.as_deref() {
        Some(source) => import_google_client_json(source, options.json),
        None => auth::google::load_credentials().context(
            "Google login requires an OAuth client. Use --google-client-json <path|auto> or run the interactive Google setup.",
        ),
    }
}

/// Services to authorize when the caller did not pass `--google-services`:
/// keep what is already granted, defaulting to Gmail for first-time setup.
pub(super) fn default_google_services(options: &LoginOptions) -> Vec<GoogleService> {
    options
        .google_services
        .clone()
        .or_else(|| auth::google::load_tokens().ok().map(|t| t.services))
        .map(auth::google::normalize_services)
        .filter(|services| !services.is_empty())
        .unwrap_or_else(default_pending_google_services)
}

fn prompt_google_services(existing: Option<&[GoogleService]>) -> Result<Vec<GoogleService>> {
    let default = existing
        .filter(|s| !s.is_empty())
        .map(|s| s.to_vec())
        .unwrap_or_else(|| GoogleService::ALL.to_vec());
    let default_ids = default
        .iter()
        .map(GoogleService::id)
        .collect::<Vec<_>>()
        .join(",");

    eprintln!("── Google Services ──\n");
    eprintln!("  gmail     Search, read, draft, and send email");
    eprintln!("  calendar  View and manage Google Calendar events\n");
    eprintln!("Enter a comma-separated list, or 'all'.");
    let input = prompt(&format!("Services (default: {default_ids}): "))?;
    if input.is_empty() {
        return Ok(default);
    }
    match GoogleService::parse_list(&input) {
        Ok(services) => Ok(services),
        Err(err) => {
            eprintln!("{err} Using {default_ids}.");
            Ok(default)
        }
    }
}
