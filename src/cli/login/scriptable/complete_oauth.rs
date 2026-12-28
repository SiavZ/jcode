// Purpose: Exchange a pasted callback or code for Claude, OpenAI, Gemini and Google tokens.
// Invariants: Pending state is cleared only after the credentials are saved.
// Outbound module/file tree:
// src/cli/login/scriptable/complete_oauth.rs
// ├── crates/jcode-base/src/auth/account_store.rs
// ├── crates/jcode-base/src/auth/claude.rs
// ├── crates/jcode-base/src/auth/gemini.rs
// ├── crates/jcode-base/src/auth/google.rs
// ├── crates/jcode-base/src/auth/oauth.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-telemetry-core/src/lib.rs
// ├── external: anyhow [runtime]
// └── src/cli/login/scriptable.rs
use super::*;

pub(super) async fn complete_scriptable_claude_login(
    provider_id: &str,
    options: &LoginOptions,
    input: ProvidedAuthInput,
) -> Result<LoginFlowOutcome> {
    let pending_path = pending_login_path("claude", options.flow_id.as_deref())?;
    let PendingScriptableLogin::Claude {
        account_label,
        verifier,
        redirect_uri,
    } = load_pending_login(&pending_path, "claude")?
    else {
        anyhow::bail!("Pending Claude login state is invalid.");
    };

    let raw_input = match input {
        ProvidedAuthInput::CallbackUrl(value) | ProvidedAuthInput::AuthCode(value) => value,
    };
    let selected_redirect_uri =
        auth::oauth::claude_redirect_uri_for_input(&raw_input, &redirect_uri);
    let tokens =
        auth::oauth::exchange_claude_code(&verifier, &raw_input, &selected_redirect_uri).await?;
    // Asked first: the login is never saved beside the email of the one before.
    let profile = auth::oauth::fetch_claude_login_profile(&tokens.access_token)
        .await
        .unwrap_or_else(|e| {
            crate::logging::warn(&format!(
                "Claude login [{account_label}] profile fetch failed: {e}"
            ));
            Default::default()
        });
    let profile_email = profile.email.clone();
    auth::oauth::save_claude_login(&tokens, &account_label, profile)?;
    clear_pending_login(&pending_path);
    crate::telemetry::record_auth_success(provider_id, "oauth");
    emit_scriptable_auth_success(
        options.json,
        ScriptableAuthSuccess {
            status: "authenticated",
            provider: provider_id.to_string(),
            account_label: Some(account_label.clone()),
            credentials_path: Some(auth::claude::jcode_path()?.display().to_string()),
            email: profile_email.clone(),
        },
    )?;
    if !options.json {
        eprintln!("Successfully logged in to Claude!");
        eprintln!(
            "Account '{}' stored at {}",
            auth::account_store::masked_account_name(profile_email.as_deref()),
            auth::claude::jcode_path()?.display()
        );
    }
    Ok(LoginFlowOutcome::Completed)
}

pub(super) async fn complete_scriptable_openai_device_login(
    provider_id: &str,
    options: &LoginOptions,
) -> Result<LoginFlowOutcome> {
    let pending_path = pending_login_path("openai", options.flow_id.as_deref())?;
    let PendingScriptableLogin::OpenaiDevice {
        account_label,
        device,
    } = load_pending_login(&pending_path, "openai")?
    else {
        anyhow::bail!(
            "No pending OpenAI device-code login. Start one with `jcode login --provider openai --device-code --print-auth-url`, or finish a browser login with --callback-url."
        );
    };
    let tokens = auth::oauth::finish_openai_device_login(&device).await?;
    auth::oauth::save_openai_tokens_for_account(&tokens, &account_label)?;
    clear_pending_login(&pending_path);
    crate::telemetry::record_auth_success(provider_id, "oauth_device_code");
    let credentials_path = crate::storage::jcode_dir()?.join("openai-auth.json");
    emit_scriptable_auth_success(
        options.json,
        ScriptableAuthSuccess {
            status: "authenticated",
            provider: provider_id.to_string(),
            account_label: Some(account_label.clone()),
            credentials_path: Some(credentials_path.display().to_string()),
            email: None,
        },
    )?;
    if !options.json {
        eprintln!(
            "Successfully logged in to OpenAI (account '{}').",
            auth::account_store::provider_account_name("openai", &account_label)
        );
    }
    Ok(LoginFlowOutcome::Completed)
}

pub(in crate::cli::login) async fn complete_scriptable_openai_login(
    provider_id: &str,
    options: &LoginOptions,
    input: ProvidedAuthInput,
) -> Result<LoginFlowOutcome> {
    let pending_path = pending_login_path("openai", options.flow_id.as_deref())?;
    let PendingScriptableLogin::Openai {
        account_label,
        verifier,
        state,
        redirect_uri,
    } = load_pending_login(&pending_path, "openai")?
    else {
        anyhow::bail!("Pending OpenAI login state is invalid.");
    };

    let callback_input = match input {
        ProvidedAuthInput::CallbackUrl(value) => value,
        ProvidedAuthInput::AuthCode(_) => {
            anyhow::bail!(
                "OpenAI completion requires --callback-url because state validation is required."
            )
        }
    };
    let tokens = auth::oauth::exchange_openai_callback_input(
        &verifier,
        &callback_input,
        &state,
        &redirect_uri,
    )
    .await?;
    auth::oauth::save_openai_tokens_for_account(&tokens, &account_label)?;
    clear_pending_login(&pending_path);
    crate::telemetry::record_auth_success(provider_id, "oauth");
    let credentials_path = crate::storage::jcode_dir()?.join("openai-auth.json");
    emit_scriptable_auth_success(
        options.json,
        ScriptableAuthSuccess {
            status: "authenticated",
            provider: provider_id.to_string(),
            account_label: Some(account_label.clone()),
            credentials_path: Some(credentials_path.display().to_string()),
            email: None,
        },
    )?;
    if !options.json {
        eprintln!(
            "Successfully logged in to OpenAI! Account '{}' saved to {}",
            auth::account_store::provider_account_name("openai", &account_label),
            credentials_path.display()
        );
    }
    Ok(LoginFlowOutcome::Completed)
}

pub(super) async fn complete_scriptable_gemini_login(
    provider_id: &str,
    options: &LoginOptions,
    input: ProvidedAuthInput,
) -> Result<LoginFlowOutcome> {
    let pending_path = pending_login_path("gemini", options.flow_id.as_deref())?;
    let PendingScriptableLogin::Gemini {
        verifier,
        redirect_uri,
    } = load_pending_login(&pending_path, "gemini")?
    else {
        anyhow::bail!("Pending Gemini login state is invalid.");
    };

    let auth_code = match input {
        ProvidedAuthInput::AuthCode(value) => value,
        ProvidedAuthInput::CallbackUrl(_) => {
            anyhow::bail!("Gemini completion requires --auth-code.")
        }
    };
    let tokens = auth::gemini::exchange_callback_code(&auth_code, &verifier, &redirect_uri).await?;
    clear_pending_login(&pending_path);
    crate::telemetry::record_auth_success(provider_id, "oauth");
    emit_scriptable_auth_success(
        options.json,
        ScriptableAuthSuccess {
            status: "authenticated",
            provider: provider_id.to_string(),
            account_label: None,
            credentials_path: Some(auth::gemini::tokens_path()?.display().to_string()),
            email: tokens.email.clone(),
        },
    )?;
    if !options.json {
        eprintln!("Successfully logged in to Gemini!");
        eprintln!("Tokens saved to {}", auth::gemini::tokens_path()?.display());
        if let Some(email) = tokens.email.as_deref() {
            eprintln!("Google account: {}", email);
        }
    }
    Ok(LoginFlowOutcome::Completed)
}

pub(in crate::cli::login) async fn complete_scriptable_google_login(
    provider_id: &str,
    options: &LoginOptions,
    input: ProvidedAuthInput,
) -> Result<LoginFlowOutcome> {
    let pending_path = pending_login_path("google", options.flow_id.as_deref())?;
    let PendingScriptableLogin::Google {
        verifier,
        state,
        redirect_uri,
        tier,
        services,
        credentials,
    } = load_pending_login(&pending_path, "google")?
    else {
        anyhow::bail!("Pending Google login state is invalid.");
    };

    let callback_input = match input {
        ProvidedAuthInput::CallbackUrl(value) => value,
        ProvidedAuthInput::AuthCode(_) => {
            anyhow::bail!("Google completion requires --callback-url.")
        }
    };
    anyhow::ensure!(
        options.google_client_json.is_none(),
        "--google-client-json selects a client when starting a Google login, not when completing one. Start a new flow to change clients."
    );
    let creds = match credentials {
        Some(creds) => creds,
        None => auth::google::load_credentials().context(
            "Google/Gmail completion requires the original saved OAuth client. Start a new Google login if it is no longer available.",
        )?,
    };
    let tokens = auth::google::exchange_callback_input(
        &creds,
        &verifier,
        &callback_input,
        &state,
        &redirect_uri,
        &services,
        tier,
    )
    .await?;
    clear_pending_login(&pending_path);
    crate::telemetry::record_auth_success(provider_id, "oauth");
    emit_scriptable_auth_success(
        options.json,
        ScriptableAuthSuccess {
            status: "authenticated",
            provider: provider_id.to_string(),
            account_label: None,
            credentials_path: Some(auth::google::tokens_path()?.display().to_string()),
            email: tokens.email.clone(),
        },
    )?;
    if !options.json {
        eprintln!("Successfully logged in to Google!");
        if let Some(email) = tokens.email.as_deref() {
            eprintln!("Account: {}", email);
        }
        eprintln!(
            "Services: {}",
            auth::google::describe_services(&tokens.services, tokens.tier)
        );
        eprintln!("Tokens saved to {}", auth::google::tokens_path()?.display());
    }
    Ok(LoginFlowOutcome::Completed)
}
