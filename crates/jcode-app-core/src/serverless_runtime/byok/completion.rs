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
        let model = exact
            .as_ref()
            .map(|route| route.model.clone())
            .unwrap_or_else(|| self.model());
        let snapshot = self.fetch_routing().await?;
        let revision = snapshot.as_ref().map(|snapshot| snapshot.routing_revision);
        let manifest = snapshot
            .as_ref()
            .and_then(|snapshot| snapshot.routing.as_ref());
        let automatic_source = if self
            .allow_account_failover
            .load(std::sync::atomic::Ordering::Acquire)
        {
            exact
                .as_ref()
                .map(|exact| {
                    let manifest = manifest.ok_or_else(|| {
                        anyhow::anyhow!("automatic routes require a fresh vault routing manifest")
                    })?;
                    exact
                        .account_with_health(&self.provider_name, manifest, false)
                        .cloned()
                })
                .transpose()?
        } else {
            None
        };
        let automatic_candidates = automatic_source.as_ref().and_then(|source| {
            manifest.and_then(|manifest| {
                self.routing_state
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .candidates_for_source(
                        manifest,
                        &self.provider_name,
                        &source.account_key,
                        routing::now_unix_ms(),
                    )
                    .map(|routes| routes.into_iter().cloned().collect::<Vec<_>>())
            })
        });
        if let Some(exact) = exact.filter(|_| automatic_candidates.is_none()) {
            let manifest = manifest.ok_or_else(|| {
                anyhow::anyhow!("exact routes require a fresh vault routing manifest")
            })?;
            let route = exact.account(&self.provider_name, manifest)?;
            // Explicit manual accounts need not be pool members, but shared
            // runtime cooldowns still apply to their stable account identity.
            let mut health_route = route.clone();
            health_route.auto_switch = true;
            let request_started_at = routing::now_unix_ms();
            anyhow::ensure!(
                self.routing_state
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .ready(&health_route, request_started_at),
                "selected serverless account is cooling down"
            );
            let secret = self
                .fetch_secret_slot_with(
                    &route.slot,
                    revision,
                    Some(account_oauth_mode(&self.provider_name, &route.account_key)?),
                    None,
                )
                .await?;
            if let Some(oauth) = exact.oauth {
                let actual_oauth = secret.oauth;
                anyhow::ensure!(
                    oauth == actual_oauth,
                    "exact route authentication type unavailable in selected account"
                );
            }
            let result = self
                .complete_with_secret(&secret, &model, messages, tools, system)
                .await;
            match &result {
                Ok(_) => self.record_success(route, request_started_at)?,
                Err(error) if byok_error_should_rotate(error) => {
                    let observed_at = routing::now_unix_ms();
                    let until = observed_at.saturating_add(
                        byok_failure_cooldown(error)
                            .as_millis()
                            .min(u128::from(u64::MAX)) as u64,
                    );
                    self.record_failure(route, until, observed_at)?;
                }
                Err(_) => {}
            }
            return result;
        }
        let candidates = automatic_candidates.or_else(|| {
            manifest.and_then(|manifest| {
                self.routing_state
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .candidates(manifest, &self.provider_name, routing::now_unix_ms())
                    .map(|routes| routes.into_iter().cloned().collect::<Vec<_>>())
            })
        });
        let Some(mut candidates) = candidates else {
            let primary = manifest
                .filter(|manifest| {
                    manifest.version == jcode_provider_core::VAULT_ROUTING_MANIFEST_VERSION
                })
                .into_iter()
                .flat_map(|manifest| {
                    manifest.routes.iter().filter(|route| {
                        route.provider == self.provider_name && route.slot == self.provider_name
                    })
                })
                .collect::<Vec<_>>();
            anyhow::ensure!(primary.len() <= 1, "ambiguous primary vault route");
            let primary_key = primary.first().map(|route| route.account_key.clone());
            let oauth_hint = primary
                .first()
                .map(|route| account_oauth_mode(&self.provider_name, &route.account_key))
                .transpose()?;
            let secret = self
                .fetch_secret_slot_with(&self.provider_name, revision, oauth_hint, None)
                .await?;
            let result = self
                .complete_with_secret(&secret, &model, messages, tools, system)
                .await;
            if result.is_ok()
                && let Some(key) = primary_key
            {
                self.note_served(&key);
            }
            return result;
        };
        let mut attempted = std::collections::BTreeSet::new();
        let mut last_error = None;
        while !candidates.is_empty() {
            let route = candidates.remove(0);
            attempted.insert(route.account_key.clone());
            let request_started_at = routing::now_unix_ms();
            if !self
                .routing_state
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .ready(&route, request_started_at)
            {
                continue;
            }
            let secret = match self
                .fetch_secret_slot_with(
                    &route.slot,
                    revision,
                    Some(account_oauth_mode(&self.provider_name, &route.account_key)?),
                    None,
                )
                .await
            {
                Ok(secret) => secret,
                Err(error) if error.is::<RoutingRevisionChanged>() => return Err(error),
                Err(error) => return Err(last_error.unwrap_or(error)),
            };
            match self
                .complete_with_secret(&secret, &model, messages, tools, system)
                .await
            {
                Ok(stream) => {
                    self.record_success(&route, request_started_at)?;
                    return Ok(stream);
                }
                Err(error) if byok_error_should_rotate(&error) => {
                    let delay = byok_failure_cooldown(&error);
                    let observed_at = routing::now_unix_ms();
                    let until = observed_at
                        .saturating_add(delay.as_millis().min(u128::from(u64::MAX)) as u64);
                    let mut state = self.routing_state.lock().unwrap_or_else(|e| e.into_inner());
                    state.mark_unavailable(&route, until, observed_at);
                    state.persist()?;
                    // Shared rank-aware rotation, never numeric slot guessing.
                    if let Some(manifest) = manifest {
                        let mut ordered: Vec<_> = manifest
                            .routes
                            .iter()
                            .filter(|candidate| candidate.provider == self.provider_name)
                            .collect();
                        state.rotate_after(&mut ordered, &route.account_key);
                        let ready = state.candidates_for_source(
                            manifest,
                            &self.provider_name,
                            automatic_source
                                .as_ref()
                                .map(|source| source.account_key.as_str())
                                .unwrap_or_else(|| {
                                    manifest
                                        .routes
                                        .iter()
                                        .find(|route| route.slot == self.provider_name)
                                        .map(|route| route.account_key.as_str())
                                        .unwrap_or("")
                                }),
                            routing::now_unix_ms(),
                        );
                        candidates = ordered
                            .into_iter()
                            .filter(|candidate| {
                                !attempted.contains(&candidate.account_key)
                                    && ready
                                        .iter()
                                        .flatten()
                                        .any(|ready| ready.account_key == candidate.account_key)
                            })
                            .cloned()
                            .collect();
                    }
                    last_error = Some(error);
                }
                Err(error) => return Err(error),
            }
        }
        Err(last_error
            .unwrap_or_else(|| anyhow::anyhow!("no BYOK pool account currently available")))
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
            served_account: Arc::clone(&self.served_account),
            exact_route: std::sync::Mutex::new(
                self.exact_route
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .clone(),
            ),
            reasoning_effort: std::sync::RwLock::new(self.reasoning_effort()),
            allow_account_failover: std::sync::atomic::AtomicBool::new(
                self.allow_account_failover
                    .load(std::sync::atomic::Ordering::Acquire),
            ),
        })
    }
}
