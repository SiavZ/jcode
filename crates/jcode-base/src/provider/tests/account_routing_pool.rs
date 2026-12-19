// Purpose: Build bound and automatic request fixtures and check invalid requests and API-key behavior.
// Invariants: Check known quota before sending and keep OAuth cooldowns independent of metered API failures.
// Outbound module/file tree:
// crates/jcode-base/src/provider/tests/account_routing_pool.rs
// ├── crates/jcode-base/src/auth/account_pool.rs
// ├── crates/jcode-base/src/auth/codex.rs
// ├── crates/jcode-base/src/env.rs
// ├── crates/jcode-base/src/message.rs
// ├── crates/jcode-base/src/provider/account_failover.rs
// ├── crates/jcode-base/src/provider/mod.rs
// ├── crates/jcode-base/src/provider/model_provider_availability.rs
// ├── crates/jcode-base/src/provider/provider_impl.rs
// ├── crates/jcode-base/src/provider/tests.rs
// ├── crates/jcode-base/src/provider/tests/environment.rs
// ├── crates/jcode-base/src/provider/tests/pool_billing.rs
// ├── crates/jcode-base/src/provider/tests/pool_targets.rs
// ├── crates/jcode-base/src/usage.rs
// ├── crates/jcode-protocol/src/lib.rs
// ├── crates/jcode-provider-core/src/lib.rs
// ├── external: anyhow [test]
// ├── external: async_trait [test]
// ├── external: futures [test]
// ├── external: serde_json [test]
// └── external: std [test]
// Inbound consuming file tree:
// crates/jcode-base/src/provider/tests/account_routing_pool.rs
// ├── crates/jcode-base/src/provider/tests.rs
// ├── crates/jcode-base/src/provider/tests/agent_pool_priority.rs
// ├── crates/jcode-base/src/provider/tests/automatic_reset.rs
// ├── crates/jcode-base/src/provider/tests/pool_billing.rs
// └── crates/jcode-base/src/provider/tests/pool_targets.rs
#[derive(Clone)]
struct AccountRoutingStreamProvider {
    attempts: Arc<Mutex<Vec<String>>>,
    failures: HashMap<String, String>,
}

#[async_trait::async_trait]
impl Provider for AccountRoutingStreamProvider {
    async fn complete(
        &self,
        _messages: &[Message],
        _tools: &[ToolDefinition],
        _system: &str,
        _resume_session_id: Option<&str>,
    ) -> Result<EventStream> {
        use crate::message::{ConnectionPhase, StreamEvent};
        let label = auth::codex::active_account_label().expect("active test login");
        self.attempts.lock().unwrap().push(label.clone());
        let mut events = vec![
            Ok(StreamEvent::ConnectionType {
                connection: "https/sse".into(),
            }),
            Ok(StreamEvent::ConnectionPhase {
                phase: ConnectionPhase::SendingRequest,
            }),
        ];
        match self.failures.get(&label) {
            Some(error) if error.starts_with("event:") => events.push(Ok(StreamEvent::Error {
                message: error.trim_start_matches("event:").into(),
                retry_after_secs: Some(60),
            })),
            Some(error) => events.push(Err(anyhow!("{error}"))),
            None => {
                events.push(Ok(StreamEvent::ConnectionPhase {
                    phase: ConnectionPhase::WaitingForResponse,
                }));
                events.push(Ok(StreamEvent::TextDelta(format!("served by {label}"))));
                events.push(Ok(StreamEvent::MessageEnd { stop_reason: None }));
            }
        }
        Ok(Box::pin(futures::stream::iter(events)))
    }

    fn name(&self) -> &str {
        "OpenAI"
    }
    fn model(&self) -> String {
        "gpt-5.4".into()
    }
    fn credential_mode(&self) -> CredentialMode {
        CredentialMode::OAuth
    }
    fn fork(&self) -> Arc<dyn Provider> {
        Arc::new(self.clone())
    }
}

struct AccountRoutingFixtureCleanup;

fn exhausted_account_snapshot(label: &str) -> jcode_protocol::AccountUsageSnapshot {
    serde_json::from_value(serde_json::json!({
        "label": label,
        "exhausted": true,
        "five_hour_ratio": 1.0,
        "resets_at": "2999-01-01T00:00:00Z"
    }))
    .unwrap()
}

#[test]
fn account_router_skips_known_exhausted_alternates_without_runtime_errors() {
    with_clean_provider_test_env(|| {
        let runtime = enter_test_runtime();
        let _guard = runtime.enter();
        let (provider, _, _cleanup) = account_routing_fixture(&[]);
        let _quota_cleanup = crate::usage::RemoteUsageTestGuard::new();
        crate::usage::set_remote_account_usage(
            vec![],
            vec![exhausted_account_snapshot("openai-fox")],
        );
        assert_eq!(
            super::account_failover::same_provider_account_candidates(ActiveProvider::OpenAI),
            vec!["openai-panda".to_string()]
        );
        drop(provider);
    });
}

#[test]
fn bound_account_router_checks_known_quota_before_sending_in_both_modes() {
    with_clean_provider_test_env(|| {
        enter_test_runtime().block_on(async {
            for split in [false, true] {
                let (provider, attempts, _cleanup) = account_routing_fixture(&[]);
                bind_fixture_account(&provider, &attempts, "openai-otter", &[]);
                let _quota_cleanup = crate::usage::RemoteUsageTestGuard::new();
                crate::usage::set_remote_account_usage(
                    vec![],
                    vec![exhausted_account_snapshot("openai-otter")],
                );
                let result = if split {
                    provider
                        .complete_split(&[], &[], "static", "dynamic", None)
                        .await
                } else {
                    provider.complete(&[], &[], "system", None).await
                };
                let error = result
                    .err()
                    .expect("exhausted login must route before sending");
                assert!(parse_failover_prompt_message(&error.to_string()).is_some());
                assert!(attempts.lock().unwrap().is_empty());
            }
        });
    });
}

impl Drop for AccountRoutingFixtureCleanup {
    fn drop(&mut self) {
        clear_provider_unavailable_for_account("openai-api");
        clear_provider_unavailable_for_account("anthropic-api");
        for label in ["openai-otter", "openai-fox", "openai-panda", "openai-wolf"] {
            super::models::clear_openai_provider_unavailability_for_account_label(Some(label));
        }
    }
}

fn account_routing_fixture(
    failures: &[(&str, &str)],
) -> (
    MultiProvider,
    Arc<Mutex<Vec<String>>>,
    AccountRoutingFixtureCleanup,
) {
    let provider = test_multi_provider_with_openai();
    for label in ["openai-otter", "openai-fox", "openai-panda", "openai-wolf"] {
        auth::codex::upsert_account_from_tokens(label, "fake-access", "fake-refresh", None, None)
            .expect("save fixture login");
        auth::codex::set_active_account_override(Some(label.into()));
        clear_provider_unavailable_for_account("openai");
    }
    let labels = ["openai-otter", "openai-fox", "openai-panda"];
    crate::auth::account_pool::AccountPool {
        priorities: Default::default(),
        members: labels
            .iter()
            .map(|label| format!("openai:{label}"))
            .collect(),
        excluded: auth::codex::list_accounts()
            .unwrap()
            .into_iter()
            .filter(|account| !labels.contains(&account.label.as_str()))
            .map(|account| format!("openai:{}", account.label))
            .collect(),
    }
    .save()
    .expect("save fixture pool");
    auth::codex::set_active_account_override(Some("openai-otter".into()));
    let attempts = Arc::new(Mutex::new(Vec::new()));
    *provider.openai.write().unwrap() = Some(Arc::new(AccountRoutingStreamProvider {
        attempts: Arc::clone(&attempts),
        failures: failures
            .iter()
            .map(|(label, error)| ((*label).into(), (*error).into()))
            .collect(),
    }));
    (provider, attempts, AccountRoutingFixtureCleanup)
}

#[test]
fn account_router_does_not_rotate_invalid_requests() {
    with_clean_provider_test_env(|| {
        enter_test_runtime().block_on(async {
            let (provider, attempts, _cleanup) =
                account_routing_fixture(&[("openai-otter", "400 invalid encrypted_content")]);
            // The per-window account failover replays errors that are not
            // account-local inside the stream, untouched.
            let error = match provider.complete(&[], &[], "system", None).await {
                Err(error) => error,
                Ok(mut stream) => {
                    use futures::StreamExt;
                    let mut first_error = None;
                    while let Some(item) = stream.next().await {
                        if let Err(error) = item {
                            first_error = Some(error);
                            break;
                        }
                    }
                    first_error.expect("invalid request error")
                }
            };
            assert_eq!(error.to_string(), "400 invalid encrypted_content");
            assert!(parse_failover_prompt_message(&error.to_string()).is_none());
            assert_eq!(*attempts.lock().unwrap(), ["openai-otter"]);
            assert!(provider_unavailability_detail_for_account("openai").is_none());
        });
    });
}

#[test]
fn account_router_respects_disabled_failover() {
    with_clean_provider_test_env(|| {
        enter_test_runtime().block_on(async {
            crate::env::set_var("JCODE_SAME_PROVIDER_ACCOUNT_FAILOVER", "false");
            let (provider, attempts, _cleanup) =
                account_routing_fixture(&[("openai-otter", "429 Too Many Requests")]);
            assert!(!has_eligible_alternate_account("openai"));
            let error = provider
                .complete(&[], &[], "system", None)
                .await
                .err()
                .expect("surface account error when no cross-provider pool route exists");
            assert!(parse_failover_prompt_message(&error.to_string()).is_none());
            assert_eq!(*attempts.lock().unwrap(), ["openai-otter"]);
        });
    });
}

#[derive(Clone)]
struct ApiKeyAccountRoutingProvider {
    inner: AccountRoutingStreamProvider,
    mode: CredentialMode,
    synchronous_limit: bool,
}

#[async_trait::async_trait]
impl Provider for ApiKeyAccountRoutingProvider {
    async fn complete(
        &self,
        messages: &[Message],
        tools: &[ToolDefinition],
        system: &str,
        resume_session_id: Option<&str>,
    ) -> Result<EventStream> {
        let stream = self
            .inner
            .complete(messages, tools, system, resume_session_id)
            .await?;
        if self.synchronous_limit {
            return Err(anyhow!("429 Too Many Requests"));
        }
        Ok(stream)
    }

    fn credential_mode(&self) -> CredentialMode {
        self.mode
    }

    fn active_resolved_credential(&self) -> Option<jcode_provider_core::ResolvedCredential> {
        Some(jcode_provider_core::ResolvedCredential::ApiKey)
    }

    fn name(&self) -> &str {
        "OpenAI"
    }

    fn model(&self) -> String {
        "gpt-5.4".into()
    }

    fn fork(&self) -> Arc<dyn Provider> {
        Arc::new(self.clone())
    }
}

#[test]
fn account_router_api_key_requests_ignore_and_preserve_oauth_cooldown() {
    with_clean_provider_test_env(|| {
        enter_test_runtime().block_on(async {
            use futures::StreamExt;
            for mode in [CredentialMode::ApiKey] {
                for split in [false, true] {
                    let (provider, attempts, _cleanup) = account_routing_fixture(&[]);
                    record_provider_unavailable_for_account(
                        "openai",
                        "saved OAuth quota exhausted",
                    );
                    *provider.openai.write().unwrap() =
                        Some(Arc::new(ApiKeyAccountRoutingProvider {
                            inner: AccountRoutingStreamProvider {
                                attempts: attempts.clone(),
                                failures: HashMap::new(),
                            },
                            mode,
                            synchronous_limit: false,
                        }));
                    let mut stream = if split {
                        provider
                            .complete_split(&[], &[], "static", "dynamic", None)
                            .await
                    } else {
                        provider.complete(&[], &[], "system", None).await
                    }
                    .expect("OAuth cooldown must not block an API-key request");
                    let mut text = String::new();
                    while let Some(event) = stream.next().await {
                        if let crate::message::StreamEvent::TextDelta(delta) = event.unwrap() {
                            text.push_str(&delta);
                        }
                    }
                    assert_eq!(text, "served by openai-otter");
                    assert_eq!(*attempts.lock().unwrap(), ["openai-otter"]);
                    assert_eq!(
                        auth::codex::active_account_label().as_deref(),
                        Some("openai-otter")
                    );
                    assert!(
                        provider_unavailability_detail_for_account("openai")
                            .unwrap()
                            .contains("saved OAuth quota exhausted")
                    );
                }
            }
        });
    });
}

#[test]
fn account_router_api_key_limit_does_not_rotate_or_poison_oauth_accounts() {
    with_clean_provider_test_env(|| {
        enter_test_runtime().block_on(async {
            for mode in [CredentialMode::ApiKey] {
                let (provider, attempts, _cleanup) = account_routing_fixture(&[]);
                *provider.openai.write().unwrap() = Some(Arc::new(ApiKeyAccountRoutingProvider {
                    inner: AccountRoutingStreamProvider {
                        attempts: attempts.clone(),
                        failures: HashMap::new(),
                    },
                    mode,
                    synchronous_limit: true,
                }));
                let error = provider
                    .complete(&[], &[], "system", None)
                    .await
                    .err()
                    .expect("API key is limited");
                assert!(
                    parse_failover_prompt_message(&error.to_string()).is_none(),
                    "excluded API source must not initiate automatic pool routing"
                );
                assert_eq!(*attempts.lock().unwrap(), ["openai-otter"]);
                assert_eq!(
                    auth::codex::active_account_label().as_deref(),
                    Some("openai-otter")
                );
                for label in ["openai-otter", "openai-fox", "openai-panda"] {
                    assert!(
                        super::models::provider_unavailability_detail_for_account_label(
                            "openai",
                            Some(label)
                        )
                        .is_none()
                    );
                }
            }
        });
    });
}

struct BoundAccountRoutingProvider {
    attempts: Arc<Mutex<Vec<String>>>,
    failures: HashMap<String, String>,
    label: Mutex<String>,
    mode: Mutex<CredentialMode>,
}

#[async_trait::async_trait]
impl Provider for BoundAccountRoutingProvider {
    async fn complete(
        &self,
        _messages: &[Message],
        _tools: &[ToolDefinition],
        _system: &str,
        _resume: Option<&str>,
    ) -> Result<EventStream> {
        assert_eq!(
            *self.mode.lock().unwrap(),
            CredentialMode::OAuth,
            "Auto would spend API credits after OAuth failure"
        );
        let label = self.label.lock().unwrap().clone();
        self.attempts.lock().unwrap().push(label.clone());
        let event = match self.failures.get(&label) {
            Some(error) => Err(anyhow!("{error}")),
            None => Ok(crate::message::StreamEvent::TextDelta(format!(
                "served by {label}"
            ))),
        };
        Ok(Box::pin(futures::stream::iter(vec![event])))
    }
    fn name(&self) -> &str {
        "OpenAI"
    }
    fn model(&self) -> String {
        "gpt-5.4".into()
    }
    fn credential_mode(&self) -> CredentialMode {
        *self.mode.lock().unwrap()
    }
    fn oauth_account_label(&self) -> Option<String> {
        Some(self.label.lock().unwrap().clone())
    }
    fn context_window(&self) -> usize {
        1024
    }
    fn set_oauth_account(&self, label: Option<&str>) -> Result<()> {
        *self.label.lock().unwrap() = label.unwrap().to_owned();
        Ok(())
    }
    fn set_credential_mode(&self, mode: CredentialMode) -> Result<()> {
        *self.mode.lock().unwrap() = mode;
        Ok(())
    }
    fn set_model(&self, _model: &str) -> Result<()> {
        Ok(())
    }
    fn fork(&self) -> Arc<dyn Provider> {
        Arc::new(Self {
            attempts: self.attempts.clone(),
            failures: self.failures.clone(),
            label: Mutex::new(self.label.lock().unwrap().clone()),
            mode: Mutex::new(*self.mode.lock().unwrap()),
        })
    }
}

fn bind_fixture_account(
    provider: &MultiProvider,
    attempts: &Arc<Mutex<Vec<String>>>,
    label: &str,
    failures: &[(&str, &str)],
) {
    *provider.openai.write().unwrap() = Some(Arc::new(BoundAccountRoutingProvider {
        attempts: attempts.clone(),
        failures: failures
            .iter()
            .map(|(label, error)| ((*label).into(), (*error).into()))
            .collect(),
        label: Mutex::new(label.into()),
        mode: Mutex::new(CredentialMode::OAuth),
    }));
}

#[path = "pool_targets.rs"]
mod pool_targets;

#[path = "pool_billing.rs"]
mod pool_billing;
