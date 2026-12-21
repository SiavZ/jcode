// Purpose: Resolve startup model labels, effort choices and cache identity from remote metadata.
// Invariants: Prefer authoritative server values and avoid inferring credential policy from display hints.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/tui_state_remote_identity.rs
// ├── crates/jcode-base/src/config/cache.rs
// ├── crates/jcode-base/src/provider/models/model_catalog_state.rs
// ├── crates/jcode-base/src/provider/models_helpers_01.rs
// ├── crates/jcode-env/src/lib.rs
// ├── crates/jcode-provider-core/src/auth_mode.rs
// ├── crates/jcode-provider-core/src/credentials.rs
// ├── crates/jcode-provider-core/src/model_id.rs
// ├── crates/jcode-provider-core/src/provider.rs
// ├── crates/jcode-provider-core/src/reasoning.rs
// ├── crates/jcode-provider-core/src/selection/identity.rs
// ├── crates/jcode-tui/src/tui/app.rs
// ├── crates/jcode-tui/src/tui/app/helpers.rs
// ├── crates/jcode-tui/src/tui/app/runtime_types.rs
// ├── crates/jcode-tui/src/tui/app/tui_lifecycle_runtime.rs
// └── crates/jcode-tui/src/tui/connection.rs
use super::*;

const REMOTE_STARTUP_HEADER_DEBOUNCE: Duration = Duration::from_millis(400);

/// How long a routine `LoadingSession` phase may keep showing the known model
/// hint before the header falls back to the "loading session…" label. History
/// bootstrap normally lands in ~1s, so the common spawn path never flashes a
/// transient loading label; genuinely stuck loads still surface after this
/// grace period.
const REMOTE_LOADING_HEADER_GRACE: Duration = Duration::from_secs(3);

impl App {
    fn sanitize_remote_model_hint(model: Option<String>) -> Option<String> {
        model
            .map(|model| model.trim().to_string())
            .filter(|model| !model.is_empty() && !model.eq_ignore_ascii_case("unknown"))
    }

    pub(in crate::tui::app) fn configured_remote_provider_hint(&self) -> Option<String> {
        if crate::tui::is_ssh_remote() {
            return None;
        }
        jcode_env::var("JCODE_PROVIDER")
            .ok()
            .or_else(|| crate::config::config().provider.default_provider.clone())
            .map(|provider| provider.trim().to_string())
            .filter(|provider| !provider.is_empty())
    }

    fn configured_remote_model_hint(&self) -> Option<String> {
        if crate::tui::is_ssh_remote() {
            return None;
        }
        Self::sanitize_remote_model_hint(
            jcode_env::var("JCODE_MODEL")
                .ok()
                .or_else(|| crate::config::config().provider.default_model.clone()),
        )
    }

    pub(in crate::tui::app) fn effective_remote_provider_model(&self) -> Option<String> {
        if crate::tui::is_ssh_remote() {
            return Self::sanitize_remote_model_hint(self.remote_provider_model.clone());
        }
        Self::sanitize_remote_model_hint(self.remote_provider_model.clone())
            .or_else(|| Self::sanitize_remote_model_hint(self.session.model.clone()))
            .or_else(|| self.configured_remote_model_hint())
    }

    /// Provider/model identity used for reasoning-effort UI decisions in remote
    /// mode. Prefers the server-reported values, falling back to the same hints
    /// the header uses (session stub, `JCODE_MODEL`, config default) so effort
    /// cycling works during the pre-History bootstrap window instead of
    /// reporting "not available" until the server payload settles.
    pub(in crate::tui::app) fn remote_effort_identity(&self) -> (Option<String>, Option<String>) {
        let model = self.effective_remote_provider_model();
        let provider = self.remote_provider_name.clone().or_else(|| {
            model
                .as_deref()
                .and_then(|model| {
                    crate::provider::provider_for_model_with_hint(model, None).map(str::to_string)
                })
                .or_else(|| self.configured_remote_provider_hint())
        });
        (provider, model)
    }

    /// Available reasoning efforts for the active remote provider/model.
    ///
    /// For Antigravity, uses the live remote catalog routes when available so
    /// newly discovered models expose their exact sibling effort tiers, falling
    /// back to static inference during the pre-catalog bootstrap window.
    pub(in crate::tui::app) fn remote_available_efforts(&self) -> Vec<&'static str> {
        let (provider_name, provider_model) = self.remote_effort_identity();
        if provider_name
            .as_deref()
            .is_some_and(|p| p.to_ascii_lowercase().contains("antigravity"))
            && let Some(model) = provider_model.as_deref()
            && !model.trim().is_empty()
            && !model.trim().eq_ignore_ascii_case("default")
        {
            let catalog_models: Vec<&str> = self
                .remote_model_options
                .iter()
                .filter(|route| {
                    route.available && route.provider.eq_ignore_ascii_case("antigravity")
                })
                .map(|route| route.model.as_str())
                .collect();
            if !catalog_models.is_empty() {
                return jcode_provider_core::antigravity_efforts_from_catalog(
                    model,
                    catalog_models,
                );
            }
        }
        if !crate::tui::is_ssh_remote()
            && let Some(provider) = provider_name.as_deref()
            && matches!(
                provider.to_ascii_lowercase().as_str(),
                "openai" | "codex" | "openai-oauth"
            )
            && let Some(model) = provider_model.as_deref()
        {
            let key = jcode_provider_core::model_id::canonical(model);
            if let Some(snapshot) = crate::provider::cached_openai_reasoning_efforts()
                && let Some(levels) = snapshot.get(&key)
            {
                return jcode_provider_core::reasoning::openai_model_efforts(&key, Some(levels));
            }
        }
        inferred_reasoning_efforts(provider_name.as_deref(), provider_model.as_deref())
    }

    /// Best-known current reasoning effort for the remote session. Falls back
    /// to the configured provider-family default when the server has not
    /// reported one yet, so pre-settle effort cycling starts from the value the
    /// session will actually use instead of assuming the maximum.
    pub(in crate::tui::app) fn remote_reasoning_effort_hint(&self) -> Option<String> {
        if let Some((_, effort)) = &self.remote_effort_state.requested {
            return Some(effort.clone());
        }
        if crate::tui::is_ssh_remote() {
            return self.remote_reasoning_effort.clone().or_else(|| {
                let (provider, model) = self.remote_effort_identity();
                if provider
                    .as_deref()
                    .is_some_and(|p| p.to_ascii_lowercase().contains("antigravity"))
                {
                    model.as_deref().and_then(|m| {
                        jcode_provider_core::split_antigravity_model_effort(m)
                            .map(|(_, effort)| effort.to_string())
                    })
                } else {
                    None
                }
            });
        }
        self.remote_reasoning_effort.clone().or_else(|| {
            let (provider, model) = self.remote_effort_identity();
            let provider = provider.unwrap_or_default().to_ascii_lowercase();
            let model = model.unwrap_or_default().to_ascii_lowercase();
            let cfg = &crate::config::config().provider;
            if provider.contains("antigravity") {
                jcode_provider_core::split_antigravity_model_effort(&model)
                    .map(|(_, effort)| effort.to_string())
            } else if provider.contains("anthropic")
                || provider.contains("claude")
                || model.starts_with("claude-")
            {
                cfg.anthropic_reasoning_effort.clone()
            } else if provider.contains("openai")
                || provider.contains("codex")
                || model.starts_with("gpt-")
            {
                cfg.openai_reasoning_effort.clone().or_else(|| {
                    let levels = jcode_provider_core::inferred_reasoning_efforts(
                        Some(&provider),
                        Some(&model),
                    );
                    jcode_provider_core::reasoning::preferred_openai_effort(&levels)
                        .map(str::to_owned)
                })
            } else {
                None
            }
        })
    }

    pub(super) fn remote_header_provider_model(&self) -> Option<String> {
        let effective_model = self.effective_remote_provider_model();

        self.remote_startup_phase
            .as_ref()
            .and_then(|phase| {
                let elapsed = self
                    .remote_startup_phase_started
                    .map(|started| started.elapsed())
                    .unwrap_or_default();

                // Routine bootstrap phases (connecting, then loading the
                // session history) should not repaint the header when we
                // already know which model this session runs: the pre-settle
                // flicker ("model -> loading session… -> model") reads as
                // instability. Keep showing the model and only surface the
                // phase label once it overstays its expected budget.
                match phase {
                    super::super::RemoteStartupPhase::Connecting if effective_model.is_some() => {
                        return effective_model.clone();
                    }
                    super::super::RemoteStartupPhase::LoadingSession
                        if effective_model.is_some() && elapsed < REMOTE_LOADING_HEADER_GRACE =>
                    {
                        return effective_model.clone();
                    }
                    _ => {}
                }

                let should_defer_header =
                    matches!(phase, super::super::RemoteStartupPhase::Connecting)
                        && elapsed < REMOTE_STARTUP_HEADER_DEBOUNCE;

                if should_defer_header {
                    None
                } else {
                    Some(phase.header_label_with_elapsed(elapsed))
                }
            })
            .or(effective_model)
            .or_else(|| {
                (self.remote_session_id.is_some() || self.connection_type.is_some())
                    .then(|| "connected".to_string())
            })
    }

    pub(super) fn remote_header_provider_name(&self) -> Option<String> {
        let configured_provider_hint = self.configured_remote_provider_hint();
        self.remote_provider_name
            .clone()
            .or_else(|| {
                self.effective_remote_provider_model().and_then(|model| {
                    crate::provider::provider_for_model_with_hint(&model, None)
                        .or(configured_provider_hint.as_deref())
                        .map(str::to_string)
                })
            })
            .filter(|provider| !provider.trim().is_empty())
    }

    /// Cache policy needs credential identity, not a display label or just OpenAI.
    pub(in crate::tui::app) fn cache_provider_identity(&self, provider: &str) -> String {
        if !provider.eq_ignore_ascii_case("openai") {
            return provider.to_string();
        }
        // Unlike a display hint, only authoritative credential metadata can
        // turn generic OpenAI into a documented API cache policy. Do not infer
        // a timer from credentials merely present on the client's machine.
        let credential = if self.uses_server_or_replay_metadata() {
            self.remote_resolved_credential.or_else(|| {
                self.session
                    .route_api_method
                    .as_deref()
                    .and_then(jcode_provider_core::AuthRoute::parse)
                    .filter(|route| {
                        route.active_provider() == jcode_provider_core::ActiveProvider::OpenAI
                    })
                    .map(|route| route.resolved_credential())
            })
        } else {
            // This helper also runs on every frame. Auto resolution can read
            // credentials from disk, so leave unpinned local routes unknown.
            self.provider.active_explicit_credential()
        };
        match credential {
            Some(jcode_provider_core::ResolvedCredential::ApiKey) => "openai-api".to_string(),
            Some(jcode_provider_core::ResolvedCredential::Oauth) => "openai-oauth".to_string(),
            None => "openai".to_string(),
        }
    }
}
