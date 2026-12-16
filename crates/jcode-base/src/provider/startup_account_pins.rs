// Purpose: Construct native provider slots with captured startup account identities.
// Invariants: Startup normalizes selectors. Applying a matching saved login revalidates the pin under the account store lock and preserves explicit API-key routing.
// Outbound module/file tree:
// crates/jcode-base/src/provider/startup_account_pins.rs
// ├── crates/jcode-base/src/auth/account_pins.rs
// ├── crates/jcode-base/src/auth/account_selectors.rs
// ├── crates/jcode-base/src/auth/account_store.rs
// ├── crates/jcode-base/src/auth/mod.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/provider/accessors.rs
// ├── crates/jcode-base/src/provider/external.rs
// ├── crates/jcode-base/src/provider/mod.rs
// ├── crates/jcode-base/src/provider/models.rs
// ├── crates/jcode-base/src/provider/startup.rs
// ├── crates/jcode-provider-core/src/lib.rs
// ├── external: anyhow [runtime]
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-base/src/provider/startup_account_pins.rs
// └── none

//! Purpose: Construct native provider slots with captured startup account identities.
use super::*;
impl MultiProvider {
    pub(super) fn startup_account_runtime(
        key: &str,
        pin: Option<&AccountPin>,
        kind: AccountProviderKind,
    ) -> Option<Arc<dyn Provider>> {
        let runtime = external::instantiate_expected_external_provider(key)?;
        if let Some(pin) = pin
            && let Err(error) = runtime.set_account_pin(kind, Some(pin.clone()))
        {
            crate::logging::warn(&format!(
                "Could not initialize startup {key} account: {error:#}"
            ));
            return None;
        }
        Some(runtime)
    }
    pub fn with_startup_account_pins(
        prefer_openai: bool,
        requested: &std::collections::BTreeMap<String, AccountPin>,
    ) -> Result<Self> {
        let pins = auth::account_selectors::normalize(requested)?;
        let provider = Self::new_with_startup_pins(auth::AuthStatus::check_fast(), &pins);
        for (family, pin) in &pins {
            let kind = AccountProviderKind::from_key(family)
                .ok_or_else(|| anyhow!("Unknown startup account provider"))?;
            anyhow::ensure!(
                provider
                    .account_pin(kind)
                    .as_ref()
                    .is_some_and(|actual| actual == pin
                        || (pin.record_id.is_some() && actual.record_id == pin.record_id)),
                "The requested {family} account could not be initialized"
            );
        }
        if provider.initial_provider.is_none()
            && prefer_openai
            && provider.openai_provider().is_some()
        {
            *provider.active.write().unwrap_or_else(|p| p.into_inner()) = ActiveProvider::OpenAI;
        }
        Ok(provider)
    }
    /// Create with explicit initial provider preference
    pub fn with_preference(prefer_openai: bool) -> Self {
        let provider = Self::new();
        if provider.initial_provider.is_none()
            && prefer_openai
            && provider.openai_provider().is_some()
        {
            *provider
                .active
                .write()
                .unwrap_or_else(|poisoned| poisoned.into_inner()) = ActiveProvider::OpenAI;
        }
        provider
    }

    pub fn with_preference_fast(prefer_openai: bool) -> Self {
        let provider = Self::new_fast();
        if provider.initial_provider.is_none()
            && prefer_openai
            && provider.openai_provider().is_some()
        {
            *provider
                .active
                .write()
                .unwrap_or_else(|poisoned| poisoned.into_inner()) = ActiveProvider::OpenAI;
        }
        provider
    }
}

/// Bind the captured account before model capability checks, preserving explicit API billing.
pub fn apply_model(
    provider: &dyn Provider,
    model: &str,
    requested: &std::collections::BTreeMap<String, AccountPin>,
) -> Result<()> {
    use jcode_provider_core::{AuthMode, CredentialMode, DualAuthProvider};
    let explicit = explicit_model_provider_prefix(model);
    let current = AccountProviderKind::from_key(provider.name())
        .or_else(|| (provider.name() == "Claude Code").then_some(AccountProviderKind::ClaudeCode));
    let (kind, bare, mode) = if let Some((target, prefix, bare)) = explicit {
        let kind = if target == ActiveProvider::ClaudeCode {
            Some(AccountProviderKind::ClaudeCode)
        } else {
            DualAuthProvider::from_active_provider(target)
                .and_then(|native| AccountProviderKind::from_key(native.bare_model_prefix()))
        };
        (
            kind,
            bare,
            jcode_provider_core::AuthRoute::parse_explicit_credential_prefix(prefix)
                .map(|route| route.mode),
        )
    } else if model.contains(':') || model.contains('@') {
        return provider.set_model(model);
    } else if current == Some(AccountProviderKind::ClaudeCode)
        && requested.contains_key("claude-code")
    {
        (current, model, None)
    } else {
        (
            models::provider_for_model(model)
                .and_then(AccountProviderKind::from_key)
                .or(current),
            model,
            None,
        )
    };
    let Some(kind) = kind else {
        return provider.set_model(model);
    };
    let Some(pin) = requested.get(kind.key()) else {
        return provider.set_model(model);
    };
    if mode == Some(AuthMode::ApiKey)
        || (mode.is_none()
            && current == Some(kind)
            && provider.credential_mode() == CredentialMode::ApiKey)
    {
        return provider.set_model(model);
    }
    let filename = if kind == AccountProviderKind::OpenAi {
        "openai-auth.json"
    } else {
        "auth.json"
    };
    let _lock = crate::auth::account_store::lock_home_store(filename)?;
    let pin = match kind {
        AccountProviderKind::Claude => auth::account_pins::normalize_claude_pin(pin)?,
        AccountProviderKind::OpenAi => auth::account_pins::normalize_openai_pin(pin)?,
        AccountProviderKind::ClaudeCode => auth::account_pins::normalize_claude_code_pin(pin)?,
    };
    let selection = RouteSelection {
        model: bare.to_owned(),
        runtime_key: match kind {
            AccountProviderKind::Claude => RuntimeKey::ClaudeOAuth,
            AccountProviderKind::OpenAi => RuntimeKey::OpenAIOAuth,
            AccountProviderKind::ClaudeCode => RuntimeKey::ClaudeCode {
                instance: Some(pin.label.clone()),
            },
        },
        api_method: match kind {
            AccountProviderKind::ClaudeCode => claude_code_api_method(Some(&pin.label)),
            _ => format!("{}-oauth@{}", kind.key(), pin.label),
        },
        provider_label: kind.key().into(),
        detail: String::new(),
    };
    provider.set_route_selection(&selection)
}
