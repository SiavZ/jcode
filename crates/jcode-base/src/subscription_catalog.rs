// Purpose: Define managed model identities and maintain Jcode account and runtime settings.
// Invariants: Keep metered access independent of legacy tier gating and restrict credential file permissions.
// Outbound module/file tree:
// crates/jcode-base/src/subscription_catalog.rs
// ├── crates/jcode-base/src/auth/lifecycle/ranking.rs
// ├── crates/jcode-base/src/env.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-base/src/subscription_catalog/tests.rs
// ├── crates/jcode-env/src/lib.rs
// ├── crates/jcode-provider-core/src/model_id.rs
// ├── crates/jcode-provider-env/src/lib.rs
// ├── external: anyhow [runtime]
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-base/src/subscription_catalog.rs
// ├── crates/jcode-app-core/src/server/client_lifecycle_runtime.rs
// ├── crates/jcode-app-core/src/serverless_runtime.rs
// ├── crates/jcode-base/src/account_login.rs
// ├── crates/jcode-base/src/account_login/tests.rs
// ├── crates/jcode-base/src/auth/lifecycle_activation.rs
// ├── crates/jcode-base/src/auth/lifecycle_tests/activation_matrix.rs
// ├── crates/jcode-base/src/auth/status_assessment.rs
// ├── crates/jcode-base/src/auth/status_detail.rs
// ├── crates/jcode-base/src/auth/status_lookup.rs
// ├── crates/jcode-base/src/auth/status_probes.rs
// ├── crates/jcode-base/src/auth/tests.rs
// ├── crates/jcode-base/src/jev.rs
// ├── crates/jcode-base/src/lib.rs
// ├── crates/jcode-base/src/mobile_runner/cloud.rs
// ├── crates/jcode-base/src/mobile_runner_events.rs
// ├── crates/jcode-base/src/mobile_runner_local.rs
// ├── crates/jcode-base/src/mobile_sync/auto_enable.rs
// ├── crates/jcode-base/src/mobile_sync/http.rs
// ├── crates/jcode-base/src/mobile_sync_helpers_01.rs
// ├── crates/jcode-base/src/provider/catalog_remote_routes.rs
// ├── crates/jcode-base/src/provider/jcode.rs
// ├── crates/jcode-base/src/provider/model_picker_routes.rs
// ├── crates/jcode-base/src/provider/models.rs
// ├── crates/jcode-base/src/provider/profile_switch.rs
// ├── crates/jcode-base/src/provider/tests/environment.rs
// ├── crates/jcode-base/src/provider/tests/subscription_policy.rs
// ├── crates/jcode-base/src/subscription_api.rs
// ├── crates/jcode-base/src/subscription_api/login.rs
// ├── crates/jcode-base/src/subscription_api/login/device_authorization_request_tests.rs
// ├── crates/jcode-base/src/subscription_api_tests.rs
// ├── crates/jcode-base/src/subscription_catalog/tests.rs
// ├── crates/jcode-base/src/usage/subscription_reports.rs
// ├── crates/jcode-base/src/usage/tasks.rs
// ├── crates/jcode-base/src/usage/tests/accounts.rs
// ├── crates/jcode-base/src/usage/tests/subscriptions.rs
// ├── crates/jcode-provider-doctor/src/provider_e2e/providers.rs
// ├── crates/jcode-provider-doctor/src/provider_e2e/tests.rs
// ├── crates/jcode-provider-openrouter-runtime/src/openrouter_tests/profile_options.rs
// ├── crates/jcode-provider-openrouter-runtime/src/runtime_identity.rs
// ├── crates/jcode-tui/src/tui/app/auth/jcode_account.rs
// ├── crates/jcode-tui/src/tui/app/auth/key_prompts.rs
// ├── crates/jcode-tui/src/tui/app/auth/logout.rs
// ├── crates/jcode-tui/src/tui/app/auth/profile_input.rs
// ├── crates/jcode-tui/src/tui/app/auth_subscription_status.rs
// ├── crates/jcode-tui/src/tui/app/auth_tests.rs
// ├── crates/jcode-tui/src/tui/app/commands_cloud/failure.rs
// ├── crates/jcode-tui/src/tui/app/commands_cloud/request.rs
// ├── crates/jcode-tui/src/tui/app/onboarding_serverless_part_01.rs
// ├── crates/jcode-tui/src/tui/app/subscribe_nudge.rs
// ├── crates/jcode-tui/src/tui/app/subscribe_nudge/tests.rs
// ├── crates/jcode-tui/src/tui/app/tests/commands_accounts_01/part_02.rs
// ├── crates/jcode-tui/src/tui/app/tests/remote_startup_input_02/subscription_routes.rs
// ├── crates/jcode-tui/src/tui/session_picker/cloud_preview/cache.rs
// ├── crates/jcode-tui/src/tui/session_picker/loading/mobile_inventory.rs
// └── crates/jcode-voice/src/lib.rs
use crate::provider_catalog;

pub const JCODE_API_KEY_ENV: &str = "JCODE_API_KEY";
pub const JCODE_API_BASE_ENV: &str = "JCODE_API_BASE";
pub const JCODE_ACCOUNT_ID_ENV: &str = "JCODE_ACCOUNT_ID";
pub const JCODE_ACCOUNT_EMAIL_ENV: &str = "JCODE_ACCOUNT_EMAIL";
pub const JCODE_TIER_ENV: &str = "JCODE_TIER";
pub const JCODE_ENV_FILE: &str = "jcode-subscription.env";
pub const JCODE_CACHE_NAMESPACE: &str = "jcode-subscription";
pub const JCODE_SUBSCRIPTION_ACTIVE_ENV: &str = "JCODE_SUBSCRIPTION_ACTIVE";
pub const DEFAULT_JCODE_API_BASE: &str = "https://api.jcode.sh/v1";
pub const JCODE_PRICING_URL: &str = "https://jcode.sh/pricing";
pub const JCODE_ACCOUNT_URL: &str = "https://jcode.sh/account";

/// Opening sentences of the Jcode Cloud account failures. The cloud CLI prints
/// them and the TUI recognizes them to show onboarding steps instead of a
/// generic failure, so keep each one a stable prefix of its full message.
pub const CLOUD_ACCOUNT_REQUIRED: &str = "Jcode Cloud needs a Jcode account.";
pub const CLOUD_SIGN_IN_EXPIRED: &str = "Your Jcode sign-in expired.";
pub const CLOUD_NOT_ENTITLED: &str = "Jcode Cloud requires an active paid Jcode subscription.";

/// Signed out: how to get an account from a shell.
pub fn cloud_account_required_message() -> String {
    format!(
        "{CLOUD_ACCOUNT_REQUIRED} Run `jcode account login` to sign in or create one. A paid plan includes your Jcode Cloud machine: {JCODE_PRICING_URL}"
    )
}

/// The saved account key was rejected.
pub fn cloud_sign_in_expired_message() -> String {
    format!("{CLOUD_SIGN_IN_EXPIRED} Run `jcode account login` again.")
}

/// Signed in, but the plan does not include the managed machine.
pub fn cloud_not_entitled_message() -> String {
    format!(
        "{CLOUD_NOT_ENTITLED} See plans at {JCODE_PRICING_URL} or change yours with `jcode account manage`."
    )
}
/// User-facing runtime identity. Keep "Subscription" in the name so picker,
/// header, status, and diagnostics never resemble a generic model host.
pub const JCODE_PROVIDER_DISPLAY_NAME: &str = "Jcode Subscription";
pub const JCODE_ROUTE_API_METHOD: &str = "jcode-subscription";

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum JcodeTier {
    Plus,
    Pro,
    Max,
    Ultra,
    Flagship,
}

impl JcodeTier {
    pub const ALL: &'static [JcodeTier] = &[
        JcodeTier::Plus,
        JcodeTier::Pro,
        JcodeTier::Max,
        JcodeTier::Ultra,
        JcodeTier::Flagship,
    ];

    pub fn retail_price_usd(self) -> u32 {
        match self {
            Self::Plus => 10,
            Self::Pro => 20,
            Self::Max => 100,
            Self::Ultra => 200,
            Self::Flagship => 1000,
        }
    }

    pub fn usable_budget_usd(self) -> f64 {
        f64::from(self.retail_price_usd()) * 4.0
    }

    /// Provider-price inference included with the monthly plan. Every
    /// subscription dollar buys four dollars of inference. Usage after this
    /// allowance is billed at provider API price.
    pub fn included_inference_usd(self) -> f64 {
        self.usable_budget_usd()
    }

    pub fn overage_api_price_multiplier(self) -> f64 {
        1.0
    }

    pub fn display_name(self) -> &'static str {
        match self {
            Self::Plus => "Plus",
            Self::Pro => "Pro",
            Self::Max => "Max",
            Self::Ultra => "Ultra",
            Self::Flagship => "Solo",
        }
    }

    /// Stable machine identifier used for wire values and local persistence.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Plus => "plus",
            Self::Pro => "pro",
            Self::Max => "max",
            Self::Ultra => "ultra",
            Self::Flagship => "flagship",
        }
    }

    /// Parse a tier from a wire/persisted value (case-insensitive).
    pub fn parse(value: &str) -> Option<Self> {
        match value.trim().to_ascii_lowercase().as_str() {
            "plus" => Some(Self::Plus),
            "pro" => Some(Self::Pro),
            "max" => Some(Self::Max),
            "ultra" => Some(Self::Ultra),
            "flagship" | "solo" => Some(Self::Flagship),
            _ => None,
        }
    }

    /// Whether an account on this tier may use a model gated at `required`.
    pub fn allows(self, required: JcodeTier) -> bool {
        self >= required
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UpstreamRoutingPolicy {
    /// Routing is decided server-side by the jcode router (model -> provider +
    /// org key). The client does not pick upstreams; this is the only policy for
    /// the managed subscription.
    ServerManaged,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CuratedModel {
    pub id: &'static str,
    pub display_name: &'static str,
    pub aliases: &'static [&'static str],
    pub default_enabled: bool,
    pub routing_policy: UpstreamRoutingPolicy,
    /// Minimum subscription tier that may use this model.
    pub min_tier: JcodeTier,
    pub note: &'static str,
}

pub const CURATED_MODELS: &[CuratedModel] = &[
    // Preserve existing selections while also accepting exact deployed router IDs.
    CuratedModel {
        id: "claude-opus-5-5",
        display_name: "Claude Opus 5.5",
        aliases: &["claude-opus-5-5", "opus-5-5", "opus 5.5", "claude opus 5.5"],
        default_enabled: true,
        routing_policy: UpstreamRoutingPolicy::ServerManaged,
        min_tier: JcodeTier::Plus,
        note: "Frontier model; routed server-side to Anthropic by the jcode router.",
    },
    CuratedModel {
        id: "claude-sonnet-5-5",
        display_name: "Claude Sonnet 5.5",
        aliases: &[
            "claude-sonnet-5-5",
            "sonnet-5-5",
            "sonnet 5.5",
            "claude sonnet 5.5",
        ],
        default_enabled: false,
        routing_policy: UpstreamRoutingPolicy::ServerManaged,
        min_tier: JcodeTier::Plus,
        note: "Balanced frontier model; routed server-side to Anthropic by the jcode router.",
    },
    CuratedModel {
        id: "claude-haiku-5-5",
        display_name: "Claude Haiku 5.5",
        aliases: &[
            "claude-haiku-5-5",
            "haiku-5-5",
            "haiku 5.5",
            "claude haiku 5.5",
        ],
        default_enabled: false,
        routing_policy: UpstreamRoutingPolicy::ServerManaged,
        min_tier: JcodeTier::Plus,
        note: "Fast, low-cost model; routed server-side to Anthropic by the jcode router.",
    },
    CuratedModel {
        id: "gpt-6.1-sol",
        display_name: "GPT-6.1 Sol",
        aliases: &["gpt-6.1-sol", "gpt 6.1 sol", "sol"],
        default_enabled: false,
        routing_policy: UpstreamRoutingPolicy::ServerManaged,
        min_tier: JcodeTier::Plus,
        note: "Frontier model; routed server-side to OpenAI by the jcode router.",
    },
    CuratedModel {
        id: "claude-sonnet-4-6",
        display_name: "Claude Sonnet 4.6",
        aliases: &[
            "claude-sonnet-4-6",
            "sonnet-4-6",
            "sonnet 4.6",
            "claude sonnet 4.6",
        ],
        default_enabled: false,
        routing_policy: UpstreamRoutingPolicy::ServerManaged,
        min_tier: JcodeTier::Plus,
        note: "Deployed managed model; routed server-side to Anthropic by the jcode router.",
    },
];

pub fn curated_models() -> &'static [CuratedModel] {
    CURATED_MODELS
}

/// Default subscription model: the newest flagship in the curated catalog,
/// ranked by the same policy as every other provider's post-login selection.
/// Every curated entry is served by the jcode router, so adding a newer
/// flagship to [`CURATED_MODELS`] moves the default without editing flags.
/// `default_enabled` remains the fallback when nothing ranks.
pub fn default_model() -> &'static CuratedModel {
    static DEFAULT: std::sync::OnceLock<&'static CuratedModel> = std::sync::OnceLock::new();
    DEFAULT.get_or_init(|| {
        let ids: Vec<&str> = CURATED_MODELS.iter().map(|model| model.id).collect();
        crate::auth::lifecycle::ranked_flagship_for_provider("claude", &ids)
            .and_then(|best| CURATED_MODELS.iter().find(|model| model.id == best))
            .or_else(|| CURATED_MODELS.iter().find(|model| model.default_enabled))
            .unwrap_or(&CURATED_MODELS[0])
    })
}

/// Normalize a model id for curated-catalog matching: strips any `@provider`
/// routing suffix, the `[1m]` long-context suffix, and lowercases.
fn normalize_model_key(model: &str) -> String {
    let base = model.trim().split('@').next().unwrap_or("").trim();
    jcode_provider_core::model_id::canonical(base)
}

pub fn find_curated_model(model: &str) -> Option<&'static CuratedModel> {
    let normalized = normalize_model_key(model);
    CURATED_MODELS.iter().find(|candidate| {
        candidate.id.eq_ignore_ascii_case(&normalized)
            || candidate
                .aliases
                .iter()
                .any(|alias| alias.eq_ignore_ascii_case(&normalized))
    })
}

pub fn canonical_model_id(model: &str) -> Option<&'static str> {
    find_curated_model(model).map(|model| model.id)
}

pub fn is_curated_model(model: &str) -> bool {
    canonical_model_id(model).is_some()
}

/// Legacy tier metadata retained for compatibility with account servers that
/// still return tier-shaped responses. Metered hosted billing does not use it
/// for client-side model gates.
pub fn effective_tier() -> JcodeTier {
    cached_tier().unwrap_or(JcodeTier::Plus)
}

/// The last tier reported by the backend, if any was persisted.
pub fn cached_tier() -> Option<JcodeTier> {
    provider_catalog::load_env_value_from_env_or_config(JCODE_TIER_ENV, JCODE_ENV_FILE)
        .as_deref()
        .and_then(JcodeTier::parse)
}

/// Persist the last-known tier reported by the backend (`None` clears it).
pub fn store_cached_tier(tier: Option<JcodeTier>) -> anyhow::Result<()> {
    provider_catalog::save_env_value_to_env_file(
        JCODE_TIER_ENV,
        JCODE_ENV_FILE,
        tier.map(JcodeTier::as_str),
    )
}

/// Whether `model` is in the hosted catalog. Spending limits and model policy
/// are enforced by the router, never by stale client-side subscription tiers.
/// Non-curated models return `false`.
pub fn is_model_allowed_for_current_tier(model: &str) -> bool {
    is_curated_model(model)
}

pub fn routing_policy_detail(model: &CuratedModel) -> String {
    match model.routing_policy {
        UpstreamRoutingPolicy::ServerManaged => {
            "Jcode hosted routing · managed server-side".to_string()
        }
    }
}

pub fn configured_api_key() -> Option<String> {
    provider_catalog::load_env_value_from_env_or_config(JCODE_API_KEY_ENV, JCODE_ENV_FILE)
}

pub fn configured_api_base() -> Option<String> {
    provider_catalog::load_env_value_from_env_or_config(JCODE_API_BASE_ENV, JCODE_ENV_FILE)
}

pub fn has_credentials() -> bool {
    configured_api_key().is_some()
}

/// Persist an account API key and its non-secret account metadata in jcode's
/// owner-only hosted-account file.
pub fn persist_account_credentials(
    api_key: &str,
    account_id: Option<&str>,
    email: Option<&str>,
    tier: Option<&str>,
) -> anyhow::Result<()> {
    let api_key = api_key.trim();
    if api_key.is_empty() {
        anyhow::bail!("refusing to persist an empty jcode account API key");
    }

    provider_catalog::save_named_api_key(JCODE_ENV_FILE, JCODE_API_KEY_ENV, api_key)?;
    for (key, value) in [
        (JCODE_ACCOUNT_ID_ENV, nonempty(account_id)),
        (JCODE_ACCOUNT_EMAIL_ENV, nonempty(email)),
        (JCODE_TIER_ENV, nonempty(tier)),
    ] {
        provider_catalog::save_env_value_to_env_file(key, JCODE_ENV_FILE, value)?;
    }
    ensure_account_credential_permissions()
}

/// Remove the local account credential and cached account identity/tier. The
/// configured API base is intentionally retained because it is endpoint
/// configuration, not an authorization credential.
pub fn clear_account_credentials() -> anyhow::Result<()> {
    for key in [
        JCODE_API_KEY_ENV,
        JCODE_ACCOUNT_ID_ENV,
        JCODE_ACCOUNT_EMAIL_ENV,
        JCODE_TIER_ENV,
    ] {
        provider_catalog::save_env_value_to_env_file(key, JCODE_ENV_FILE, None)?;
    }
    clear_runtime_env();
    ensure_account_credential_permissions()
}

fn nonempty(value: Option<&str>) -> Option<&str> {
    value.map(str::trim).filter(|value| !value.is_empty())
}

pub fn account_credential_path() -> anyhow::Result<std::path::PathBuf> {
    Ok(crate::storage::app_config_dir()?.join(JCODE_ENV_FILE))
}

/// Re-harden and verify the hosted account file after every credential mutation.
/// This is deliberately an explicit postcondition even though the shared secret
/// writer also applies owner-only permissions.
pub fn ensure_account_credential_permissions() -> anyhow::Result<()> {
    let path = account_credential_path()?;
    if !path.exists() {
        return Ok(());
    }
    crate::storage::harden_secret_file_permissions(&path);

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(&path)?.permissions().mode() & 0o777;
        if mode & 0o077 != 0 {
            anyhow::bail!(
                "jcode account credential file has unsafe permissions {:03o}; expected owner-only access",
                mode
            );
        }
    }
    Ok(())
}

pub fn has_router_base() -> bool {
    configured_api_base().is_some()
}

pub fn is_runtime_mode_enabled() -> bool {
    jcode_env::var(JCODE_SUBSCRIPTION_ACTIVE_ENV)
        .ok()
        .map(|value| {
            matches!(
                value.trim().to_ascii_lowercase().as_str(),
                "1" | "true" | "yes"
            )
        })
        .unwrap_or(false)
}

pub fn apply_runtime_env() {
    crate::env::set_var(JCODE_SUBSCRIPTION_ACTIVE_ENV, "1");
    crate::env::set_var(
        "JCODE_OPENROUTER_API_BASE",
        configured_api_base().unwrap_or_else(|| DEFAULT_JCODE_API_BASE.to_string()),
    );
    crate::env::set_var("JCODE_OPENROUTER_API_KEY_NAME", JCODE_API_KEY_ENV);
    crate::env::set_var("JCODE_OPENROUTER_ENV_FILE", JCODE_ENV_FILE);
    crate::env::set_var("JCODE_OPENROUTER_CACHE_NAMESPACE", JCODE_CACHE_NAMESPACE);
    crate::env::set_var("JCODE_OPENROUTER_PROVIDER_FEATURES", "0");
    crate::env::set_var("JCODE_OPENROUTER_TRANSPORT_STATE", "jcode-subscription");
    crate::env::remove_var("JCODE_OPENROUTER_ALLOW_NO_AUTH");
    crate::env::remove_var("JCODE_OPENROUTER_PROVIDER");
    crate::env::remove_var("JCODE_OPENROUTER_NO_FALLBACK");
}

pub fn clear_runtime_env() {
    crate::env::remove_var(JCODE_SUBSCRIPTION_ACTIVE_ENV);
    crate::env::remove_var("JCODE_OPENROUTER_API_BASE");
    crate::env::remove_var("JCODE_OPENROUTER_API_KEY_NAME");
    crate::env::remove_var("JCODE_OPENROUTER_ENV_FILE");
    crate::env::remove_var("JCODE_OPENROUTER_CACHE_NAMESPACE");
    crate::env::remove_var("JCODE_OPENROUTER_PROVIDER_FEATURES");
    crate::env::remove_var("JCODE_OPENROUTER_TRANSPORT_STATE");
    crate::env::remove_var("JCODE_OPENROUTER_ALLOW_NO_AUTH");
    crate::env::remove_var("JCODE_OPENROUTER_PROVIDER");
    crate::env::remove_var("JCODE_OPENROUTER_NO_FALLBACK");
}

#[cfg(test)]
mod tests;
