// Purpose: Select pinned or automatic credentials, track the request route and derive endpoint-specific catalog scopes.
// Invariants: Never fall through from an explicit OAuth pin to another account or mutate a tenant credential.
// Outbound module/file tree:
// crates/jcode-provider-anthropic-runtime/src/credentials.rs
// ├── crates/jcode-base/src/lib.rs
// ├── crates/jcode-provider-anthropic-runtime/src/lib.rs
// ├── crates/jcode-provider-anthropic-runtime/src/oauth_credentials.rs
// ├── crates/jcode-provider-core/src/lib.rs
// ├── external: anyhow [runtime]
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-provider-anthropic-runtime/src/credentials.rs
// ├── crates/jcode-provider-anthropic-runtime/src/account_binding_tests.rs
// ├── crates/jcode-provider-anthropic-runtime/src/anthropic_tests/accounts.rs
// ├── crates/jcode-provider-anthropic-runtime/src/anthropic_tests/endpoint.rs
// ├── crates/jcode-provider-anthropic-runtime/src/anthropic_tests/quota.rs
// ├── crates/jcode-provider-anthropic-runtime/src/anthropic_tests_additional_tests.rs
// ├── crates/jcode-provider-anthropic-runtime/src/catalog.rs
// ├── crates/jcode-provider-anthropic-runtime/src/context_window.rs
// ├── crates/jcode-provider-anthropic-runtime/src/lib.rs
// ├── crates/jcode-provider-anthropic-runtime/src/messages.rs
// ├── crates/jcode-provider-anthropic-runtime/src/provider.rs
// └── crates/jcode-provider-anthropic-runtime/src/tenant_tests.rs
use super::*;

impl AnthropicProvider {
    /// Resolve a usable access token (OAuth or API key) and whether it is OAuth.
    ///
    /// Exposed for the provider-doctor's native Claude driver so it can validate
    /// the credential and fetch the live model catalog through the exact same
    /// resolution path the runtime uses. Returns the bearer token and an
    /// `is_oauth` flag so callers can pick the matching catalog endpoint.
    pub async fn resolve_access_token_for_doctor(&self) -> Result<(String, bool)> {
        self.get_access_token().await
    }

    /// Pin the credential mode (OAuth vs API key) for a provider-doctor run.
    ///
    /// The `claude` login provider is specifically the OAuth/subscription path,
    /// while `claude-api` is the API-key path. The doctor must test the path
    /// implied by the provider id under test, regardless of what
    /// `JCODE_RUNTIME_PROVIDER` happens to be in the current process (e.g. a
    /// self-dev session may have it set to `claude-api`). This also updates
    /// `JCODE_RUNTIME_PROVIDER` so any provider instances the probes build
    /// afterwards inherit the same mode. Errors if the requested credential is
    /// not available, so the doctor can record a clear AUTH failure.
    pub fn pin_credential_mode_for_doctor(&self, oauth: bool) -> Result<()> {
        let mode = if oauth {
            AnthropicCredentialMode::OAuth
        } else {
            AnthropicCredentialMode::ApiKey
        };
        self.set_credential_mode(mode)
    }

    pub(super) fn direct_api_key(&self) -> Result<String> {
        if let Some(spec) = &self.tenant {
            anyhow::ensure!(!spec.oauth, "tenant credential is OAuth, not API key");
            return Ok(spec.access_token.clone());
        }
        if let (Some(login), Some(name)) = (&self.profile_login, &self.profile_name) {
            return login
                .key()
                .with_context(|| format!("Anthropic-compatible profile '{name}' has no API key"));
        }
        match &self.profile_api_key {
            Some(Ok(key)) => Ok(key.clone()),
            Some(Err(err)) => anyhow::bail!(err.clone()),
            None => load_anthropic_api_key(),
        }
    }

    /// Get the access token from credentials
    /// Supports both OAuth tokens and direct API keys
    /// Automatically refreshes OAuth tokens when expired
    pub(super) async fn get_access_token(&self) -> Result<(String, bool)> {
        self.request_credential.store(0, Ordering::Release);
        let result = self.resolve_access_token().await;
        if let Ok((_, is_oauth)) = &result {
            self.request_credential
                .store(if *is_oauth { 1 } else { 2 }, Ordering::Release);
        }
        result
    }

    async fn resolve_access_token(&self) -> Result<(String, bool)> {
        if let Some(spec) = &self.tenant {
            return Ok((spec.access_token.clone(), spec.oauth));
        }
        let mode = *self.credential_mode.read().await;

        // Explicit API-key mode: use the direct API key and surface an error if
        // one is not configured (never silently fall back to OAuth).
        if matches!(mode, AnthropicCredentialMode::ApiKey) {
            let key = self.direct_api_key()?;
            return Ok((key, false)); // false = not OAuth
        }

        // Auto mode prefers OAuth (Claude subscription), but only while those
        // credentials can actually produce a usable access token. A stale
        // jcode OAuth account may still deserialize successfully even after its
        // refresh token has been revoked. Treating that as "OAuth available"
        // prevented the configured API key from ever being tried and made
        // imported Claude Code sessions fail with a 401 on their first turn.
        if matches!(mode, AnthropicCredentialMode::Auto) {
            match self.get_oauth_access_token().await {
                Ok(token) => return Ok(token),
                Err(oauth_err) => match self.direct_api_key() {
                    Ok(key) => {
                        jcode_base::logging::warn(&format!(
                            "Claude OAuth is unusable in automatic credential mode ({oauth_err:#}); falling back to the configured Anthropic API key"
                        ));
                        return Ok((key, false));
                    }
                    Err(_) => return Err(oauth_err),
                },
            }
        }

        self.get_oauth_access_token().await
    }

    pub(super) fn load_oauth_credentials(&self) -> Result<auth::claude::ClaudeCredentials> {
        load_scoped_claude_credentials(&self.account_pin).map(|(credentials, _)| credentials)
    }

    #[cfg(test)]
    pub(super) fn oauth_refresh_label(&self) -> Option<String> {
        if self.tenant.is_some() {
            return None;
        }
        self.resolved_claude_label()
    }

    pub(super) fn resolved_claude_label(&self) -> Option<String> {
        self.account_pin
            .resolved_label()
            .or_else(|| {
                self.account_pin
                    .get()
                    .and_then(|pin| auth::claude::resolve_pin(&pin))
            })
            .or_else(auth::claude::default_account_label)
    }

    pub(super) fn catalog_scope_for_route(&self, oauth: bool) -> String {
        if self.tenant.is_some() {
            return format!("tenant-session::{}", self.oauth_session_id);
        }
        if oauth {
            let label = self
                .pinned_oauth_label()
                .or_else(auth::claude::active_account_label)
                .unwrap_or_else(|| "default".to_string());
            let endpoint = oauth_api_url();
            #[cfg(test)]
            let endpoint = self
                .direct_transport
                .oauth_api_url
                .clone()
                .unwrap_or(endpoint);
            jcode_base::provider::anthropic_catalog_scope_for_endpoint(true, &label, &endpoint)
        } else {
            match self.direct_api_key() {
                Ok(key) => jcode_base::provider::anthropic_catalog_scope_for_endpoint(
                    false,
                    &key,
                    &self.direct_transport.api_url,
                ),
                Err(_) => "api-key::unavailable".to_string(),
            }
        }
    }

    pub(super) async fn get_oauth_access_token(&self) -> Result<(String, bool)> {
        if let Some(spec) = &self.tenant {
            anyhow::ensure!(spec.oauth, "tenant credential is API key, not OAuth");
            return Ok((spec.access_token.clone(), true));
        }
        // A removed explicit account must fail closed, even with a fresh cache.
        if let Some(label) = self.pinned_oauth_label() {
            let mut cached = self.credentials.write().await;
            let stored = auth::claude::load_credentials_for_account(&label)?;
            if cached.as_ref().is_some_and(|old| {
                old.access_token != stored.access_token
                    || old.refresh_token != stored.refresh_token
                    || old.expires_at != stored.expires_at
            }) {
                // /cloud imports happen in another process. Discard the old
                // daemon snapshot and validate the newly stored account below.
                *cached = None;
            }
        }
        // An explicit OAuth binding must fail closed when its account is
        // removed, even with a fresh cache. Window pins in Auto mode fall back
        // to the default account inside the resolver instead.
        if *self.credential_mode.read().await == AnthropicCredentialMode::OAuth
            && let Some(pin) = self.account_pin.get()
        {
            auth::claude::load_credentials_scoped(AccountScope::Pinned(&pin))?;
        }
        resolve_oauth_access_token(&self.credentials, &self.account_pin).await
    }

    pub(crate) fn set_credential_mode(&self, mode: AnthropicCredentialMode) -> Result<()> {
        anyhow::ensure!(self.tenant.is_none(), "tenant credential mode is immutable");
        match mode {
            AnthropicCredentialMode::Auto => {}
            AnthropicCredentialMode::ApiKey => {
                // Named Anthropic-compatible profiles capture their key when
                // the runtime is constructed. The startup path may clear the
                // profile environment after construction, so validating the
                // process-global key here can reject a valid profile.
                self.direct_api_key()?;
            }
            AnthropicCredentialMode::OAuth => {
                self.load_oauth_credentials()
                    .context("Failed to load Claude credentials")?;
            }
        }
        let mut mode_guard = self.credential_mode.try_write().map_err(|_| {
            anyhow::anyhow!(
                "Cannot change Anthropic credential mode while a request is in progress"
            )
        })?;
        *mode_guard = mode;
        self.request_credential.store(0, Ordering::Release);
        drop(mode_guard);
        if let Ok(mut cached) = self.credentials.try_write() {
            *cached = None;
        }
        // Keep the runtime provider identity in sync with the explicit credential
        // choice so UI surfaces (model picker, header widget) report the auth
        // method that requests will actually use, instead of inferring it from
        // credential presence. `Auto` leaves the existing identity untouched.
        if let Some(route) = mode.auth_route(jcode_provider_core::DualAuthProvider::Anthropic) {
            jcode_base::env::set_var("JCODE_RUNTIME_PROVIDER", route.runtime_provider_key());
        }
        // Drop any cached auth snapshot so surfaces that still consult the cheap
        // cached probe (auto-mode resolution, usage availability, account labels)
        // re-derive from the new credential choice on their next read instead of
        // lingering on a snapshot taken before the switch.
        jcode_base::auth::AuthStatus::invalidate_cached_status();
        Ok(())
    }

    pub(crate) fn credential_mode_snapshot(&self) -> AnthropicCredentialMode {
        self.credential_mode
            .try_read()
            .map(|mode| *mode)
            .unwrap_or(AnthropicCredentialMode::Auto)
    }

    pub(super) fn pinned_oauth_label(&self) -> Option<String> {
        self.account_pin.get().map(|pin| pin.label)
    }
}
