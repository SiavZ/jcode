// Purpose: Define synchronous Provider methods for runtime identity, billing attribution, model selection and catalog snapshots.
// Invariants: The stable provider key stays separate from display labels. Unpinned runtimes report no explicit credential and snapshot defaults use the provider hooks.
// Outbound module/file tree:
// crates/jcode-provider-core/src/provider/catalog.rs
// ├── crates/jcode-provider-core/src/credentials.rs
// ├── crates/jcode-provider-core/src/model_catalog.rs
// ├── crates/jcode-provider-core/src/models.rs
// ├── crates/jcode-provider-core/src/route_selection.rs
// └── external: anyhow [runtime]
// Inbound consuming file tree:
// crates/jcode-provider-core/src/provider/catalog.rs
// ├── crates/jcode-provider-core/src/provider.rs
// ├── crates/jcode-provider-core/src/provider/runtime.rs
// └── crates/jcode-provider-core/src/provider/settings.rs
macro_rules! catalog_methods {
    () => {
        /// Get the provider name.
        ///
        /// This is the stable, machine-facing identifier (e.g. `"openrouter"`,
        /// `"claude"`). Several surfaces key billing and routing decisions off this
        /// value, so it must stay constant for a given provider class even when the
        /// underlying runtime is a specific OpenAI-compatible profile. Use
        /// [`Provider::display_name`] for anything shown to the user.
        fn name(&self) -> &str;

        /// Human-facing provider label for the *current runtime selection*.
        ///
        /// Defaults to [`Provider::name`]. Provider orchestrators that multiplex
        /// several backends behind one `name()` (notably the OpenRouter slot, which
        /// also serves direct OpenAI-compatible profiles such as NVIDIA NIM or
        /// DeepSeek) override this so the UI reflects the profile the user actually
        /// selected at runtime instead of a fixed aggregator label.
        fn display_name(&self) -> String {
            self.name().to_string()
        }

        /// Opaque process-local identity for safely sharing a complete catalog.
        ///
        /// Equal identities must imply equal catalog rows, availability, display
        /// names and active selection. Include configuration scope and every auth,
        /// account and catalog revision affecting those values. Never include raw
        /// credentials. Consumers must still bound reuse by a short TTL and account
        /// for their own enrichment revisions. Arbitrary providers opt out by default.
        fn catalog_sharing_identity(&self) -> Option<String> {
            None
        }

        /// Get the model identifier being used.
        fn model(&self) -> String {
            "unknown".to_string()
        }

        /// Model confirmed by the latest inference, when a relay knows it. This
        /// is display metadata, never the model to persist, pin or send next.
        fn serving_model(&self) -> Option<String> {
            None
        }

        /// Actual upstream family behind a runtime wrapper, not the transport's
        /// name and not an inference from the model's spelling.
        fn serving_provider(&self) -> Option<String> {
            None
        }

        /// Non-billing method observed by the executing transport. No credential
        /// probes here: this can be read on the display path. Dual-auth providers
        /// already report their authoritative credential via ModelChanged.
        fn serving_auth_method(&self) -> Option<ServingAuth> {
            None
        }

        /// Display name of the workspace executor selected by a relay, when
        /// confirmed by this session's active worker. Never a routing authority.
        fn execution_machine(&self) -> Option<String> {
            None
        }

        /// Human-readable description of the auth method the active provider will
        /// actually use for the next request (e.g. "OAuth" or "API key"), or `None`
        /// when there is no meaningful OAuth-vs-API-key distinction. UI surfaces use
        /// this to report the auth method accurately instead of inferring it from
        /// which credentials happen to be configured.
        fn active_auth_method_label(&self) -> Option<&'static str> {
            self.active_resolved_credential()
                .map(ResolvedCredential::auth_method_label)
        }

        /// The credential the active provider will actually use for the next
        /// request, when the provider supports both OAuth and API-key auth
        /// (Anthropic, OpenAI and Gemini). Returns `None` for providers with no
        /// OAuth-vs-API-key ambiguity.
        ///
        /// This is the authoritative, server-side answer to "subscription or
        /// cost-based billing?". It is computed from the provider's live credential
        /// mode rather than re-derived from credential probes or env strings, so
        /// every surface (header tag, info-widget usage, model-switch line) and
        /// every transport (local or remote) agrees. Remote clients receive the
        /// resolved value over the wire instead of guessing from a provider name.
        fn active_resolved_credential(&self) -> Option<ResolvedCredential> {
            None
        }

        /// The credential the active dual-auth provider (Anthropic / OpenAI) will
        /// use *when the user has explicitly pinned one* (OAuth or API key), without
        /// resolving "auto".
        ///
        /// Unlike [`Provider::active_resolved_credential`], this never touches disk
        /// or env to resolve an auto/default choice: it returns `Some` only for an
        /// explicit in-memory pin and `None` for auto mode (or providers with no
        /// OAuth-vs-API-key ambiguity). UI surfaces that rebuild every frame (the
        /// info widget) use it to reflect an explicit OAuth<->API switch instantly
        /// while leaving the cheap cached heuristic to handle the auto case.
        fn active_explicit_credential(&self) -> Option<ResolvedCredential> {
            None
        }

        /// Bind this runtime to a saved OAuth account without changing the global login.
        /// Implementations must preserve the binding through credential refresh and forks.
        fn set_oauth_account(&self, label: Option<&str>) -> Result<()> {
            if label.is_some() {
                anyhow::bail!("This provider does not support named OAuth accounts");
            }
            Ok(())
        }

        /// Authoritative API method for relay or dual-auth runtimes whose display
        /// name does not identify the selected upstream. Never infer a billing
        /// identity from a generic relay name or another account's global login.
        fn active_route_api_method(&self) -> Option<String> {
            None
        }

        /// Stable account-pool key of the credential that served the most recent
        /// request (e.g. `claude:work`, `anthropic-api`), when the runtime rotates
        /// across several accounts. Display and usage attribution only.
        fn serving_account_key(&self) -> Option<String> {
            None
        }

        /// The explicitly bound OAuth account, independent of the global active login.
        fn oauth_account_label(&self) -> Option<String> {
            None
        }

        /// Saved OAuth account this runtime's cached credential actually belongs
        /// to, bound or not. For display and usage attribution only; an unbound
        /// session keeps the login it loaded even after the global account moves.
        fn serving_oauth_account_label(&self) -> Option<String> {
            self.oauth_account_label()
        }

        /// Email belonging to this runtime's actual cached OAuth credential.
        /// Return `None` for API keys, unknown credentials, or unknown identity.
        /// Implementations must not fall back to the globally active saved account.
        fn active_oauth_account_email(&self) -> Option<String> {
            None
        }

        /// Whether this provider path can safely receive `ContentBlock::Image` inputs.
        fn supports_image_input(&self) -> bool {
            false
        }

        /// Whether this specific model and transport understand native video input.
        fn supports_video_input(&self) -> bool {
            false
        }

        /// Whether this provider path natively supports deferred tool definitions
        /// (`ToolDefinition::defer_loading`) loaded by `ContentBlock::ToolReference`
        /// without invalidating the prompt cache. Providers that return false must
        /// tolerate (and drop) deferred definitions and reference blocks.
        fn supports_deferred_tools(&self) -> bool {
            false
        }

        /// Set the model to use (returns error if model not supported).
        fn set_model(&self, _model: &str) -> Result<()> {
            Err(anyhow::anyhow!(
                "This provider does not support model switching"
            ))
        }

        /// Set an already-routed runtime ID on a bound provider. A leading
        /// component of the ID is data, even if it matches a profile name.
        fn set_model_id(&self, model: &str) -> Result<()> {
            self.set_model(model)
        }

        /// Select a structured model route.
        ///
        /// Most single-runtime providers can treat this as `set_model(model)`. Provider
        /// orchestrators should override this to activate the exact runtime identified
        /// by [`RouteSelection::runtime_key`] instead of reparsing a lossy model string.
        fn set_route_selection(&self, selection: &RouteSelection) -> Result<()> {
            self.set_model(&selection.routed_model_spec())
        }

        /// A quality-first onboarding route is not a manual model choice.
        fn set_onboarding_route(&self, selection: &RouteSelection) -> Result<()> {
            self.set_route_selection(selection)?;
            self.set_automatic_model_fallback_for(&selection.model, Some(&selection.api_method));
            Ok(())
        }

        /// Tenant policies are independent. Retrying on the same account is not consent to rotate.
        fn set_automatic_account_failover(&self, _enabled: bool) {}
        /// Some(true) identifies an automatic default. None means a legacy client
        /// whose choice is unknown, never permission to change models silently.
        fn set_automatic_model_fallback(&self, _enabled: Option<bool>) {}
        fn automatic_model_fallback(&self) -> bool {
            false
        }
        fn set_automatic_model_fallback_for(&self, _model: &str, _method: Option<&str>) {}
        /// Selection intent, independent of the account's current availability.
        fn automatic_account_failover(&self) -> bool {
            false
        }
        /// Change relay policy only if this model and credential are still active.
        fn set_account_failover_for(&self, _model: &str, _method: &str, _enabled: bool) -> bool {
            false
        }
        fn set_retry_recoverable_rate_limits(&self, _enabled: bool) {}

        /// List available models for this provider.
        fn available_models(&self) -> Vec<&'static str> {
            vec![]
        }

        /// List available models for display/autocomplete (may be dynamic).
        fn available_models_display(&self) -> Vec<String> {
            self.available_models()
                .iter()
                .map(|m| (*m).to_string())
                .filter(|model| is_listable_model_name(model))
                .collect()
        }

        /// List models that should participate in cycle-model switching.
        fn available_models_for_switching(&self) -> Vec<String> {
            self.available_models()
                .iter()
                .map(|m| (*m).to_string())
                .collect()
        }

        /// List known providers for a model (OpenRouter-style @provider autocomplete).
        fn available_providers_for_model(&self, _model: &str) -> Vec<String> {
            Vec::new()
        }

        /// Provider details for model picker: Vec<(provider_name, detail_string)>.
        fn provider_details_for_model(&self, _model: &str) -> Vec<(String, String)> {
            Vec::new()
        }

        /// Return the currently preferred upstream provider.
        fn preferred_provider(&self) -> Option<String> {
            None
        }

        /// Get all model routes for the unified picker.
        fn model_routes(&self) -> Vec<ModelRoute> {
            Vec::new()
        }

        /// Capture the owned catalog at a single provider boundary. Providers with
        /// shared catalog storage can override this to reuse one memo lookup.
        fn model_catalog_snapshot(&self) -> ModelCatalogSnapshot {
            ModelCatalogSnapshot::new(
                Some(self.display_name()),
                Some(self.model()),
                self.available_models_display(),
                self.model_routes(),
            )
        }
    };
}

pub(super) use catalog_methods;
