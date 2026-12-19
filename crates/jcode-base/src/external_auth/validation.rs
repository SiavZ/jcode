// Purpose: Check reusable credentials for approved sources and report freshness and successful provider labels.
// Invariants: Avoid live token refresh during validation and report missing material without exposing credential values.
// Outbound module/file tree:
// crates/jcode-base/src/external_auth/validation.rs
// ├── crates/jcode-base/src/auth/claude_credential_source.rs
// ├── crates/jcode-base/src/auth/codex.rs
// ├── crates/jcode-base/src/auth/copilot.rs
// ├── crates/jcode-base/src/auth/cursor.rs
// ├── crates/jcode-base/src/auth/external.rs
// ├── crates/jcode-base/src/auth/gemini.rs
// ├── crates/jcode-base/src/external_auth.rs
// ├── crates/jcode-base/src/provider_catalog.rs
// ├── external: anyhow [runtime]
// └── external: chrono [runtime]
// Inbound consuming file tree:
// crates/jcode-base/src/external_auth/validation.rs
// ├── crates/jcode-base/src/external_auth.rs
// └── crates/jcode-base/src/external_auth/import.rs
use super::*;

/// Render a human-friendly note about how soon a token-based credential
/// expires, used to tell the user when a re-login is likely needed without
/// failing the import.
fn token_freshness_note(expires_at_ms: i64) -> String {
    let now_ms = chrono::Utc::now().timestamp_millis();
    if expires_at_ms > 0 && expires_at_ms <= now_ms {
        " The access token is expired; jcode will refresh it on first use, or run /login if that fails.".to_string()
    } else {
        String::new()
    }
}

// Import validation is intentionally *non-destructive*: it only checks that
// reusable credentials are present after trusting the source. It must NOT
// perform a live OAuth refresh, because OAuth refresh tokens are single-use --
// refreshing here would rotate (and thus burn) the source's refresh token and
// then discard the rotated result, breaking both jcode and the original tool.
// Expired tokens are still imported: they get refreshed lazily (and persisted)
// at request time, or the user is prompted to /login.

async fn validate_claude_import() -> Result<String> {
    let creds = auth::claude::load_credentials()?;
    if creds.access_token.trim().is_empty() && creds.refresh_token.trim().is_empty() {
        anyhow::bail!("Claude source did not expose a usable access or refresh token.");
    }
    Ok(format!(
        "Loaded Claude credentials.{}",
        token_freshness_note(creds.expires_at)
    ))
}

async fn validate_openai_import() -> Result<String> {
    let creds = auth::codex::load_credentials()?;
    if creds.refresh_token.trim().is_empty() {
        if creds.access_token.trim().is_empty() {
            anyhow::bail!("OpenAI source did not expose a usable token or API key.");
        }
        return Ok("Loaded OpenAI API key credentials.".to_string());
    }
    Ok(format!(
        "Loaded OpenAI OAuth credentials.{}",
        creds
            .expires_at
            .map(token_freshness_note)
            .unwrap_or_default()
    ))
}

async fn validate_gemini_import() -> Result<String> {
    let tokens = auth::gemini::load_tokens()?;
    if tokens.access_token.trim().is_empty() && tokens.refresh_token.trim().is_empty() {
        anyhow::bail!("Gemini source did not expose a usable access or refresh token.");
    }
    Ok(format!(
        "Loaded Gemini credentials.{}",
        token_freshness_note(tokens.expires_at)
    ))
}

async fn validate_antigravity_import() -> Result<String> {
    anyhow::bail!(
        "Antigravity uses the official CLI session, not imported OAuth tokens. Run `jcode login --provider antigravity` or `agy acp --login`."
    )
}

async fn validate_copilot_import() -> Result<String> {
    // Presence check only: confirm a GitHub token is readable. The
    // GitHub->Copilot exchange happens lazily at request time.
    let _github_token = auth::copilot::load_github_token()?;
    Ok("Loaded GitHub Copilot credentials.".to_string())
}

async fn validate_cursor_import() -> Result<String> {
    let has_api_key = auth::cursor::has_cursor_api_key();
    let has_auth_file = auth::cursor::has_cursor_auth_file_token();
    let has_vscdb = auth::cursor::has_cursor_vscdb_token();
    if has_api_key || has_auth_file || has_vscdb {
        Ok(format!(
            "Cursor native source loaded (api_key={}, auth_file={}, vscdb_token={}).",
            has_api_key, has_auth_file, has_vscdb
        ))
    } else {
        anyhow::bail!("Cursor source did not expose a usable auth token.")
    }
}

fn validate_shared_api_key_import(source: auth::external::ExternalAuthSource) -> Result<String> {
    let envs = auth::external::source_api_key_envs(source);
    for env_key in &envs {
        if auth::external::load_api_key_for_env(env_key).is_some() {
            return Ok(format!("Loaded API key for `{}`.", env_key));
        }
    }
    for (env_key, env_file) in crate::provider_catalog::openrouter_like_api_key_sources() {
        if crate::provider_catalog::load_api_key_from_env_or_config(&env_key, &env_file).is_some() {
            return Ok(format!("Loaded API key for `{}`.", env_key));
        }
    }
    anyhow::bail!("No reusable API key became available after import.")
}

async fn validate_shared_external_import(
    source: auth::external::ExternalAuthSource,
) -> Result<(String, Vec<(&'static str, &'static str)>)> {
    let mut details = Vec::new();
    let mut validated_labels = Vec::new();
    let mut errors = Vec::new();
    for label in auth::external::source_provider_labels(source) {
        let result = match label {
            "OpenAI/Codex" => validate_openai_import().await,
            "Claude" => validate_claude_import().await,
            "Gemini" => validate_gemini_import().await,
            "Antigravity" => validate_antigravity_import().await,
            "GitHub Copilot" => validate_copilot_import().await,
            "OpenRouter/API-key providers" => validate_shared_api_key_import(source),
            _ => continue,
        };
        match result {
            Ok(detail) => {
                details.push(detail);
                if let Some(id) = telemetry_provider_id_for_label(label) {
                    validated_labels.push((id, "import"));
                }
            }
            Err(err) => errors.push(format!("{}: {}", label, err)),
        }
    }
    if !details.is_empty() {
        return Ok((details.join(" "), validated_labels));
    }
    if errors.is_empty() {
        anyhow::bail!("Source did not contain any supported credentials.");
    }
    anyhow::bail!(errors.join("; "))
}

pub(super) async fn validate_external_auth_review_candidate(
    candidate: &ExternalAuthReviewCandidate,
) -> Result<(String, Vec<(&'static str, &'static str)>)> {
    match candidate.action {
        ExternalAuthReviewAction::SharedExternal(source) => {
            validate_shared_external_import(source).await
        }
        ExternalAuthReviewAction::CodexLegacy => Ok((
            validate_openai_import().await?,
            candidate.telemetry_auth_labels(),
        )),
        ExternalAuthReviewAction::ClaudeCode | ExternalAuthReviewAction::ClaudeCodeNative => Ok((
            validate_claude_import().await?,
            candidate.telemetry_auth_labels(),
        )),
        ExternalAuthReviewAction::GeminiCli => Ok((
            validate_gemini_import().await?,
            candidate.telemetry_auth_labels(),
        )),
        ExternalAuthReviewAction::Copilot(_) => Ok((
            validate_copilot_import().await?,
            candidate.telemetry_auth_labels(),
        )),
        ExternalAuthReviewAction::Cursor(_) => Ok((
            validate_cursor_import().await?,
            candidate.telemetry_auth_labels(),
        )),
    }
}
