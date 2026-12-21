//! Purpose: Build full and fast authentication snapshots and clear hidden providers before returning them.
//! Invariants: Fast probes skip the Cursor database. Gemini availability and credential selection use the same resolution. Hidden Gemini entries retain no credential selection.
//! Outbound module/file tree:
//! crates/jcode-base/src/auth/status_probes.rs
//! ├── crates/jcode-base/src/auth/antigravity.rs
//! ├── crates/jcode-base/src/auth/azure.rs
//! ├── crates/jcode-base/src/auth/claude.rs
//! ├── crates/jcode-base/src/auth/claude_code.rs
//! ├── crates/jcode-base/src/auth/codex.rs
//! ├── crates/jcode-base/src/auth/copilot.rs
//! ├── crates/jcode-base/src/auth/cursor.rs
//! ├── crates/jcode-base/src/auth/gemini.rs
//! ├── crates/jcode-base/src/auth/google.rs
//! ├── crates/jcode-base/src/auth/grok_build.rs
//! ├── crates/jcode-base/src/auth/refresh_state.rs
//! ├── crates/jcode-base/src/auth/status_types.rs
//! ├── crates/jcode-base/src/config.rs
//! ├── crates/jcode-base/src/provider/anthropic.rs
//! ├── crates/jcode-base/src/provider/bedrock.rs
//! ├── crates/jcode-base/src/provider/openrouter.rs
//! ├── crates/jcode-base/src/provider_catalog.rs
//! ├── crates/jcode-base/src/subscription_catalog.rs
//! ├── external: anyhow [runtime]
//! ├── external: chrono [runtime]
//! ├── external: jcode_provider_core [runtime]
//! └── external: std [runtime]
//! Inbound consuming file tree:
//! crates/jcode-base/src/auth/status_probes.rs
//! ├── crates/jcode-base/src/auth/mod.rs
//! ├── crates/jcode-base/src/auth/provider_keys_1_tests.rs
//! ├── crates/jcode-base/src/auth/status_cache.rs
//! ├── crates/jcode-base/src/auth/tests.rs
//! └── crates/jcode-base/src/auth/tests/provider_status.rs
use super::{
    AuthState, AuthStatus, ProviderAuth, antigravity, claude, claude_code, codex, copilot, cursor,
    gemini, google, grok_build,
};
use std::time::Instant;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum AuthProbeMode {
    Full,
    Fast,
}

pub(super) fn build_auth_status_uncached(
    mode: AuthProbeMode,
) -> (AuthStatus, Vec<(&'static str, u128)>) {
    let mut status = AuthStatus::default();
    let mut timings = Vec::new();

    record_auth_probe_step(&mut timings, "jcode", || probe_jcode_status(&mut status));
    record_auth_probe_step(&mut timings, "anthropic", || {
        probe_anthropic_status(&mut status)
    });
    record_auth_probe_step(&mut timings, "openrouter", || {
        probe_openrouter_status(&mut status)
    });
    record_auth_probe_step(&mut timings, "azure", || probe_azure_status(&mut status));
    record_auth_probe_step(&mut timings, "bedrock", || {
        probe_bedrock_status(&mut status)
    });
    record_auth_probe_step(&mut timings, "openai", || probe_openai_status(&mut status));
    record_auth_probe_step(&mut timings, "copilot", || {
        probe_copilot_status(&mut status)
    });
    record_auth_probe_step(&mut timings, "antigravity", || {
        status.antigravity = if antigravity::official_cli_available() {
            AuthState::Available
        } else {
            AuthState::NotConfigured
        };
    });
    record_auth_probe_step(&mut timings, "gemini", || {
        // An official Gemini Developer API key is a static credential with no
        // expiry handshake, so treat its presence as immediately Available and
        // fall back to OAuth token state otherwise.
        let credential = gemini::resolved_credential();
        status.gemini_credential = Some(credential);
        status.gemini_uses_api_key = credential == jcode_provider_core::ResolvedCredential::ApiKey;
        status.gemini = if status.gemini_uses_api_key {
            AuthState::Available
        } else {
            refreshable_token_state(
                "gemini",
                gemini::load_tokens()
                    .map(|tokens| (tokens.is_expired(), tokens.refresh_token.clone())),
            )
        }
    });
    record_auth_probe_step(&mut timings, "cursor", || {
        probe_cursor_status(&mut status, mode)
    });
    record_auth_probe_step(&mut timings, "grok_build", || {
        status.grok_build = if grok_build::has_cached_login() {
            AuthState::Available
        } else {
            AuthState::NotConfigured
        }
    });
    record_auth_probe_step(&mut timings, "claude_code", || {
        status.claude_code = if claude_code::binary_available() {
            AuthState::Available
        } else {
            AuthState::NotConfigured
        }
    });
    record_auth_probe_step(&mut timings, "openai_compatible", || {
        let configured = crate::provider_catalog::openai_compatible_profiles()
            .iter()
            .copied()
            .any(crate::provider_catalog::openai_compatible_profile_is_configured);
        status.openai_compatible_any = if configured {
            AuthState::Available
        } else {
            AuthState::NotConfigured
        };
    });
    record_auth_probe_step(&mut timings, "google", || probe_google_status(&mut status));
    apply_hidden_providers(
        &mut status,
        &crate::config::config().provider.hidden_providers,
    );

    (status, timings)
}

/// Report providers listed in `[provider] hidden_providers` as not configured.
pub(super) fn apply_hidden_providers(status: &mut AuthStatus, hidden: &[String]) {
    for name in hidden {
        match name.trim().to_ascii_lowercase().as_str() {
            "jcode" => status.jcode = AuthState::NotConfigured,
            "anthropic" | "claude" => status.anthropic = ProviderAuth::default(),
            "openrouter" => status.openrouter = AuthState::NotConfigured,
            "azure" => {
                status.azure = AuthState::NotConfigured;
                status.azure_has_api_key = false;
                status.azure_uses_entra = false;
            }
            "bedrock" => status.bedrock = AuthState::NotConfigured,
            "openai" => {
                status.openai = AuthState::NotConfigured;
                status.openai_has_oauth = false;
                status.openai_oauth_state = AuthState::NotConfigured;
                status.openai_has_api_key = false;
            }
            "copilot" => {
                status.copilot = AuthState::NotConfigured;
                status.copilot_has_api_token = false;
            }
            "antigravity" => status.antigravity = AuthState::NotConfigured,
            "gemini" => {
                status.gemini = AuthState::NotConfigured;
                status.gemini_credential = None;
                status.gemini_uses_api_key = false;
            }
            "cursor" => status.cursor = AuthState::NotConfigured,
            "grok" | "grok-build" | "grok_build" => status.grok_build = AuthState::NotConfigured,
            "openai-compatible" | "openai_compatible" => {
                status.openai_compatible_any = AuthState::NotConfigured
            }
            "google" | "gmail" => {
                status.google = AuthState::NotConfigured;
                status.google_can_send = false;
            }
            _ => {}
        }
    }
}

fn record_auth_probe_step(
    timings: &mut Vec<(&'static str, u128)>,
    name: &'static str,
    probe: impl FnOnce(),
) {
    let step_start = Instant::now();
    probe();
    timings.push((name, step_start.elapsed().as_millis()));
}

/// Auth state for an OAuth credential that refreshes automatically.
///
/// A short-lived access token is *not* a broken login. Antigravity/Gemini
/// access tokens expire roughly hourly and the provider transparently
/// refreshes them on the next request, so reporting `Expired` purely because
/// the cached access token aged out makes a perfectly working provider look
/// dead in `/login`, the header, onboarding, and `jcode auth status`.
///
/// Only report `Expired` when the refresh token itself is missing or was
/// already permanently rejected (revoked / `invalid_grant`), which is the case
/// where the user genuinely has to log in again.
fn refreshable_token_state(provider_id: &str, result: anyhow::Result<(bool, String)>) -> AuthState {
    refreshable_token_state_with(result, |refresh_token| {
        crate::auth::refresh_state::refresh_token_is_known_rejected(provider_id, refresh_token)
    })
}

/// Pure decision core of [`refreshable_token_state`], with the persisted
/// "this refresh token was permanently rejected" lookup injected so it can be
/// unit tested without touching `$HOME`.
pub(super) fn refreshable_token_state_with(
    result: anyhow::Result<(bool, String)>,
    is_known_rejected: impl Fn(&str) -> bool,
) -> AuthState {
    match result {
        Ok((is_expired, refresh_token)) => {
            if !is_expired {
                return AuthState::Available;
            }
            let refresh_token = refresh_token.trim();
            if refresh_token.is_empty() || is_known_rejected(refresh_token) {
                AuthState::Expired
            } else {
                AuthState::Available
            }
        }
        Err(_) => AuthState::NotConfigured,
    }
}

fn probe_jcode_status(status: &mut AuthStatus) {
    if crate::subscription_catalog::has_credentials() {
        status.jcode = AuthState::Available;
    }
}

fn probe_anthropic_status(status: &mut AuthStatus) {
    let mut anthropic = ProviderAuth::default();

    if let Ok(creds) = claude::load_credentials() {
        let now_ms = chrono::Utc::now().timestamp_millis();
        anthropic.has_oauth = true;
        anthropic.state = refreshable_token_state(
            "claude",
            Ok((
                creds.access_token.is_empty() || creds.expires_at <= now_ms,
                creds.refresh_token,
            )),
        );
        // Record the OAuth credential's own state before the API key below can
        // mask an expired (or absent) OAuth login in the combined `state`.
        anthropic.oauth_state = anthropic.state;
    }

    // API key overrides expired OAuth.
    if crate::provider::anthropic::has_anthropic_api_key() {
        anthropic.has_api_key = true;
        anthropic.state = AuthState::Available;
    }

    status.anthropic = anthropic;
}

fn probe_openrouter_status(status: &mut AuthStatus) {
    if crate::provider::openrouter::has_openrouter_credentials() {
        status.openrouter = AuthState::Available;
    }
}

fn probe_azure_status(status: &mut AuthStatus) {
    status.azure_has_api_key = crate::auth::azure::has_api_key();
    status.azure_uses_entra = crate::auth::azure::uses_entra_id();
    if crate::auth::azure::has_configuration() {
        status.azure = AuthState::Available;
    }
}

fn probe_bedrock_status(status: &mut AuthStatus) {
    if crate::provider::bedrock::BedrockProvider::has_credentials() {
        status.bedrock = AuthState::Available;
    }
}

fn openai_api_key_configured() -> bool {
    crate::provider_catalog::load_api_key_from_env_or_config("OPENAI_API_KEY", "openai.env")
        .map(|value| !value.trim().is_empty())
        .unwrap_or(false)
}

fn probe_openai_status(status: &mut AuthStatus) {
    if let Ok(creds) = codex::load_credentials() {
        if !creds.refresh_token.is_empty() {
            status.openai_has_oauth = true;
            if let Some(expires_at) = creds.expires_at {
                let now_ms = chrono::Utc::now().timestamp_millis();
                if expires_at > now_ms {
                    status.openai = AuthState::Available;
                } else {
                    status.openai = AuthState::Expired;
                }
            } else {
                // No expiry info, assume available.
                status.openai = AuthState::Available;
            }
            // Record the OAuth credential's own state before the API key below
            // can mask an expired (or absent) OAuth login in the combined state.
            status.openai_oauth_state = status.openai;
        } else if !creds.access_token.is_empty() {
            status.openai_has_api_key = true;
            status.openai = AuthState::Available;
        }
    }

    // Fall back to env/config API key, or combine with OAuth.
    if openai_api_key_configured() {
        status.openai_has_api_key = true;
        status.openai = AuthState::Available;
    }
}

pub(super) fn copilot_auth_state_from_credentials() -> (AuthState, bool) {
    if !copilot::has_copilot_credentials_fast() {
        return (AuthState::NotConfigured, false);
    }

    if copilot::validation_failure_blocks_auto_use() {
        (AuthState::Expired, false)
    } else {
        (AuthState::Available, true)
    }
}

fn probe_copilot_status(status: &mut AuthStatus) {
    // If auth-test recently proved that the local Copilot OAuth token cannot
    // be exchanged, keep it visible as expired for diagnostics but do not let
    // startup/default-provider selection treat it as a usable API token.
    let (copilot_state, copilot_has_api_token) = copilot_auth_state_from_credentials();
    status.copilot = copilot_state;
    status.copilot_has_api_token = copilot_has_api_token;
}

fn probe_cursor_status(status: &mut AuthStatus, mode: AuthProbeMode) {
    let cursor_has_api_key = cursor::has_cursor_api_key();
    // A Cursor CLI auth.json token is only usable when it is still valid or
    // its refresh token has not already been permanently rejected. Without
    // this check an expired, unrefreshable login looked Available, so
    // failover switched to Cursor and then failed with "API key not found".
    let file_state = match cursor::load_access_token_from_env_or_file() {
        Ok(tokens) => {
            let expired = cursor::access_token_is_expired(&tokens.access_token);
            match tokens.refresh_token {
                Some(token) => refreshable_token_state("cursor", Ok((expired, token))),
                None if expired => AuthState::Expired,
                None => AuthState::Available,
            }
        }
        Err(_) => AuthState::NotConfigured,
    };
    let vscdb_ok = match mode {
        AuthProbeMode::Full => cursor::has_cursor_vscdb_token(),
        // Avoid the vscdb probe in fast UI paths.
        AuthProbeMode::Fast => false,
    };
    status.cursor = if cursor_has_api_key || vscdb_ok || file_state == AuthState::Available {
        AuthState::Available
    } else if file_state == AuthState::Expired {
        AuthState::Expired
    } else {
        AuthState::NotConfigured
    };
}

fn probe_google_status(status: &mut AuthStatus) {
    match google::load_tokens() {
        Ok(tokens) => {
            if tokens.is_expired() {
                status.google = AuthState::Expired;
            } else {
                status.google = AuthState::Available;
            }
            status.google_can_send = tokens.tier.can_send();
        }
        Err(_) => {
            status.google = AuthState::NotConfigured;
        }
    }
}
