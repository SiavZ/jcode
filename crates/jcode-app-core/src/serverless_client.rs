// Purpose: Expose gateway client services and manage inherited runtime settings and grant caching.
// Invariants: Bind reuse to the credential fingerprint and remaining lifetime and persist grants as secrets.
// Outbound module/file tree:
// crates/jcode-app-core/src/serverless_client.rs
// ├── crates/jcode-agent-runtime/src/lib.rs
// ├── crates/jcode-app-core/src/account_slot_tests.rs
// ├── crates/jcode-app-core/src/grant_cache_tests.rs
// ├── crates/jcode-app-core/src/served_account_tests.rs
// ├── crates/jcode-app-core/src/serverless_client/bootstrap.rs
// ├── crates/jcode-app-core/src/serverless_client/cancellation.rs
// ├── crates/jcode-app-core/src/serverless_client/client_view.rs
// ├── crates/jcode-app-core/src/serverless_client/completion.rs
// ├── crates/jcode-app-core/src/serverless_client/conversation.rs
// ├── crates/jcode-app-core/src/serverless_client/credential_lifecycle.rs
// ├── crates/jcode-app-core/src/serverless_client/exact_route.rs
// ├── crates/jcode-app-core/src/serverless_client/exec_worker.rs
// ├── crates/jcode-app-core/src/serverless_client/gateway_provider.rs
// ├── crates/jcode-app-core/src/serverless_client/handoff.rs
// ├── crates/jcode-app-core/src/serverless_client/in_flight.rs
// ├── crates/jcode-app-core/src/serverless_client/inference.rs
// ├── crates/jcode-app-core/src/serverless_client/interactive.rs
// ├── crates/jcode-app-core/src/serverless_client/interleaves.rs
// ├── crates/jcode-app-core/src/serverless_client/live_relay.rs
// ├── crates/jcode-app-core/src/serverless_client/mobile_relay.rs
// ├── crates/jcode-app-core/src/serverless_client/preflight.rs
// ├── crates/jcode-app-core/src/serverless_client/routing_capability.rs
// ├── crates/jcode-app-core/src/serverless_client/routing_catalog.rs
// ├── crates/jcode-app-core/src/serverless_client/routing_consent.rs
// ├── crates/jcode-app-core/src/serverless_client/routing_manifest.rs
// ├── crates/jcode-app-core/src/serverless_client/usage_notice.rs
// ├── crates/jcode-app-core/src/serverless_client_helpers_01.rs
// ├── crates/jcode-app-core/src/serverless_client_helpers_02.rs
// ├── crates/jcode-app-core/src/serverless_client_tests.rs
// ├── crates/jcode-app-core/src/session_policy.rs
// ├── crates/jcode-app-core/src/update.rs
// ├── crates/jcode-base/src/env.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-build-meta/src/lib.rs
// ├── crates/jcode-env/src/lib.rs
// ├── crates/jcode-serverless/src/auth_proxy.rs
// ├── external: anyhow [runtime]
// ├── external: reqwest [runtime]
// ├── external: serde [runtime]
// ├── external: serde_json [runtime]
// ├── external: sha2 [runtime]
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-app-core/src/serverless_client.rs
// ├── crates/jcode-app-core/examples/serverless_deploy_probe.rs
// ├── crates/jcode-app-core/examples/serverless_parity_acceptance.rs
// ├── crates/jcode-app-core/src/agent_tests/native_agent_route.rs
// ├── crates/jcode-app-core/src/grant_cache_tests.rs
// ├── crates/jcode-app-core/src/lib.rs
// ├── crates/jcode-app-core/src/server/client_session.rs
// ├── crates/jcode-app-core/src/server/client_session_tests/reload_signals.rs
// ├── crates/jcode-app-core/src/server/gateway_consent_tests.rs
// ├── crates/jcode-app-core/src/server/reload.rs
// ├── crates/jcode-app-core/src/serverless_client/bootstrap.rs
// ├── crates/jcode-app-core/src/serverless_client/cancellation.rs
// ├── crates/jcode-app-core/src/serverless_client/completion.rs
// ├── crates/jcode-app-core/src/serverless_client/conversation.rs
// ├── crates/jcode-app-core/src/serverless_client/credential_lifecycle.rs
// ├── crates/jcode-app-core/src/serverless_client/credential_lifecycle/tests.rs
// ├── crates/jcode-app-core/src/serverless_client/exact_route.rs
// ├── crates/jcode-app-core/src/serverless_client/exec_worker_part_01.rs
// ├── crates/jcode-app-core/src/serverless_client/handoff.rs
// ├── crates/jcode-app-core/src/serverless_client/handoff/resume_tests.rs
// ├── crates/jcode-app-core/src/serverless_client/handoff/vault_tests.rs
// ├── crates/jcode-app-core/src/serverless_client/inference.rs
// ├── crates/jcode-app-core/src/serverless_client/interactive.rs
// ├── crates/jcode-app-core/src/serverless_client/interleaves.rs
// ├── crates/jcode-app-core/src/serverless_client/live_relay.rs
// ├── crates/jcode-app-core/src/serverless_client/routing_manifest.rs
// ├── crates/jcode-app-core/src/serverless_client_helpers_01.rs
// ├── crates/jcode-app-core/src/serverless_client_helpers_02.rs
// ├── crates/jcode-app-core/src/serverless_client_tests.rs
// ├── crates/jcode-app-core/src/session_rebuild.rs
// ├── crates/jcode-tui/src/tui/app/commands_desktop.rs
// ├── crates/jcode-tui/src/tui/app/remote/reconnect.rs
// ├── crates/jcode-tui/src/tui/ui_header/account_router_inventory.rs
// ├── crates/jcode-tui/src/tui/ui_header/account_router_inventory/location.rs
// ├── src/cli/dispatch.rs
// ├── src/cli/dispatch/server_commands.rs
// ├── src/cli/dispatch/server_lifecycle/spawn.rs
// ├── src/cli/dispatch/serverless_launch.rs
// ├── src/cli/hot_exec.rs
// ├── src/cli/hot_exec/restart.rs
// └── src/cli/provider_init/serverless_gateway.rs
//! SSH-free HTTPS client for connecting any Jcode account user to the shared
//! multi-tenant `ServerlessGateway` (`jcode --serverless`).
//!
//! Flow:
//! 1. Load the user's Jcode account token (`jcode-subscription.env` / `JCODE_API_KEY`).
//! 2. Collect the user's own local BYOK provider credentials (never platform inference).
//! 3. Call `POST /v1/auth/exchange` to verify the Jcode account, import BYOK
//!    credentials into the out-of-process `AuthProxy` vault, and receive a 1-hour
//!    signed `X-Jcode-Tenant-Grant`.
//! 4. Send turns to `POST /v1/sessions/<id>/turn` authenticated with that grant.

use anyhow::{Context, Result};
use jcode_serverless::auth_proxy::GRANT_HEADER;
use std::collections::HashMap;
use std::io::{self, Write};
use std::time::Duration;

mod cancellation;
pub mod client_view;
pub mod conversation;
mod credential_lifecycle;
use credential_lifecycle::reupload_local_vault;
pub use credential_lifecycle::{exchange_grant, exchange_grant_with_routing};
mod exact_route;
mod in_flight;
pub use in_flight::HostedTurnKey;
mod mobile_relay;
pub use mobile_relay::bootstrap_mobile_relay;
pub(crate) use mobile_relay::execution as mobile_execution;
pub(crate) use mobile_relay::mobile_models;
mod routing_capability;
mod routing_catalog;
mod routing_consent;
mod routing_manifest;
mod usage_notice;

pub const DEFAULT_SERVERLESS_URL: &str = "https://runtime.jcode.sh";
pub const SERVERLESS_URL_ENV: &str = "JCODE_SERVERLESS_URL";

#[derive(Debug, Clone, serde::Deserialize, serde::Serialize)]
pub struct GrantExchange {
    pub tenant_id: String,
    pub provider: String,
    pub grant: String,
    pub expires_in: u64,
    #[serde(default)]
    pub imported_providers: usize,
    #[serde(default)]
    pub stored_providers: Vec<String>,
}

pub const SERVERLESS_GRANT_ENV: &str = "JCODE_SERVERLESS_GRANT";
pub const SERVERLESS_PROVIDER_ENV: &str = "JCODE_SERVERLESS_PROVIDER";
pub const SERVERLESS_TENANT_ENV: &str = "JCODE_SERVERLESS_TENANT";
pub const SERVERLESS_STORED_PROVIDERS_ENV: &str = "JCODE_SERVERLESS_STORED_PROVIDERS";
/// Comma list of account-pool keys uploaded to the runtime vault, in slot
/// order: `claude:<label>` / `openai:<label>` for OAuth accounts,
/// `anthropic-api` / `openai-api` for API keys, else the bare provider name.
pub const SERVERLESS_VAULT_KEYS_ENV: &str = "JCODE_SERVERLESS_VAULT_KEYS";
/// Marks the running process as serverless-backed. `Session::create` reads it
/// to label new sessions, so it decides serverless-ness for whichever process
/// *creates* the session — the daemon, not the client that asked for it.
pub const SERVERLESS_RUNTIME_ENV: &str = "JCODE_SERVERLESS_RUNTIME";

// Missing optional configuration is normal. Never log malformed environment values.
fn optional_serverless_env(key: &str) -> Option<String> {
    match jcode_env::var(key) {
        Ok(value) => Some(value),
        Err(std::env::VarError::NotPresent) => None,
        Err(std::env::VarError::NotUnicode(_)) => {
            crate::logging::warn(&format!("Ignoring non-Unicode {key}"));
            None
        }
    }
}

/// Pin a replacement client to the current runtime instead of reapplying the
/// user's startup default. In particular, `--no-serverless` is not persisted
/// in the environment, so merely inheriting it loses the opt-out on reload.
pub fn reexec_runtime_arg() -> &'static str {
    runtime_arg_for(optional_serverless_env(SERVERLESS_RUNTIME_ENV).as_deref())
}

fn runtime_arg_for(runtime: Option<&str>) -> &'static str {
    crate::session_policy::reexec_runtime_arg(runtime.is_some_and(|value| !value.trim().is_empty()))
}

/// Every environment variable that makes a process serverless-backed.
///
/// These are process-global and inherited by children, so they have to be
/// cleared deliberately: a client that opts out, and the shared daemon it may
/// spawn, must not pick up serverless state from whatever launched them.
pub const SERVERLESS_SESSION_ENV: &[&str] = &[
    SERVERLESS_RUNTIME_ENV,
    SERVERLESS_GRANT_ENV,
    SERVERLESS_PROVIDER_ENV,
    SERVERLESS_TENANT_ENV,
    SERVERLESS_STORED_PROVIDERS_ENV,
    SERVERLESS_VAULT_KEYS_ENV,
    mobile_relay::READ_ONLY,
    "JCODE_MOBILE_EXECUTION",
    "JCODE_MOBILE_GRANT_B64",
    SERVERLESS_URL_ENV,
];

/// Drop inherited serverless state from this process, so sessions it creates
/// (and children it spawns) are plain local sessions.
pub fn clear_serverless_env() {
    for key in SERVERLESS_SESSION_ENV {
        crate::env::remove_var(key);
    }
}

mod bootstrap;
pub use bootstrap::{bootstrap_serverless_tui_env, claim_feedback_invitation};
mod completion;
mod gateway_provider;
pub use completion::{send_turn, send_turn_with_context};
#[cfg(test)]
use completion::{send_turn_detailed, turn_plan_title};
pub use exact_route::ServerlessGatewayProvider;
#[path = "serverless_client_helpers_01.rs"]
mod credentials;
#[cfg(test)]
use credentials::{
    append_slot, insert_account_slots, local_byok_api_keys, provider_hidden,
    refresh_bootstrap_accounts,
};
pub use credentials::{collect_local_byok_credentials, collect_local_byok_credentials_with_keys};
use credentials::{collect_local_byok_upload, refresh_local_oauth_accounts, slot_order};
#[path = "serverless_client_helpers_02.rs"]
mod responses;
#[cfg(test)]
use responses::effective_turn_failure_status;
use responses::{TurnOutcome, poll_turn_progress, read_turn_events, turn_outcome};
mod interleaves;

fn install_grant(gateway_url: &str, ex: &GrantExchange, vault_keys: &[String]) {
    crate::env::set_var(SERVERLESS_URL_ENV, gateway_url);
    crate::env::set_var(SERVERLESS_GRANT_ENV, &ex.grant);
    crate::env::set_var(SERVERLESS_PROVIDER_ENV, &ex.provider);
    crate::env::set_var(SERVERLESS_TENANT_ENV, &ex.tenant_id);
    crate::env::set_var(SERVERLESS_RUNTIME_ENV, "serverless");
    crate::env::set_var(
        SERVERLESS_STORED_PROVIDERS_ENV,
        ex.stored_providers.join(","),
    );
    crate::env::set_var(SERVERLESS_VAULT_KEYS_ENV, vault_keys.join(","));
}

/// Reuse a cached grant only while it has at least this long left, so a
/// session never starts on a grant about to expire.
const GRANT_CACHE_MIN_REMAINING_S: u64 = 15 * 60;

#[derive(serde::Deserialize, serde::Serialize)]
struct CachedGrant {
    fingerprint: String,
    expires_at: u64,
    exchange: GrantExchange,
}

fn now_unix_s() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

fn grant_cache_path() -> Option<std::path::PathBuf> {
    match crate::storage::jcode_dir() {
        Ok(dir) => Some(dir.join("cloud").join("serverless-grant.json")),
        Err(_) => {
            crate::logging::warn("Serverless grant cache directory unavailable");
            None
        }
    }
}

/// Hash of everything the exchange depends on. Any change (other gateway,
/// account, provider, or a refreshed BYOK credential that must be re-imported
/// into the vault) misses the cache and forces a fresh exchange.
fn grant_cache_fingerprint(
    gateway_url: &str,
    account_token: &str,
    provider: &str,
    creds: &HashMap<String, String>,
) -> String {
    use sha2::{Digest, Sha256};
    let mut h = Sha256::new();
    for part in [gateway_url.trim_end_matches('/'), account_token, provider] {
        h.update(part.as_bytes());
        h.update([0]);
    }
    let mut keys: Vec<_> = creds.keys().collect();
    keys.sort();
    for k in keys {
        h.update(k.as_bytes());
        h.update([0]);
        h.update(creds[k].as_bytes());
        h.update([0]);
    }
    format!("{:x}", h.finalize())
}

fn cached_grant_if_fresh(
    cached: CachedGrant,
    fingerprint: &str,
    now: u64,
) -> Option<GrantExchange> {
    (cached.fingerprint == fingerprint
        && cached.expires_at > now.saturating_add(GRANT_CACHE_MIN_REMAINING_S))
    .then_some(cached.exchange)
}

fn load_cached_grant(fingerprint: &str, now: u64) -> Option<GrantExchange> {
    let bytes = match std::fs::read(grant_cache_path()?) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return None,
        Err(_) => {
            crate::logging::warn("Could not read serverless grant cache");
            return None;
        }
    };
    let Ok(cached) = serde_json::from_slice(&bytes) else {
        crate::logging::warn("Invalid serverless grant cache; requesting a fresh grant");
        return None;
    };
    cached_grant_if_fresh(cached, fingerprint, now)
}

fn store_cached_grant(fingerprint: &str, ex: &GrantExchange, now: u64) {
    let Some(path) = grant_cache_path() else {
        return;
    };
    let cached = CachedGrant {
        fingerprint: fingerprint.to_string(),
        expires_at: now.saturating_add(ex.expires_in),
        exchange: ex.clone(),
    };
    if let Err(e) = crate::storage::write_json_secret(&path, &cached) {
        crate::logging::warn(&format!("could not cache serverless grant: {e}"));
    }
}

#[cfg(test)]
#[path = "grant_cache_tests.rs"]
mod grant_cache_tests;

mod exec_worker;
mod handoff;
mod preflight;

use handoff::NativeTurn;

mod inference;
pub(crate) use inference::bound_inference_provider;

mod live_relay;
use live_relay::{LiveRelay, Progress, ProgressOffset, ProgressSender, served_oauth_label};

fn is_raw_ip_https(url: &str) -> bool {
    let Some(rest) = url.strip_prefix("https://") else {
        return false;
    };
    let host = rest.split('/').next().unwrap_or("");
    let host = host.split(':').next().unwrap_or(host);
    host.parse::<std::net::IpAddr>().is_ok()
}

fn build_client(gateway_url: &str, deadline: Option<Duration>) -> Result<reqwest::Client> {
    let mut builder = reqwest::Client::builder().connect_timeout(Duration::from_secs(30));
    if let Some(deadline) = deadline {
        builder = builder.timeout(deadline);
    } else {
        // Never redirect a grant or replay a turn POST behind the caller's back.
        builder = builder
            .redirect(reqwest::redirect::Policy::none())
            .retry(reqwest::retry::never());
    }
    if is_raw_ip_https(gateway_url) {
        builder = builder.danger_accept_invalid_certs(true);
    }
    builder.build().context("failed to build HTTP client")
}

fn build_http_client(gateway_url: &str) -> Result<reqwest::Client> {
    build_client(gateway_url, Some(Duration::from_secs(120)))
}

// Refresh before taking the upload snapshot, including inactive saved accounts.
// The high-level OAuth API serializes per account, reloads rotated tokens under
// its lock, guards permanent rejections, and persists successful refreshes.
const CLAUDE_BOOTSTRAP_REFRESH_MARGIN_MS: i64 = 300_000;
const CLAUDE_BOOTSTRAP_REFRESH_TIMEOUT: Duration = Duration::from_secs(20);

fn claude_bootstrap_refresh_needed(expires: i64, refresh: &str, now_ms: i64) -> bool {
    expires <= now_ms.saturating_add(CLAUDE_BOOTSTRAP_REFRESH_MARGIN_MS)
        && !refresh.trim().is_empty()
}

fn oauth_upload_is_live(expires_at: Option<i64>, now_ms: i64) -> bool {
    expires_at.is_none_or(|expires_at| expires_at > now_ms)
}

#[cfg(test)]
#[path = "account_slot_tests.rs"]
mod account_slot_tests;

// Only explicit plan titles belong in turn metadata. Picker titles can fall
// back to a lane name or other session content.

fn bounded_plan_title(title: Option<&str>) -> Option<String> {
    let title = title?.trim();
    (!title.is_empty()).then(|| title[..title.floor_char_boundary(256)].to_owned())
}

const MISSING_VAULT_ACCOUNT: &str = "The selected account is missing from the cloud vault.";

/// Shown when a turn needs a provider credential but this machine has none.
/// Serverless turns run on the user's own Claude/ChatGPT login, so the only
/// fix is to sign in; "missing from the cloud vault" alone sent new users in
/// circles (some typed `jcode login` as a prompt).
const NO_LOCAL_PROVIDER_ACCOUNT: &str = "No AI provider account is signed in on this machine. Jcode serverless runs turns with your own Claude, ChatGPT, or API-key login: run `/login` (or `jcode login` in a terminal), then send your message again.";

fn is_missing_vault_account(error: &anyhow::Error) -> bool {
    error.to_string().starts_with(MISSING_VAULT_ACCOUNT)
}

/// Forwards user messages queued locally during a remote turn to the gateway,
/// which injects them at the remote agent's next safe point. Messages the
/// remote loop never confirms are restored to the local queue at turn end.
#[derive(Clone)]
struct InterleaveForwarder {
    queue: jcode_agent_runtime::SoftInterruptQueue,
    sent: std::sync::Arc<std::sync::Mutex<Vec<jcode_agent_runtime::SoftInterruptMessage>>>,
}

/// Version header with build provenance and the auto-update flag, computed once.
pub(crate) fn client_version_header() -> &'static str {
    static VALUE: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    VALUE.get_or_init(|| {
        jcode_build_meta::semver_with_provenance_flags(crate::update::should_auto_update())
    })
}

#[path = "serverless_client/interactive.rs"]
mod interactive;
pub use interactive::run_interactive_session;

#[cfg(test)]
#[path = "serverless_client_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "served_account_tests.rs"]
mod served_account_tests;
