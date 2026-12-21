// Purpose: Copy an existing provider selection or rebuild a fresh session from current configuration.
// Invariants: Ordinary forks preserve pins and route identity. New sessions reconsider defaults and retain an explicit initial selection.
// Outbound module/file tree:
// crates/jcode-base/src/provider/fork.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/provider/accessors.rs
// ├── crates/jcode-base/src/provider/account_failover.rs
// ├── crates/jcode-base/src/provider/account_failover/session.rs
// ├── crates/jcode-base/src/provider/external.rs
// ├── crates/jcode-base/src/provider/mod.rs
// ├── crates/jcode-base/src/provider/multi_provider.rs
// ├── crates/jcode-base/src/provider/provider_defaults.rs
// ├── crates/jcode-base/src/provider/route_switch.rs
// ├── crates/jcode-base/src/provider/startup.rs
// ├── crates/jcode-base/src/provider/startup/bootstrap.rs
// ├── crates/jcode-base/src/provider/startup/refresh.rs
// ├── crates/jcode-provider-core/src/lib.rs
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-base/src/provider/fork.rs
// ├── crates/jcode-base/src/provider/mod.rs
// ├── crates/jcode-base/src/provider/provider_impl.rs
// ├── crates/jcode-base/src/provider/tests/fork_identity.rs
// ├── crates/jcode-base/src/provider/tests/pool_billing.rs
// ├── crates/jcode-base/src/provider/tests/runtime_delegation.rs
// ├── crates/jcode-base/src/provider/tests/startup_pool.rs
// └── crates/jcode-base/src/provider/tests/startup_pool/defaults.rs
use super::*;

impl MultiProvider {
    pub(super) fn fork_model_switch_request(
        &self,
        active: ActiveProvider,
        current_model: &str,
    ) -> String {
        if self.provider_uses_oauth_accounts(active)
            && let Some(label) = self.selected_account_for_provider(active)
        {
            let method = if active == ActiveProvider::Claude {
                "claude-oauth"
            } else {
                "openai-oauth"
            };
            return format!("{method}@{label}:{current_model}");
        }
        let prefix = match active {
            ActiveProvider::Claude => {
                if let Some(anthropic) = self.anthropic_provider() {
                    // OAuth/ApiKey emit their canonical model prefix; Auto keeps
                    // the bare provider key (route without pinning a credential).
                    anthropic
                        .credential_mode()
                        .auth_route(jcode_provider_core::DualAuthProvider::Anthropic)
                        .map(|route| route.model_prefix())
                        .unwrap_or("claude")
                } else {
                    "claude"
                }
            }
            ActiveProvider::OpenAI => {
                if let Some(openai) = self.openai_provider() {
                    openai
                        .credential_mode()
                        .auth_route(jcode_provider_core::DualAuthProvider::OpenAI)
                        .map(|route| route.model_prefix())
                        .unwrap_or("openai")
                } else {
                    "openai"
                }
            }
            ActiveProvider::Copilot => "copilot",
            ActiveProvider::Antigravity => "antigravity",
            ActiveProvider::Gemini => "gemini",
            ActiveProvider::Cursor => "cursor",
            ActiveProvider::ClaudeCode => "claude-code",
            ActiveProvider::Bedrock => "bedrock",
            ActiveProvider::OpenRouter => {
                if let Some(openrouter) = self.active_openrouter_execution_provider()
                    && let Some((_provider, api_method, _detail)) =
                        openrouter.direct_openai_compatible_route_parts()
                    && let Some(profile_id) = api_method
                        .strip_prefix("openai-compatible:")
                        .map(str::trim)
                        .filter(|profile_id| !profile_id.is_empty())
                {
                    return format!("{profile_id}:{current_model}");
                }
                if let Some(openrouter) = self.openrouter_provider()
                    && let Some(provider_pin) = openrouter.explicit_provider_pin_for_current_model()
                {
                    return format!("openrouter:{current_model}@{provider_pin}");
                }
                "openrouter"
            }
        };
        format!("{prefix}:{current_model}")
    }
    pub(super) fn fork_current_session(&self) -> Arc<dyn Provider> {
        let fork_start = std::time::Instant::now();
        let current_model = self.model();
        let active = self.active_provider();

        let mut lap = std::time::Instant::now();
        let mut laps: Vec<(&str, u128)> = Vec::new();
        let mut mark = |name: &'static str, laps: &mut Vec<(&str, u128)>| {
            laps.push((name, lap.elapsed().as_millis()));
            lap = std::time::Instant::now();
        };
        mark("model_active", &mut laps);
        let anthropic = if self.anthropic_provider().is_some() {
            external::instantiate_expected_external_provider(external::ANTHROPIC_RUNTIME)
        } else {
            None
        };
        mark("anthropic", &mut laps);
        let openai = if self.openai_provider().is_some() {
            external::instantiate_expected_external_provider(external::OPENAI_RUNTIME)
        } else {
            None
        };
        mark("openai", &mut laps);
        let copilot_api = self.copilot_provider().map(|p| p.fork());
        let antigravity_provider = self
            .antigravity
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clone();
        let gemini_provider = self
            .gemini
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clone();
        mark("copy", &mut laps);
        let cursor_provider = if self
            .cursor
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .is_some()
        {
            external::instantiate_expected_external_provider(external::CURSOR_RUNTIME)
        } else {
            None
        };
        // Each fork gets independent Claude Code child state (its own
        // process and session), carrying the instance and model over.
        let claude_code_provider = self.claude_code_provider().map(|provider| provider.fork());
        mark("cursor", &mut laps);
        let bedrock_provider = if self.bedrock_provider().is_some() {
            Some(Arc::new(new_bedrock_provider()))
        } else {
            None
        };
        mark("bedrock", &mut laps);
        let openrouter = if self
            .openrouter
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .is_some()
        {
            external::instantiate_openrouter_runtime(external::OpenRouterRuntimeSpec::Default).ok()
        } else {
            None
        };

        mark("openrouter", &mut laps);
        let provider = Self {
            anthropic: RwLock::new(anthropic),
            openai: RwLock::new(openai),
            copilot_api: RwLock::new(copilot_api),
            antigravity: RwLock::new(antigravity_provider),
            gemini: RwLock::new(gemini_provider),
            cursor: RwLock::new(cursor_provider),
            claude_code: RwLock::new(claude_code_provider),
            bedrock: RwLock::new(bedrock_provider),
            openrouter: RwLock::new(openrouter),
            openai_compatible_profiles: RwLock::new(HashMap::new()),
            active_openai_compatible_profile: RwLock::new(None),
            session_id: RwLock::new(self.bound_session_id()),
            active: RwLock::new(active),
            startup_notices: RwLock::new(Vec::new()),
            initial_provider: self.initial_provider,
            catalog_scope: self.catalog_scope,
            routes_memo: Mutex::new(None),
            post_auth_refreshes_pending: Arc::clone(&self.post_auth_refreshes_pending),
            account_failover: self.account_failover.copy(),
        };

        let runtimes_ms = fork_start.elapsed().as_millis();
        let catalog_start = std::time::Instant::now();
        provider.spawn_anthropic_catalog_refresh_if_needed();
        provider.spawn_openai_catalog_refresh_if_needed();
        let catalog_ms = catalog_start.elapsed().as_millis();
        let set_model_start = std::time::Instant::now();
        // Copilot's fork already copied its pin or automatic selection. Replaying
        // its current model would turn a temporary offline default into a pin.
        if active != ActiveProvider::Copilot {
            let switch_request = self.fork_model_switch_request(active, &current_model);
            let _ = provider.set_model(&switch_request);
        }
        // A fork continues this session, so it keeps this session's accounts.
        // `fork_for_new_session` deliberately does not: a new window starts on
        // the default account.
        for kind in AccountProviderKind::ALL {
            if let Some(pin) = self.account_pin(kind)
                && let Err(err) = provider.set_account_pin(kind, Some(pin))
            {
                crate::logging::warn(&format!(
                    "Failed to carry the {} account pin into a fork: {err:#}",
                    kind.key()
                ));
            }
        }
        crate::logging::info(&format!(
            "[TIMING] provider fork: runtimes={}ms ({}), catalog_spawn={}ms, set_model={}ms, total={}ms",
            runtimes_ms,
            laps.iter()
                .map(|(name, ms)| format!("{name}={ms}"))
                .collect::<Vec<_>>()
                .join(" "),
            catalog_ms,
            set_model_start.elapsed().as_millis(),
            fork_start.elapsed().as_millis()
        ));
        Arc::new(provider)
    }

    pub(super) fn fork_fresh_session(&self) -> Arc<dyn Provider> {
        // A shared server can outlive config changes made by a model picker in a
        // client process. Ordinary `fork()` intentionally preserves this
        // template's current selection, which is correct for resumed sessions and
        // in-flight helper work but stale for a brand-new session. Reconstruct the
        // orchestrator so the reloadable config cache and current auth state choose
        // the provider/model again.
        let mut provider = Self::new_fast();
        // Reconstruction uses the same composition root. Selection, home,
        // reloadable config and auth/catalog revisions remain part of the key.
        provider.catalog_scope = self.catalog_scope;

        // An explicit CLI initial provider/model remains the starting selection
        // for new sessions, while each session can switch freely afterward.
        if self.initial_provider.is_some() && !self.automatic_model_fallback() {
            let active = self.active_provider();
            let current_model = self.model();
            let switch_request = self.fork_model_switch_request(active, &current_model);
            if let Err(error) = provider.set_model(&switch_request) {
                crate::logging::warn(&format!(
                    "Failed to preserve initial provider model '{}' for new session: {}",
                    switch_request, error
                ));
            }
        }

        Arc::new(provider)
    }
}
