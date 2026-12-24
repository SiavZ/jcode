// Purpose: Create the auth URL or device code and save the pending login.
// Invariants: The pending state is saved before the prompt is printed.
// Outbound module/file tree:
// src/cli/login/scriptable/start.rs
// ├── crates/jcode-base/src/auth/claude.rs
// ├── crates/jcode-base/src/auth/codex.rs
// ├── crates/jcode-base/src/auth/copilot.rs
// ├── crates/jcode-base/src/auth/gemini.rs
// ├── crates/jcode-base/src/auth/google.rs
// ├── crates/jcode-base/src/auth/mod.rs
// ├── crates/jcode-base/src/auth/muse.rs
// ├── crates/jcode-base/src/auth/oauth.rs
// ├── crates/jcode-base/src/provider/mod.rs
// ├── crates/jcode-base/src/provider_catalog.rs
// ├── crates/jcode-terminal-prompt/src/lib.rs
// ├── external: anyhow [runtime]
// ├── src/cli/login/copilot_host.rs
// └── src/cli/login/scriptable.rs
use super::*;

pub(in crate::cli::login) async fn start_scriptable_login(
    provider: LoginProviderDescriptor,
    account_label: Option<&str>,
    options: &LoginOptions,
) -> Result<LoginFlowOutcome> {
    let (pending, auth_url, input_kind, user_code, expires_at_ms) = match provider.target {
        LoginProviderTarget::Claude => {
            let label = auth::claude::login_target_label(account_label)?;
            let (verifier, challenge) = auth::oauth::generate_pkce_public();
            let redirect_uri = auth::oauth::claude::REDIRECT_URI.to_string();
            let auth_url = auth::oauth::claude_auth_url(&redirect_uri, &challenge, &verifier);
            (
                PendingScriptableLogin::Claude {
                    account_label: label,
                    verifier,
                    redirect_uri,
                },
                auth_url,
                "auth_code_or_callback_url",
                None,
                PendingScriptableLogin::Claude {
                    account_label: String::new(),
                    verifier: String::new(),
                    redirect_uri: String::new(),
                }
                .default_expires_at_ms(),
            )
        }
        LoginProviderTarget::OpenAi if options.device_code => {
            let label = auth::codex::login_target_label(account_label)?;
            let device = auth::oauth::start_openai_device_login().await?;
            let auth_url = device.verification_url.clone();
            let user_code = device.user_code.clone();
            let expires_at_ms = device.expires_at_ms;
            (
                PendingScriptableLogin::OpenaiDevice {
                    account_label: label,
                    device,
                },
                auth_url,
                "complete",
                Some(user_code),
                expires_at_ms,
            )
        }
        LoginProviderTarget::OpenAi => {
            let label = auth::codex::login_target_label(account_label)?;
            let (verifier, challenge) = auth::oauth::generate_pkce_public();
            let state = auth::oauth::generate_state_public();
            let redirect_uri = auth::oauth::openai::default_redirect_uri();
            let auth_url = auth::oauth::openai_auth_url_with_prompt(
                &redirect_uri,
                &challenge,
                &state,
                Some("login"),
            );
            (
                PendingScriptableLogin::Openai {
                    account_label: label,
                    verifier,
                    state,
                    redirect_uri,
                },
                auth_url,
                "callback_url",
                None,
                PendingScriptableLogin::Openai {
                    account_label: String::new(),
                    verifier: String::new(),
                    state: String::new(),
                    redirect_uri: String::new(),
                }
                .default_expires_at_ms(),
            )
        }
        LoginProviderTarget::Gemini => {
            let (verifier, challenge) = auth::oauth::generate_pkce_public();
            let state = auth::oauth::generate_state_public();
            let redirect_uri = auth::gemini::GEMINI_MANUAL_REDIRECT_URI.to_string();
            let auth_url = auth::gemini::build_manual_auth_url(&redirect_uri, &challenge, &state)?;
            (
                PendingScriptableLogin::Gemini {
                    verifier,
                    redirect_uri,
                },
                auth_url,
                "auth_code",
                None,
                PendingScriptableLogin::Gemini {
                    verifier: String::new(),
                    redirect_uri: String::new(),
                }
                .default_expires_at_ms(),
            )
        }
        LoginProviderTarget::Antigravity => {
            anyhow::bail!(
                "Antigravity ACP does not support --print-auth-url or scriptable OAuth completion. Run `jcode login --provider antigravity` or `agy acp --login` interactively."
            )
        }
        LoginProviderTarget::Google => {
            let creds = google_login_credentials(options)?;
            let tier = options
                .google_access_tier
                .unwrap_or(auth::google::GmailAccessTier::Full);
            let services = default_google_services(options);
            let (verifier, challenge) = auth::oauth::generate_pkce_public();
            let state = auth::oauth::generate_state_public();
            let redirect_uri = format!("http://127.0.0.1:{}", auth::google::DEFAULT_PORT);
            let auth_url = auth::google::build_auth_url(
                &creds,
                &services,
                tier,
                &redirect_uri,
                &challenge,
                &state,
            );
            (
                PendingScriptableLogin::Google {
                    verifier,
                    state,
                    redirect_uri,
                    tier,
                    services: services.clone(),
                    credentials: Some(creds),
                },
                auth_url,
                "callback_url",
                None,
                PendingScriptableLogin::Google {
                    verifier: String::new(),
                    state: String::new(),
                    redirect_uri: String::new(),
                    tier,
                    services,
                    credentials: None,
                }
                .default_expires_at_ms(),
            )
        }
        LoginProviderTarget::Copilot => {
            let client = crate::provider::shared_http_client();
            let login = super::super::copilot_host::login_state(options, false)?;
            let device_resp =
                auth::copilot::initiate_device_flow_with_endpoints(&client, &login.endpoints()?)
                    .await?;
            (
                PendingScriptableLogin::Copilot {
                    login: Some(login),
                    device_code: device_resp.device_code.clone(),
                    user_code: device_resp.user_code.clone(),
                    verification_uri: device_resp.verification_uri.clone(),
                    interval: device_resp.interval,
                },
                device_resp.verification_uri,
                "complete",
                Some(device_resp.user_code),
                current_time_ms() + (device_resp.expires_in as i64 * 1000),
            )
        }
        LoginProviderTarget::OpenAiCompatible(profile)
            if profile.id == crate::provider_catalog::MUSE_SUBSCRIPTION_PROFILE.id =>
        {
            crate::auth::muse::ensure_enabled()?;
            if !options.json {
                eprintln!("{}", crate::auth::muse::experimental_warning_message());
            }
            let client = crate::auth::muse::http_client()?;
            let challenge = crate::auth::muse::begin_login(&client).await?;
            let auth_url = challenge
                .verification_uri_complete
                .clone()
                .unwrap_or_else(|| challenge.verification_uri.clone());
            let interval = u64::try_from(challenge.interval).unwrap_or(5).max(1);
            let expires_in_ms = i64::try_from(challenge.expires_in).unwrap_or(1800).max(60) * 1000;
            (
                PendingScriptableLogin::MuseSubscription {
                    device_code: challenge.device_code.clone(),
                    user_code: challenge.user_code.clone(),
                    verification_uri: challenge.verification_uri.clone(),
                    interval,
                },
                auth_url,
                "complete",
                Some(challenge.user_code),
                current_time_ms() + expires_in_ms,
            )
        }
        _ => {
            anyhow::bail!(
                "`--print-auth-url` is currently supported for: claude, openai, gemini, google, copilot, muse-subscription."
            )
        }
    };

    let pending_path = pending.pending_path(options.flow_id.as_deref())?;
    cleanup_stale_pending_login_files()?;
    let record = PendingScriptableLoginRecord {
        expires_at_ms,
        login: pending,
    };
    persist_pending_login(&pending_path, &record, options.flow_id.is_some())?;
    emit_scriptable_auth_prompt(
        provider.id,
        &auth_url,
        input_kind,
        &pending_path,
        user_code.as_deref(),
        expires_at_ms,
        options.json,
        options.flow_id.as_deref(),
    )?;
    // Browserless CLI login routes here rather than through the interactive
    // provider functions. Keep stdout machine-readable and never add a QR to
    // JSON output, but offer it on stderr for human-readable headless login.
    if !options.json
        && let Some(qr) = jcode_terminal_prompt::qr::indented_section(
            &auth_url,
            "Scan this QR on another device to sign in:",
            "    ",
            auth::browser_suppressed(options.no_browser),
        )
    {
        eprintln!("{qr}");
    }
    Ok(LoginFlowOutcome::Deferred)
}
