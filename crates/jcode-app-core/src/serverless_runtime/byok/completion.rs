//! Purpose: Implement provider completion, route selection and forked model settings.
//! Invariants: Explicit account choices respect cooldowns. Automatic selection follows the current manifest and stops on a revision mismatch.
//! Outbound module/file tree:
//! crates/jcode-app-core/src/serverless_runtime/byok/completion.rs
//! ├── crates/jcode-app-core/src/serverless_runtime/byok.rs
//! ├── crates/jcode-app-core/src/serverless_runtime/exact_route.rs
//! ├── crates/jcode-app-core/src/serverless_runtime/routing.rs
//! ├── crates/jcode-base/src/message.rs
//! ├── crates/jcode-base/src/provider/mod.rs
//! ├── crates/jcode-env/src/lib.rs
//! ├── crates/jcode-provider-core/src/lib.rs
//! ├── external: anyhow [runtime]
//! ├── external: async-trait [runtime]
//! └── external: std [runtime]
use super::*;

#[async_trait::async_trait]
impl Provider for ByokTenantProvider {
    fn supports_video_input(&self) -> bool {
        self.provider_name == "openai" && crate::message::video::astra(&self.model())
    }

    // The gateway owns the native tool loop and sees its full history. The
    // submitting relay only sees final answers and cannot compact these rounds.
    fn supports_compaction(&self) -> bool {
        true
    }

    async fn complete(
        &self,
        messages: &[crate::message::Message],
        tools: &[crate::message::ToolDefinition],
        system: &str,
        _resume_session_id: Option<&str>,
    ) -> Result<crate::provider::EventStream> {
        require_supported_byok_provider(&self.provider_name)?;
        let exact = self
            .exact_route
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone();
        // A tenant upload replaces the entire manifest. Re-resolve the stable
        // identity, never the old slot, before the *next inference*. Nothing
        // below catches an upstream error, an exposed stream or a tool result.
        let mut snapshot = self.fetch_routing().await?;
        let mut revision_pin = None;
        let mut revisions_left = 2;
        let mut waits = [250, 500, 1000, 2000, 4000, 8000].into_iter();
        loop {
            let error = match self
                .complete_on_snapshot(
                    snapshot.as_ref(),
                    exact.clone(),
                    &mut revision_pin,
                    messages,
                    tools,
                    system,
                )
                .await
            {
                Ok(stream) => return Ok(stream),
                Err(error) => error,
            };
            // A bare model or auth-mode request can bind a different primary
            // (even a metered API key) on the new revision. Do not retarget it.
            if !exact.as_ref().is_some_and(|r| r.label.is_some()) {
                return Err(error);
            }
            let wait_for_sync = match error.downcast_ref::<VaultRouteError>() {
                Some(VaultRouteError::RevisionChanged) if revisions_left > 0 => {
                    revisions_left -= 1;
                    false
                }
                Some(VaultRouteError::RenewalUnavailable) => {
                    // The selected login still exists, so the ordinary missing-
                    // account 409/repost is inappropriate. Keep this turn and
                    // the interrupted account pin while the relay syncs once.
                    if !revision_pin
                        .as_deref()
                        .is_some_and(|key| self.vault_sync.request_renewal(key))
                    {
                        return Err(error);
                    }
                    true
                }
                Some(VaultRouteError::Missing) => {
                    // A new turn can still use the relay's ordinary 409 repair.
                    // A later round, including the first after a handoff, must
                    // stay on this agent. Older clients can also benefit from
                    // another session finishing its concurrent sync.
                    if !self.vault_sync.request() && self.serving_account_key().is_none() {
                        return Err(error);
                    }
                    true
                }
                _ => return Err(error),
            };
            // Poll metadata only. An unchanged snapshot must not trigger
            // another credential refresh or an upstream inference attempt.
            loop {
                if wait_for_sync {
                    let Some(delay) = waits.next() else {
                        return Err(error);
                    };
                    tokio::time::sleep(std::time::Duration::from_millis(delay)).await;
                }
                let Ok(Some(fresh)) = self.fetch_routing().await else {
                    return Err(error);
                };
                if fresh.routing.as_ref().is_none_or(|m| {
                    m.version != jcode_provider_core::VAULT_ROUTING_MANIFEST_VERSION
                }) {
                    return Err(error);
                }
                if snapshot
                    .as_ref()
                    .is_none_or(|old| fresh.routing_revision > old.routing_revision)
                {
                    snapshot = Some(fresh);
                    break;
                }
                if !wait_for_sync {
                    return Err(error);
                }
            }
        }
    }

    fn name(&self) -> &str {
        &self.provider_name
    }

    fn model(&self) -> String {
        self.exact_route
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .as_ref()
            .map(|route| route.model.clone())
            .unwrap_or_else(|| {
                let (key, fallback) = if self.provider_name == "openai" {
                    // gpt-4o-mini is rejected for ChatGPT (Codex) logins.
                    (
                        "JCODE_SERVERLESS_OPENAI_MODEL",
                        jcode_provider_core::DEFAULT_OPENAI_MODEL,
                    )
                } else {
                    ("JCODE_SERVERLESS_ANTHROPIC_MODEL", "claude-sonnet-4-6")
                };
                jcode_env::var(key).unwrap_or_else(|_| fallback.to_string())
            })
    }

    fn set_model(&self, model: &str) -> Result<()> {
        let route = exact_route::ExactRoute::parse(&self.provider_name, model, None)?;
        *self.exact_route.lock().unwrap_or_else(|e| e.into_inner()) = Some(route);
        Ok(())
    }

    fn set_route_selection(&self, selection: &jcode_provider_core::RouteSelection) -> Result<()> {
        let route = exact_route::ExactRoute::parse(
            &self.provider_name,
            &selection.model,
            Some(&selection.api_method),
        )?;
        *self.exact_route.lock().unwrap_or_else(|e| e.into_inner()) = Some(route);
        Ok(())
    }

    fn serving_account_key(&self) -> Option<String> {
        self.served_account
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }

    fn oauth_account_label(&self) -> Option<String> {
        self.exact_route
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .as_ref()
            .and_then(|route| route.label.clone())
    }

    fn reasoning_effort(&self) -> Option<String> {
        self.reasoning_effort
            .read()
            .unwrap_or_else(|p| p.into_inner())
            .clone()
    }

    fn set_automatic_account_failover(&self, enabled: bool) {
        self.allow_account_failover
            .store(enabled, std::sync::atomic::Ordering::Release);
    }

    fn set_automatic_model_fallback(&self, enabled: Option<bool>) {
        if let Some(route) = self
            .exact_route
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .as_mut()
        {
            route.allow_model_fallback = enabled;
        }
    }

    fn set_retry_recoverable_rate_limits(&self, enabled: bool) {
        self.retry_recoverable_rate_limits
            .store(enabled, std::sync::atomic::Ordering::Release);
    }

    fn set_reasoning_effort(&self, effort: &str) -> Result<()> {
        let effort = effort.trim().to_ascii_lowercase();
        let selected = if matches!(effort.as_str(), "" | "auto" | "default") {
            None
        } else {
            let effort = match effort.as_str() {
                "off" | "disabled" => "none",
                effort => effort,
            };
            anyhow::ensure!(
                self.available_efforts().contains(&effort),
                "unsupported tenant reasoning effort for selected model"
            );
            Some(effort.to_owned())
        };
        *self
            .reasoning_effort
            .write()
            .unwrap_or_else(|p| p.into_inner()) = selected;
        Ok(())
    }

    fn available_efforts(&self) -> Vec<&'static str> {
        jcode_provider_core::inferred_reasoning_efforts(
            Some(&self.provider_name),
            Some(&self.model()),
        )
    }

    fn fork(&self) -> Arc<dyn Provider> {
        Arc::new(Self {
            proxy_endpoint: self.proxy_endpoint.clone(),
            grant: self.grant.clone(),
            provider_name: self.provider_name.clone(),
            client: self.client.clone(),
            native_endpoint: self.native_endpoint.clone(),
            routing_state: Arc::clone(&self.routing_state),
            vault_sync: self.vault_sync.clone(),
            vault_routes: self.vault_routes.clone(),
            served_account: Arc::clone(&self.served_account),
            exact_route: std::sync::Mutex::new(
                self.exact_route
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .clone(),
            ),
            reasoning_effort: std::sync::RwLock::new(self.reasoning_effort()),
            retry_recoverable_rate_limits: std::sync::atomic::AtomicBool::new(
                self.retry_recoverable_rate_limits
                    .load(std::sync::atomic::Ordering::Acquire),
            ),
            allow_account_failover: std::sync::atomic::AtomicBool::new(
                self.allow_account_failover
                    .load(std::sync::atomic::Ordering::Acquire),
            ),
        })
    }
}
