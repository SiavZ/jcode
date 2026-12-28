// Purpose: Define OpenAI credential formats, migrate records and extract workspace and expiry claims.
// Invariants: Serialize writers on a stable sidecar lock and prefer an explicit expiry over JWT fallback.
// Outbound module/file tree:
// crates/jcode-base/src/auth/codex.rs
// ├── crates/jcode-base/src/auth/account_store.rs
// ├── crates/jcode-base/src/auth/account_store/labels.rs
// ├── crates/jcode-base/src/auth/codex/accounts.rs
// ├── crates/jcode-base/src/auth/codex/credentials.rs
// ├── crates/jcode-base/src/auth/codex_refresh_cas.rs
// ├── crates/jcode-base/src/auth/codex_replacement_tests.rs
// ├── crates/jcode-base/src/auth/codex_tests.rs
// ├── crates/jcode-base/src/config.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/storage.rs
// ├── external: anyhow [runtime]
// ├── external: base64 [runtime]
// ├── external: jcode_env [runtime]
// ├── external: serde [runtime]
// ├── external: serde_json [runtime]
// ├── external: std [runtime]
// └── external: uuid [runtime]
// Inbound consuming file tree:
// crates/jcode-base/src/auth/codex.rs
// ├── ./crates/jcode-app-core/src/{account_slot_tests.rs, serverless_client_helpers_01.rs, session_account_routes.rs}
// ├── ./crates/jcode-app-core/src/{session_accounts.rs} ./crates/jcode-app-core/src/agent/{cache_monitor.rs}
// ├── ./crates/jcode-app-core/src/agent_tests/{account_rename.rs}
// ├── ./crates/jcode-app-core/src/server/{account_startup_replay_tests.rs, account_startup_socket_tests.rs}
// ├── ./crates/jcode-app-core/src/server/{account_startup_tests.rs, credential_watch.rs, runtime_special_commands.rs}
// ├── ./crates/jcode-app-core/src/server/{runtime_ssh_accounts.rs, turn_failover.rs}
// ├── ./crates/jcode-app-core/src/server/credential_watch/{tests.rs}
// ├── ./crates/jcode-app-core/src/server/provider_control/routes/{source.rs}
// ├── ./crates/jcode-app-core/src/server/provider_control_tests/{account_invalidation.rs, account_switch.rs}
// ├── ./crates/jcode-app-core/src/serverless_client/{credential_lifecycle.rs, routing_catalog.rs}
// ├── ./crates/jcode-app-core/src/serverless_client/handoff/{vault_tests.rs}
// ├── ./crates/jcode-app-core/src/serverless_client/routing_catalog/{refresh.rs}
// ├── ./crates/jcode-app-core/src/serverless_runtime/{byok.rs}
// ├── ./crates/jcode-app-core/src/session_accounts/{metadata_tests.rs}
// ├── ./crates/jcode-base/src/account_login/{local_identity.rs} ./crates/jcode-base/src/auth/{account_control.rs}
// ├── ./crates/jcode-base/src/auth/{account_control_tests.rs, account_pin_tests.rs, account_pins.rs, account_pool.rs}
// ├── ./crates/jcode-base/src/auth/{account_pool_rename_tests.rs, account_selector_tests.rs, account_selectors.rs}
// ├── ./crates/jcode-base/src/auth/{codex_refresh_cas.rs, codex_refresh_cas_tests.rs, codex_replacement_tests.rs}
// ├── ./crates/jcode-base/src/auth/{codex_tests.rs, credential_sources.rs, mod.rs, oauth_refresh_cas_tests.rs}
// ├── ./crates/jcode-base/src/auth/{oauth_source_refresh.rs, status_detail.rs, status_lookup.rs, status_probes.rs}
// ├── ./crates/jcode-base/src/auth/account_pool/{routes.rs} ./crates/jcode-base/src/auth/account_store/{display.rs, tests.rs}
// ├── ./crates/jcode-base/src/auth/codex/{accounts.rs, credentials.rs} ./crates/jcode-base/src/auth/codex_tests/{claims.rs}
// ├── ./crates/jcode-base/src/auth/oauth/{openai_tokens.rs} ./crates/jcode-base/src/auth/oauth_tests/{basic.rs}
// ├── ./crates/jcode-base/src/auth/oauth_tests/{openai_refresh_deadline.rs} ./crates/jcode-base/src/auth/transfer/{cloud.rs}
// ├── ./crates/jcode-base/src/auth/transfer/{cloud_identity.rs, local.rs} ./crates/jcode-base/src/{detected_emails.rs}
// ├── ./crates/jcode-base/src/{external_auth.rs, sidecar_part_01_tests.rs} ./crates/jcode-base/src/external_auth/{import.rs}
// ├── ./crates/jcode-base/src/external_auth/{validation.rs} ./crates/jcode-base/src/provider/{accessors.rs}
// ├── ./crates/jcode-base/src/provider/{account_failover.rs, account_selection.rs, auth_change.rs, catalog_routes_tests.rs}
// ├── ./crates/jcode-base/src/provider/{completion.rs, multi_provider.rs}
// ├── ./crates/jcode-base/src/provider/account_failover/{exhaustion.rs}
// ├── ./crates/jcode-base/src/provider/catalog_routes/{picker.rs} ./crates/jcode-base/src/provider/models/{catalog_scope.rs}
// ├── ./crates/jcode-base/src/provider/pricing/{auth_memo.rs, tests.rs}
// ├── ./crates/jcode-base/src/provider/startup/{bootstrap.rs, session_pool.rs}
// ├── ./crates/jcode-base/src/provider/tests/{account_failover.rs, account_pins.rs, account_rotation.rs}
// ├── ./crates/jcode-base/src/provider/tests/{account_routing_pool.rs, agent_failover.rs, agent_pool_priority.rs}
// ├── ./crates/jcode-base/src/provider/tests/{auth_refresh.rs, automatic_reset.rs, catalog_subscription.rs}
// ├── ./crates/jcode-base/src/provider/tests/{credential_defaults.rs, environment.rs, fork_identity.rs, openai_credentials.rs}
// ├── ./crates/jcode-base/src/provider/tests/{pool_billing.rs, pool_targets.rs, saved_account_selection.rs, startup_pool.rs}
// ├── ./crates/jcode-base/src/provider/tests/startup_pool/{defaults.rs} ./crates/jcode-base/src/sidecar/{client.rs}
// ├── ./crates/jcode-base/src/sidecar/{transport.rs} ./crates/jcode-base/src/usage/{account_fetch.rs, account_probes.rs}
// ├── ./crates/jcode-base/src/usage/{openai_reset.rs, provider_fetch.rs, recovery.rs, saved_accounts.rs, tasks.rs}
// ├── ./crates/jcode-base/src/usage/openai_reset/{automatic.rs, tests.rs}
// ├── ./crates/jcode-base/src/usage/tests/{account_credentials.rs}
// ├── ./crates/jcode-provider-doctor/src/provider_e2e/{providers.rs}
// ├── ./crates/jcode-provider-openai-runtime/src/{account_binding.rs, account_binding_tests.rs, lib.rs, openai_credentials.rs}
// ├── ./crates/jcode-provider-openai-runtime/src/{openai_credentials_tests.rs, openai_provider_impl.rs, openai_stream_http.rs}
// ├── ./crates/jcode-provider-openai-runtime/src/{openai_stream_runtime.rs, openai_tests.rs, openai_usage_recording.rs}
// ├── ./crates/jcode-provider-openai-runtime/src/{openai_websocket_prewarm.rs, provider_setup.rs, response_endpoints.rs}
// ├── ./crates/jcode-provider-openai-runtime/src/{tenant.rs}
// ├── ./crates/jcode-provider-openai-runtime/src/account_binding_tests/{catalog_binding.rs}
// ├── ./crates/jcode-provider-openai-runtime/src/openai_provider_impl/{provider.rs}
// ├── ./crates/jcode-provider-openai-runtime/src/openai_stream_runtime/{continuation.rs, fresh.rs, handshake.rs}
// ├── ./crates/jcode-provider-openai-runtime/src/openai_stream_runtime/{http_recovery.rs, stream_runtime_tests.rs}
// ├── ./crates/jcode-provider-openai-runtime/src/openai_tests/{account_refresh.rs, catalog_tiers.rs, http_idle.rs}
// ├── ./crates/jcode-provider-openai-runtime/src/openai_tests/{models_state.rs, persistent_budget_payloads.rs}
// ├── ./crates/jcode-provider-openai-runtime/src/openai_tests/{reasoning_payloads.rs, response_endpoints.rs, socket_state.rs}
// ├── ./crates/jcode-provider-openai-runtime/src/openai_tests/{websocket_prewarm.rs}
// ├── ./crates/jcode-provider-openai-runtime/src/openai_websocket_prewarm/{tests.rs}
// ├── ./crates/jcode-tui/src/tui/app/auth/{logout.rs, openai_oauth.rs}
// ├── ./crates/jcode-tui/src/tui/app/{auth_account_commands.rs, auth_account_management.rs, auth_account_picker_input.rs}
// ├── ./crates/jcode-tui/src/tui/app/{auth_account_picker_saved_accounts.rs, auth_account_usage.rs, auth_login_exchange.rs}
// ├── ./crates/jcode-tui/src/tui/app/{completion_arguments_accounts.rs}
// ├── ./crates/jcode-tui/src/tui/app/auth_account_commands/{targets.rs}
// ├── ./crates/jcode-tui/src/tui/app/auth_account_management/{actions.rs}
// ├── ./crates/jcode-tui/src/tui/app/auth_account_picker/{account_center.rs, combined.rs, credentials.rs, providers.rs}
// ├── ./crates/jcode-tui/src/tui/app/auth_account_picker_saved_accounts/{management.rs, tables.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/commands_accounts_02/{part_01.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/commands_accounts_02/part_01/{account_actions.rs, account_overview.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/commands_accounts_02/part_01/{account_routing.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/onboarding_flow/{import_recovery.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/state_model_poke_02/{part_02.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/support_failover/{part_01.rs, part_02.rs}
// ├── ./crates/jcode-tui/src/tui/app/window_account/{local.rs} ./crates/jcode-tui/src/tui/{login_picker.rs, panel_state.rs}
// ├── ./crates/jcode-tui/src/tui/ui_header/account_router_inventory/{loading.rs} ./src/cli/args/tests/{account_pins.rs}
// ├── ./src/cli/dispatch/{login_command.rs, server_lifecycle.rs} ./src/cli/login/scriptable/{start.rs}
// ├── ./src/cli/login/{vendor_flows.rs} ./src/cli/provider_init/{oauth_consent.rs}
// └── ./src/cli/provider_init/tests/{external_auth_consent.rs} ./src/cli/startup/{provider_runtimes.rs}
use anyhow::{Context, Result};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::path::PathBuf;

const ALLOW_LEGACY_AUTH_ENV: &str = "JCODE_ALLOW_CODEX_LEGACY_AUTH";
pub const LEGACY_CODEX_AUTH_SOURCE_ID: &str = "openai_codex_auth_json";

#[derive(Debug, Clone)]
pub struct CodexCredentials {
    pub access_token: String,
    pub refresh_token: String,
    pub id_token: Option<String>,
    pub account_id: Option<String>,
    pub expires_at: Option<i64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OpenAiAccount {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub record_id: Option<String>,
    pub label: String,
    pub access_token: String,
    pub refresh_token: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id_token: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub account_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expires_at: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub email: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct JcodeOpenAiAuthFile {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub openai_accounts: Vec<OpenAiAccount>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub active_openai_account: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct LegacyAuthFile {
    tokens: Option<LegacyTokens>,
    #[serde(rename = "OPENAI_API_KEY")]
    api_key: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct LegacyTokens {
    access_token: String,
    refresh_token: String,
    id_token: Option<String>,
    account_id: Option<String>,
    expires_at: Option<i64>,
}

const ACCOUNT_LABEL_PREFIX: &str = "openai";

#[path = "codex_refresh_cas.rs"]
mod refresh_cas;
pub(super) use refresh_cas::{
    capture_refresh_account, capture_refresh_pin, commit_refresh_account,
};
fn lock_auth_file() -> Result<crate::auth::account_store::StoreLockGuard> {
    crate::auth::account_store::lock_home_store("openai-auth.json")
}

/// Set the runtime override for the active account label.
/// This allows `/accounts switch <label>` to take effect without rewriting the file.
pub fn set_active_account_override(label: Option<String>) {
    crate::auth::account_store::set_runtime_active_override(ACCOUNT_LABEL_PREFIX, label);
}

pub fn get_active_account_override() -> Option<String> {
    crate::auth::account_store::runtime_active_override(ACCOUNT_LABEL_PREFIX)
}

pub fn primary_account_label() -> String {
    crate::auth::account_store::canonical_account_label(ACCOUNT_LABEL_PREFIX, 1)
}

pub fn next_account_label() -> Result<String> {
    let auth = load_auth_file()?;
    Ok(crate::auth::account_store::next_account_label(
        ACCOUNT_LABEL_PREFIX,
        auth.openai_accounts
            .iter()
            .map(|account| account.label.as_str()),
    ))
}

pub fn login_target_label(requested: Option<&str>) -> Result<String> {
    let auth = load_auth_file()?;
    Ok(crate::auth::account_store::login_target_label(
        ACCOUNT_LABEL_PREFIX,
        requested,
        auth.active_openai_account,
        &auth.openai_accounts,
        |account| account.label.as_str(),
    ))
}

fn relabel_accounts(auth: &mut JcodeOpenAiAuthFile) -> bool {
    let outcome = crate::auth::account_store::relabel_accounts(
        ACCOUNT_LABEL_PREFIX,
        &mut auth.openai_accounts,
        &mut auth.active_openai_account,
        get_active_account_override(),
        |account| account.label.as_str(),
        |account, label| account.label = label,
    );
    if let Some(label) = outcome.canonical_override_label {
        set_active_account_override(Some(label));
    }
    outcome.changed
}

fn jcode_auth_path() -> Result<PathBuf> {
    Ok(crate::storage::jcode_dir()?.join("openai-auth.json"))
}

fn legacy_auth_path() -> Result<PathBuf> {
    crate::storage::user_home_path(".codex/auth.json")
}

pub fn legacy_auth_file_path() -> Result<PathBuf> {
    legacy_auth_path()
}

pub fn legacy_auth_allowed() -> bool {
    jcode_env::var(ALLOW_LEGACY_AUTH_ENV)
        .ok()
        .map(|value| {
            matches!(
                value.trim().to_ascii_lowercase().as_str(),
                "1" | "true" | "yes" | "on"
            )
        })
        .unwrap_or(false)
        || legacy_auth_path()
            .ok()
            .map(|path| {
                crate::config::Config::external_auth_source_allowed_for_path(
                    LEGACY_CODEX_AUTH_SOURCE_ID,
                    &path,
                )
            })
            .unwrap_or(false)
}

pub fn legacy_auth_source_exists() -> bool {
    legacy_auth_path()
        .map(|path| path.exists())
        .unwrap_or(false)
}

pub fn has_unconsented_legacy_credentials() -> bool {
    legacy_auth_source_exists() && !legacy_auth_allowed()
}

pub fn load_auth_file() -> Result<JcodeOpenAiAuthFile> {
    let _lock = lock_auth_file()?;
    load_auth_file_unlocked()
}

fn load_auth_file_unlocked() -> Result<JcodeOpenAiAuthFile> {
    let path = jcode_auth_path()?;
    let mut auth = if path.exists() {
        crate::storage::harden_secret_file_permissions(&path);
        crate::storage::read_json(&path)
            .with_context(|| format!("Could not read OpenAI credentials from {:?}", path))?
    } else {
        JcodeOpenAiAuthFile::default()
    };

    let mut migrated = false;
    for account in &mut auth.openai_accounts {
        if account.record_id.is_none() {
            account.record_id = Some(uuid::Uuid::new_v4().to_string());
            migrated = true;
        }
    }
    let relabeled = relabel_accounts(&mut auth);
    if migrated || relabeled {
        crate::logging::info(
            "Renaming OpenAI accounts to animal labels (openai-otter, openai-fox, ...)",
        );
        save_auth_file_unlocked(&auth)?;
    }

    Ok(auth)
}

pub fn save_auth_file(auth: &JcodeOpenAiAuthFile) -> Result<()> {
    let _lock = lock_auth_file()?;
    save_auth_file_unlocked(auth)
}

fn save_auth_file_unlocked(auth: &JcodeOpenAiAuthFile) -> Result<()> {
    let auth_path = jcode_auth_path()?;
    let mut clean = JcodeOpenAiAuthFile {
        openai_accounts: auth.openai_accounts.clone(),
        active_openai_account: auth.active_openai_account.clone(),
    };
    for account in &mut clean.openai_accounts {
        if account.record_id.is_none() {
            account.record_id = Some(uuid::Uuid::new_v4().to_string());
        }
    }

    crate::storage::write_json_secret(&auth_path, &clean)?;
    Ok(())
}

/// Stable identity of a stored account (see [`crate::auth::AccountPin`]).
pub fn account_identity(account: &OpenAiAccount) -> Option<String> {
    let account_id = account
        .account_id
        .clone()
        .or_else(|| account.id_token.as_deref().and_then(extract_account_id));
    let email = account
        .email
        .clone()
        .or_else(|| account.id_token.as_deref().and_then(extract_email));
    // A login email can own multiple ChatGPT workspaces/subscriptions. The
    // provider account ID identifies the workspace and survives token refresh.
    crate::auth::account_store::account_identity(None, account_id.as_deref(), "").or_else(|| {
        crate::auth::account_store::account_identity(email.as_deref(), None, &account.refresh_token)
    })
}

fn credentials_from_account(account: &OpenAiAccount) -> CodexCredentials {
    CodexCredentials {
        access_token: account.access_token.clone(),
        refresh_token: account.refresh_token.clone(),
        id_token: account.id_token.clone(),
        account_id: account
            .account_id
            .clone()
            .or_else(|| account.id_token.as_deref().and_then(extract_account_id)),
        expires_at: resolve_expires_at(account.expires_at, &account.access_token),
    }
}

fn credentials_from_legacy_tokens(tokens: &LegacyTokens) -> CodexCredentials {
    CodexCredentials {
        access_token: tokens.access_token.clone(),
        refresh_token: tokens.refresh_token.clone(),
        id_token: tokens.id_token.clone(),
        account_id: tokens
            .account_id
            .clone()
            .or_else(|| tokens.id_token.as_deref().and_then(extract_account_id)),
        expires_at: resolve_expires_at(tokens.expires_at, &tokens.access_token),
    }
}

fn account_from_credentials(
    label: &str,
    credentials: &CodexCredentials,
    email: Option<String>,
) -> OpenAiAccount {
    OpenAiAccount {
        record_id: None,
        label: label.to_string(),
        access_token: credentials.access_token.clone(),
        refresh_token: credentials.refresh_token.clone(),
        id_token: credentials.id_token.clone(),
        account_id: credentials
            .account_id
            .clone()
            .or_else(|| credentials.id_token.as_deref().and_then(extract_account_id)),
        expires_at: credentials.expires_at,
        email,
    }
}

pub fn extract_account_id(id_token: &str) -> Option<String> {
    let payload = decode_jwt_payload(id_token)?;
    let auth = payload.get("https://api.openai.com/auth")?;
    auth.get("chatgpt_account_id")?
        .as_str()
        .map(|value| value.to_string())
}

pub fn extract_email(id_token: &str) -> Option<String> {
    let payload = decode_jwt_payload(id_token)?;
    payload
        .get("email")
        .and_then(|value| value.as_str())
        .map(|value| value.to_string())
}

/// Read plan metadata as a routing hint, never as proof of authorization.
pub fn extract_subscription_type(token: &str) -> Option<String> {
    let payload = decode_jwt_payload(token)?;
    payload
        .get("https://api.openai.com/auth")?
        .get("chatgpt_plan_type")?
        .as_str()
        .map(str::trim)
        .filter(|plan| !plan.is_empty())
        .map(str::to_owned)
}

pub(crate) fn decode_jwt_payload(token: &str) -> Option<Value> {
    let payload_b64 = token.split('.').nth(1)?;
    let decoded = URL_SAFE_NO_PAD.decode(payload_b64.as_bytes()).ok()?;
    serde_json::from_slice::<Value>(&decoded).ok()
}

/// Derive an access-token expiry (epoch millis) from the JWT `exp` claim.
///
/// The Codex CLI's `auth.json` does not persist an `expires_at`; it only stores
/// the raw tokens plus a `last_refresh` timestamp. Without an expiry, jcode
/// would never *proactively* refresh an imported token and would send a stale
/// (often already-expired) access token on the first request, triggering a 401
/// and an unnecessary "token refresh needed" / re-login. The OpenAI access
/// token is a JWT whose `exp` claim tells us exactly when it dies, so we read
/// it to recover the expiry.
pub(crate) fn expires_at_from_access_token(access_token: &str) -> Option<i64> {
    let payload = decode_jwt_payload(access_token)?;
    let exp = payload.get("exp")?.as_i64()?;
    // `exp` is in seconds since epoch; the rest of jcode tracks expiry in millis.
    exp.checked_mul(1000)
}

/// Best-effort expiry for credentials: prefer an explicit `expires_at`, then
/// fall back to the access token's JWT `exp` claim.
fn resolve_expires_at(explicit: Option<i64>, access_token: &str) -> Option<i64> {
    explicit.or_else(|| expires_at_from_access_token(access_token))
}

mod accounts;
pub use accounts::*;

mod credentials;
pub use credentials::*;

#[cfg(test)]
#[path = "codex_replacement_tests.rs"]
mod replacement_tests;

#[cfg(test)]
#[path = "codex_tests.rs"]
mod tests;
