// Purpose: Define account and grant records, parse Claude Code credentials and expose the Claude account operations.
// Invariants: Skip private proof state in generic serialization and require an absolute Claude configuration override.
// Outbound module/file tree:
// crates/jcode-base/src/auth/claude.rs
// ├── crates/jcode-base/src/auth/claude/accounts.rs
// ├── crates/jcode-base/src/auth/claude/external.rs
// ├── crates/jcode-base/src/auth/claude_credential_source.rs
// ├── crates/jcode-base/src/auth/claude_external_refresh.rs
// ├── crates/jcode-base/src/auth/claude_native_selection.rs
// ├── crates/jcode-base/src/auth/claude_refresh_cas.rs
// ├── crates/jcode-base/src/auth/claude_replacement.rs
// ├── crates/jcode-base/src/auth/claude_replacement_tests.rs
// ├── crates/jcode-base/src/auth/claude_saved_grants.rs
// ├── crates/jcode-base/src/auth/claude_source_store.rs
// ├── crates/jcode-base/src/auth/claude_tests.rs
// ├── crates/jcode-base/src/storage.rs
// ├── external: anyhow [runtime]
// ├── external: chrono [runtime]
// ├── external: jcode_env [runtime]
// ├── external: jcode_provider_core [runtime]
// ├── external: serde [runtime]
// ├── external: serde_json [runtime]
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-base/src/auth/claude.rs
// ├── ./crates/jcode-app-core/src/agent/{cache_monitor.rs} ./crates/jcode-app-core/src/agent_tests/{account_rename.rs}
// ├── ./crates/jcode-app-core/src/agent_tests/{session_accounts.rs}
// ├── ./crates/jcode-app-core/src/agent_tests/session_accounts/{identity.rs}
// ├── ./crates/jcode-app-core/src/server/{account_startup_cli_tests.rs, account_startup_replay_tests.rs}
// ├── ./crates/jcode-app-core/src/server/{account_startup_tests.rs, credential_watch.rs, runtime_special_commands.rs}
// ├── ./crates/jcode-app-core/src/server/{runtime_ssh_accounts.rs, session_accounts_tests.rs, turn_failover.rs}
// ├── ./crates/jcode-app-core/src/server/{turn_failover_instance_tests.rs}
// ├── ./crates/jcode-app-core/src/server/credential_watch/{tests.rs}
// ├── ./crates/jcode-app-core/src/server/provider_control/routes/{source.rs}
// ├── ./crates/jcode-app-core/src/server/provider_control_tests/{account_invalidation.rs, account_switch.rs}
// ├── ./crates/jcode-app-core/src/server/session_accounts_tests/{pinning.rs}
// ├── ./crates/jcode-app-core/src/serverless_client/{credential_lifecycle.rs}
// ├── ./crates/jcode-app-core/src/serverless_client/routing_catalog/{refresh.rs}
// ├── ./crates/jcode-app-core/src/{serverless_client_helpers_01.rs, session_account_routes.rs, session_accounts.rs}
// ├── ./crates/jcode-base/src/auth/{account_control.rs, account_control_tests.rs, account_pin_tests.rs, account_pins.rs}
// ├── ./crates/jcode-base/src/auth/{account_pool.rs, account_pool_rename_tests.rs, account_selector_tests.rs}
// ├── ./crates/jcode-base/src/auth/{account_selectors.rs, claude_cli_completion.rs, claude_credential_source.rs}
// ├── ./crates/jcode-base/src/auth/{claude_external_binding.rs, claude_external_refresh.rs}
// ├── ./crates/jcode-base/src/auth/{claude_grant_store_part_1_tests.rs, claude_native_selection.rs}
// ├── ./crates/jcode-base/src/auth/{claude_publication_tests.rs, claude_refresh_cas.rs, claude_refresh_transaction_tests.rs}
// ├── ./crates/jcode-base/src/auth/{claude_replacement.rs, claude_replacement_tests.rs, claude_saved_grants.rs}
// ├── ./crates/jcode-base/src/auth/{claude_saved_grants_tests.rs, claude_source_store.rs, claude_tests.rs}
// ├── ./crates/jcode-base/src/auth/{credential_sources.rs, external.rs, mod.rs, oauth.rs, oauth_source_refresh.rs}
// ├── ./crates/jcode-base/src/auth/{provider_keys_1_tests.rs, status_detail.rs, status_lookup.rs, status_probes.rs}
// ├── ./crates/jcode-base/src/auth/account_pool/{routes.rs} ./crates/jcode-base/src/auth/account_store/{display.rs, tests.rs}
// ├── ./crates/jcode-base/src/auth/claude/{accounts.rs, external.rs}
// ├── ./crates/jcode-base/src/auth/claude_cli_completion/{validation.rs}
// ├── ./crates/jcode-base/src/auth/claude_tests/{external.rs} ./crates/jcode-base/src/auth/oauth/{claude_profile.rs}
// ├── ./crates/jcode-base/src/auth/oauth/{claude_records.rs, claude_tokens.rs}
// ├── ./crates/jcode-base/src/auth/oauth_tests/{basic.rs} ./crates/jcode-base/src/auth/oauth_tests/flow/{refresh.rs}
// ├── ./crates/jcode-base/src/auth/transfer/{cloud.rs, local.rs} ./crates/jcode-base/src/auth/transfer/cloud/{import.rs}
// ├── ./crates/jcode-base/src/{external_auth.rs, sidecar_part_01_tests.rs} ./crates/jcode-base/src/external_auth/{import.rs}
// ├── ./crates/jcode-base/src/external_auth/{rerun_safety_tests.rs} ./crates/jcode-base/src/provider/{accessors.rs}
// ├── ./crates/jcode-base/src/provider/{account_failover.rs, account_selection.rs, auth_change.rs}
// ├── ./crates/jcode-base/src/provider/{catalog_routes_claude_code.rs, completion.rs, multi_provider.rs, routing.rs}
// ├── ./crates/jcode-base/src/provider/{runtime_switch.rs} ./crates/jcode-base/src/provider/account_failover/{exhaustion.rs}
// ├── ./crates/jcode-base/src/provider/catalog_routes/{full.rs, picker.rs}
// ├── ./crates/jcode-base/src/provider/models/{availability.rs, catalog_scope.rs, catalog_updates.rs}
// ├── ./crates/jcode-base/src/provider/pricing/{auth_memo.rs, tests.rs}
// ├── ./crates/jcode-base/src/provider/startup/{bootstrap.rs, refresh.rs, session_pool.rs}
// ├── ./crates/jcode-base/src/provider/tests/{account_exhaustion.rs, account_failover.rs, account_pins.rs}
// ├── ./crates/jcode-base/src/provider/tests/{account_rotation.rs, anthropic_scopes.rs, auth_refresh.rs}
// ├── ./crates/jcode-base/src/provider/tests/{catalog_subscription.rs, claude_code.rs, credential_defaults.rs, environment.rs}
// ├── ./crates/jcode-base/src/provider/tests/{fork_identity.rs, pool_billing.rs, startup_pool.rs}
// ├── ./crates/jcode-base/src/provider/tests/startup_pool/{defaults.rs} ./crates/jcode-base/src/sidecar/{client.rs}
// ├── ./crates/jcode-base/src/sidecar/{response_helpers.rs, transport.rs} ./crates/jcode-base/src/usage/{accessors.rs}
// ├── ./crates/jcode-base/src/usage/{account_fetch.rs, account_probes.rs, anthropic_fetch.rs, anthropic_reset.rs}
// ├── ./crates/jcode-base/src/usage/{anthropic_response.rs, cache_snapshot_tests.rs, claude_refresh_source_tests.rs}
// ├── ./crates/jcode-base/src/usage/{credential_cache_tests.rs, flight_tests.rs, recovery.rs, saved_accounts.rs, tasks.rs}
// ├── ./crates/jcode-base/src/usage/tests/{accounts.rs} ./crates/jcode-tui/src/tui/app/auth/{claude_oauth.rs, login_input.rs}
// ├── ./crates/jcode-tui/src/tui/app/auth/{logout.rs} ./crates/jcode-tui/src/tui/app/{auth_account_commands.rs}
// ├── ./crates/jcode-tui/src/tui/app/{auth_account_management.rs, auth_account_picker_inline_claude.rs}
// ├── ./crates/jcode-tui/src/tui/app/{auth_account_picker_input.rs, auth_account_picker_saved_accounts.rs}
// ├── ./crates/jcode-tui/src/tui/app/{auth_account_usage.rs, auth_claude_cli.rs, auth_login_exchange.rs}
// ├── ./crates/jcode-tui/src/tui/app/{completion_arguments_accounts.rs}
// ├── ./crates/jcode-tui/src/tui/app/auth_account_commands/{targets.rs}
// ├── ./crates/jcode-tui/src/tui/app/auth_account_management/{actions.rs}
// ├── ./crates/jcode-tui/src/tui/app/auth_account_picker/{account_center.rs, combined.rs, credentials.rs}
// ├── ./crates/jcode-tui/src/tui/app/auth_account_picker_saved_accounts/{management.rs, tables.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/commands_accounts_02/{part_01.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/commands_accounts_02/part_01/{account_actions.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/state_model_poke_02/part_01/{command_catalog.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/support_failover/{part_01.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/{window_accounts_local.rs}
// ├── ./crates/jcode-tui/src/tui/app/tests/window_accounts_local/{account_preview.rs}
// ├── ./crates/jcode-tui/src/tui/ui_header/account_router_inventory/{loading.rs} ./src/cli/args/tests/{account_pins.rs}
// ├── ./src/cli/dispatch/{login_command.rs, server_lifecycle.rs} ./src/cli/{login.rs}
// ├── ./src/cli/login/scriptable/{complete_oauth.rs, start.rs} ./src/cli/login/tests/{claude_code_reuse.rs}
// ├── ./src/cli/login/tests/{claude_identity.rs} ./src/cli/provider_init/{oauth_consent.rs}
// └── ./src/cli/provider_init/tests/{external_auth_consent.rs}
use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::PathBuf;

pub const CLAUDE_CODE_AUTH_SOURCE_ID: &str = "claude_code_credentials";
pub const OPENCODE_AUTH_SOURCE_ID: &str = "opencode_anthropic_auth";
/// Source id used to remember that the user approved importing Claude Code's
/// native credentials (macOS Keychain item or `CLAUDE_CODE_OAUTH_TOKEN`). These
/// have no stable on-disk path, so they are tracked as a source-level trust
/// rather than a path-bound one.
pub const CLAUDE_CODE_NATIVE_AUTH_SOURCE_ID: &str = "claude_code_native_credentials";

/// macOS login Keychain service name used by Claude Code (v2.1+) to store its
/// OAuth credentials. The stored secret is a JSON blob with `accessToken`,
/// `refreshToken`, and `expiresAt`.
const CLAUDE_CODE_KEYCHAIN_SERVICE: &str = "Claude Code-credentials";

/// Environment variable Claude Code reads its OAuth token from (set by
/// `claude setup-token`, and prioritized by Claude Code over the Keychain).
const CLAUDE_CODE_OAUTH_TOKEN_ENV: &str = "CLAUDE_CODE_OAUTH_TOKEN";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExternalClaudeAuthSource {
    ClaudeCode,
    OpenCode,
}

impl ExternalClaudeAuthSource {
    pub fn source_id(self) -> &'static str {
        match self {
            Self::ClaudeCode => CLAUDE_CODE_AUTH_SOURCE_ID,
            Self::OpenCode => OPENCODE_AUTH_SOURCE_ID,
        }
    }

    pub fn display_name(self) -> &'static str {
        match self {
            Self::ClaudeCode => "Claude Code",
            Self::OpenCode => "OpenCode",
        }
    }

    pub fn path(self) -> Result<PathBuf> {
        match self {
            Self::ClaudeCode => claude_code_path(),
            Self::OpenCode => opencode_path(),
        }
    }
}

#[derive(Debug, Clone)]
pub struct ClaudeCredentials {
    pub access_token: String,
    pub refresh_token: String,
    pub expires_at: i64,
    pub scopes: Vec<String>,
    pub subscription_type: Option<String>,
}

/// Represents a named Anthropic OAuth account stored in jcode's auth.json.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AnthropicAccount {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub record_id: Option<String>,
    pub label: String,
    pub access: String,
    pub refresh: String,
    pub expires: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub email: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub subscription_type: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub scopes: Vec<String>,
}

type Bindings = BTreeMap<String, jcode_provider_core::AccountPin>;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Ledger {
    home: String,
    records: BTreeMap<String, Grant>,
    #[serde(default)]
    revoked: std::collections::BTreeSet<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Grant {
    epoch: String,
    refresh: String,
    retired: bool,
    #[serde(default)]
    aliases: std::collections::BTreeSet<String>,
}

#[derive(Clone)]
pub struct SavedRefresh {
    expected: AnthropicAccount,
    home: String,
    epoch: String,
}

/// Multi-account jcode auth.json format.
/// Backwards-compatible: also reads the old single-account `{"anthropic": {...}}` layout.
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct JcodeAuthFile {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub anthropic_accounts: Vec<AnthropicAccount>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub active_anthropic_account: Option<String>,

    #[serde(default, skip_serializing_if = "Option::is_none")]
    anthropic: Option<LegacyAnthropicAuth>,
    // Generic serialization must never import or export local source authority.
    #[serde(skip)]
    source_bindings: Bindings,
    #[serde(skip)]
    saved_grants: Option<Ledger>,
    #[serde(skip)]
    verified_refresh: Vec<(String, String)>,
    #[serde(skip)]
    retired_grants: std::collections::BTreeSet<String>,
}

/// Legacy single-account format (for migration).
#[derive(Debug, Clone, Serialize, Deserialize)]
struct LegacyAnthropicAuth {
    #[serde(default)]
    access: String,
    #[serde(default)]
    refresh: String,
    #[serde(default)]
    expires: i64,
}

const ACCOUNT_LABEL_PREFIX: &str = "claude";

#[path = "claude_source_store.rs"]
mod source_store;
pub(in crate::auth) use source_store::validate_private_field;
#[cfg(test)]
pub(in crate::auth) use source_store::{
    Phase as SourceWritePhase, TestHook as SourceWriteTestHook,
};
#[path = "claude_refresh_cas.rs"]
mod refresh_cas;
pub(in crate::auth) use refresh_cas::{
    capture_refresh_account, capture_refresh_pin, commit_captured_refresh,
};
#[path = "claude_external_refresh.rs"]
pub(super) mod external_refresh;
use external_refresh::LoginSource;
pub use external_refresh::{ClaudeRefreshSource, ExternalClaudeRefreshSource};
pub(in crate::auth) use external_refresh::{grant_flight_key, prepare_saved_refresh};
#[path = "claude_credential_source.rs"]
mod credential_source;
pub use credential_source::{
    get_subscription_type, has_credentials, is_max_subscription, load_credentials,
    load_credentials_scoped, load_credentials_with_source, load_credentials_with_staged_native,
    load_default_credentials_with_source,
};

// -- Claude Code credentials file format --
#[derive(Deserialize)]
struct CredentialsFile {
    #[serde(rename = "claudeAiOauth")]
    claude_ai_oauth: Option<ClaudeOAuth>,
}

#[derive(Deserialize)]
struct ClaudeOAuth {
    #[serde(rename = "accessToken")]
    access_token: String,
    #[serde(rename = "refreshToken", default)]
    refresh_token: String,
    // Claude Code stores `expiresAt` as epoch milliseconds in the JSON file
    // (`~/.claude/.credentials.json`) but as an RFC 3339 string in the macOS
    // Keychain blob. Accept either so a single parser handles both sources.
    #[serde(
        rename = "expiresAt",
        default,
        deserialize_with = "deserialize_expires_at"
    )]
    expires_at: i64,
    #[serde(rename = "subscriptionType", default)]
    subscription_type: Option<String>,
    #[serde(default, deserialize_with = "deserialize_scopes")]
    scopes: Vec<String>,
}

/// Parse Claude Code's `expiresAt`, which may be epoch milliseconds (JSON file)
/// or an RFC 3339 string (macOS Keychain blob). Missing/invalid values map to
/// `0`, which the loaders treat as "expired" and refresh lazily.
fn deserialize_expires_at<'de, D>(deserializer: D) -> Result<i64, D::Error>
where
    D: serde::Deserializer<'de>,
{
    use serde::de::Error;
    let value = serde_json::Value::deserialize(deserializer)?;
    match value {
        serde_json::Value::Null => Ok(0),
        serde_json::Value::Number(num) => {
            if let Some(int) = num.as_i64() {
                Ok(int)
            } else if let Some(float) = num.as_f64() {
                Ok(float as i64)
            } else {
                Ok(0)
            }
        }
        serde_json::Value::String(text) => {
            let trimmed = text.trim();
            if trimmed.is_empty() {
                return Ok(0);
            }
            if let Ok(int) = trimmed.parse::<i64>() {
                return Ok(int);
            }
            chrono::DateTime::parse_from_rfc3339(trimmed)
                .map(|dt| dt.timestamp_millis())
                .map_err(|err| D::Error::custom(format!("invalid expiresAt '{trimmed}': {err}")))
        }
        other => Err(D::Error::custom(format!(
            "unexpected expiresAt type: {other}"
        ))),
    }
}

/// Claude Code usually stores `scopes` as a JSON array, but some token blobs
/// (notably `claude setup-token` output) store it as a single space-delimited
/// string. Accept both so scope checks stay correct across sources.
fn deserialize_scopes<'de, D>(deserializer: D) -> Result<Vec<String>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    let value = Option::<serde_json::Value>::deserialize(deserializer)?;
    Ok(match value {
        Some(serde_json::Value::Array(items)) => items
            .into_iter()
            .filter_map(|item| item.as_str().map(ToOwned::to_owned))
            .collect(),
        Some(serde_json::Value::String(text)) => {
            text.split_whitespace().map(ToOwned::to_owned).collect()
        }
        _ => Vec::new(),
    })
}

/// Parse a Claude Code credentials blob into [`ClaudeCredentials`].
///
/// Accepts both the wrapped file form (`{"claudeAiOauth": {...}}`) and a bare
/// OAuth object (`{"accessToken": ..., ...}`), which is the shape the macOS
/// Keychain item and `CLAUDE_CODE_OAUTH_TOKEN` env var use.
fn parse_claude_code_credentials_blob(content: &str) -> Result<ClaudeCredentials> {
    let content = content.trim();
    if content.is_empty() {
        anyhow::bail!("Claude credentials blob is empty");
    }

    let oauth = if let Ok(file) = serde_json::from_str::<CredentialsFile>(content) {
        file.claude_ai_oauth
    } else {
        None
    };

    let oauth = match oauth {
        Some(oauth) => oauth,
        None => serde_json::from_str::<ClaudeOAuth>(content)
            .context("Could not parse Claude credentials (expected claudeAiOauth wrapper or a bare OAuth object)")?,
    };

    if oauth.access_token.trim().is_empty() && oauth.refresh_token.trim().is_empty() {
        anyhow::bail!("Claude credentials blob contained no access or refresh token");
    }

    Ok(ClaudeCredentials {
        access_token: oauth.access_token,
        refresh_token: oauth.refresh_token,
        expires_at: oauth.expires_at,
        scopes: oauth.scopes,
        subscription_type: oauth.subscription_type,
    })
}

// -- OpenCode auth.json format --
#[derive(Deserialize)]
struct OpenCodeAuth {
    anthropic: Option<OpenCodeAnthropicAuth>,
}

#[derive(Deserialize)]
struct OpenCodeAnthropicAuth {
    access: String,
    refresh: String,
    expires: i64,
}

fn claude_code_path() -> Result<PathBuf> {
    if let Some(config_dir) =
        jcode_env::var_os("CLAUDE_CONFIG_DIR").filter(|value| !value.is_empty())
    {
        let config_dir = PathBuf::from(config_dir);
        anyhow::ensure!(
            config_dir.is_absolute(),
            "CLAUDE_CONFIG_DIR must be absolute to reuse Claude Code credentials across Jcode processes."
        );
        return Ok(config_dir.join(".credentials.json"));
    }
    crate::storage::user_home_path(".claude/.credentials.json")
}

fn opencode_path() -> Result<PathBuf> {
    crate::storage::user_home_path(".local/share/opencode/auth.json")
}

pub fn jcode_path() -> Result<PathBuf> {
    Ok(crate::storage::jcode_dir()?.join("auth.json"))
}

#[path = "claude_replacement.rs"]
mod replacement;
#[cfg(test)]
use replacement::replace_saved_login;
pub use replacement::{rename_account, replace_account_if_unchanged, upsert_account};

#[cfg(test)]
#[path = "claude_replacement_tests.rs"]
mod replacement_tests;

#[cfg(test)]
#[path = "claude_tests.rs"]
mod tests;

#[path = "claude_native_selection.rs"]
mod native_selection;
pub use native_selection::{
    activate_native_credentials_if_unchanged, import_native_credentials_into_account,
    import_native_credentials_into_account_from, native_import_selection,
};

#[path = "claude_saved_grants.rs"]
mod saved_grants;
pub(crate) use saved_grants::list_accounts_with_refresh_sources;
pub use saved_grants::source_for_pin;
pub(in crate::auth) use source_store::{initialize_transfer_grants, transfer_lineage};

mod accounts;
pub use accounts::*;

mod external;
pub use external::*;
