// Purpose: Exercise background model discovery, capability hydration and identity selection.
// Invariants: Discover names beyond fallbacks, refresh capabilities even for known models and avoid probing disallowed identities.
// Outbound module/file tree:
// crates/jcode-app-core/src/server/client_state_tests/discovery.rs
// ├── crates/jcode-app-core/src/agent.rs
// ├── crates/jcode-app-core/src/server/client_state.rs
// ├── crates/jcode-app-core/src/server/client_state/catalog.rs
// ├── crates/jcode-app-core/src/server/model_refresh.rs
// ├── crates/jcode-app-core/src/server/provider_control.rs
// ├── crates/jcode-app-core/src/tool/mod.rs
// ├── crates/jcode-base/src/bus.rs
// ├── crates/jcode-base/src/env.rs
// ├── crates/jcode-base/src/provider/mod.rs
// ├── crates/jcode-base/src/session.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-base/src/transport/mod.rs
// ├── crates/jcode-env/src/lib.rs
// ├── crates/jcode-message-types/src/lib.rs
// ├── crates/jcode-protocol/src/lib.rs
// ├── crates/jcode-provider-core/src/lib.rs
// ├── external: anyhow [test]
// ├── external: async_trait [test]
// ├── external: serde_json [test]
// ├── external: std [test]
// ├── external: tempfile [test]
// └── external: tokio [test]
use super::*;

#[derive(Clone)]
struct StaticDiscoveryProvider(Arc<std::sync::atomic::AtomicBool>);

#[async_trait]
impl Provider for StaticDiscoveryProvider {
    async fn complete(
        &self,
        _: &[Message],
        _: &[ToolDefinition],
        _: &str,
        _: Option<&str>,
    ) -> Result<EventStream> {
        anyhow::bail!("not used")
    }
    fn name(&self) -> &str {
        "static-discovery-regression"
    }
    fn model(&self) -> String {
        "static-fallback".into()
    }
    fn fork(&self) -> Arc<dyn Provider> {
        Arc::new(self.clone())
    }
    fn available_models_display(&self) -> Vec<String> {
        let mut models = vec![self.model()];
        if self.0.load(std::sync::atomic::Ordering::SeqCst) {
            models.push("newly-published-model".into());
        }
        models
    }
    async fn prefetch_models(&self) -> Result<()> {
        self.0.store(true, std::sync::atomic::Ordering::SeqCst);
        Ok(())
    }
}

#[test]
fn model_prefetch_discovers_new_models_despite_static_fallback_names() {
    let _guard = crate::storage::lock_test_env();
    crate::bus::reset_models_updated_publish_state_for_tests();
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap()
        .block_on(async {
            let provider: Arc<dyn Provider> = Arc::new(StaticDiscoveryProvider(Arc::new(
                std::sync::atomic::AtomicBool::new(false),
            )));
            let agent = Arc::new(Mutex::new(Agent::new(provider.clone(), Registry::empty())));
            assert!(!provider.model_capabilities_need_refresh());
            assert_eq!(provider.available_models_display(), vec!["static-fallback"]);
            let mut events = crate::bus::Bus::global().subscribe();
            super::super::spawn_model_prefetch_update(provider.clone(), agent.clone());
            tokio::time::timeout(std::time::Duration::from_secs(2), async {
                loop {
                    if matches!(
                        events.recv().await.unwrap(),
                        crate::bus::BusEvent::ModelsUpdated
                    ) && provider.available_models_display().len() == 2
                    {
                        break;
                    }
                }
            })
            .await
            .expect("static fallback names must not suppress discovery or publication");
            let event =
                crate::server::provider_control::available_models_updated_event(&agent).await;
            let crate::protocol::ServerEvent::AvailableModelsUpdated {
                available_models, ..
            } = event
            else {
                panic!("expected picker catalog update")
            };
            assert!(
                available_models
                    .iter()
                    .any(|model| model == "newly-published-model")
            );
        });
}

#[derive(Clone)]
struct CapabilityRefreshProvider {
    refreshed: Arc<std::sync::atomic::AtomicBool>,
}

#[async_trait]
impl Provider for CapabilityRefreshProvider {
    async fn complete(
        &self,
        _: &[Message],
        _: &[ToolDefinition],
        _: &str,
        _: Option<&str>,
    ) -> Result<EventStream> {
        anyhow::bail!("not used")
    }

    fn name(&self) -> &str {
        "capability-refresh-regression"
    }
    fn model(&self) -> String {
        "known-model".into()
    }
    fn fork(&self) -> Arc<dyn Provider> {
        Arc::new(self.clone())
    }
    fn available_models_display(&self) -> Vec<String> {
        vec![self.model()]
    }
    fn model_capabilities_need_refresh(&self) -> bool {
        !self.refreshed.load(std::sync::atomic::Ordering::SeqCst)
    }
    async fn prefetch_models(&self) -> Result<()> {
        self.refreshed
            .store(true, std::sync::atomic::Ordering::SeqCst);
        Ok(())
    }
    fn available_service_tiers(&self) -> Vec<&'static str> {
        if self.model_capabilities_need_refresh() {
            Vec::new()
        } else {
            vec!["priority", "flex"]
        }
    }
}

#[test]
fn model_prefetch_hydrates_capabilities_with_existing_model_names() {
    let _guard = crate::storage::lock_test_env();
    crate::bus::reset_models_updated_publish_state_for_tests();
    // Serialize process-wide environment outside the asynchronous runtime.
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("test runtime")
        .block_on(async {
            let temp_home = tempfile::TempDir::new().unwrap();
            let prev_home = jcode_env::var_os("JCODE_HOME");
            crate::env::set_var("JCODE_HOME", temp_home.path());
            let provider: Arc<dyn Provider> = Arc::new(CapabilityRefreshProvider {
                refreshed: Arc::new(std::sync::atomic::AtomicBool::new(false)),
            });
            let session_id = "capability-refresh-session";
            let session = crate::session::Session::create_with_id(session_id.into(), None, None);
            let agent = Arc::new(Mutex::new(Agent::new_with_session(
                provider.clone(),
                Registry::empty(),
                session,
                None,
            )));
            assert!(!provider.available_models_display().is_empty());
            assert!(provider.available_service_tiers().is_empty());
            let mut events = crate::bus::Bus::global().subscribe();
            super::super::spawn_model_prefetch_update(provider.clone(), agent.clone());
            tokio::time::timeout(std::time::Duration::from_secs(2), async {
                loop {
                    if matches!(
                        events.recv().await.unwrap(),
                        crate::bus::BusEvent::ModelsUpdated
                    ) && !provider.model_capabilities_need_refresh()
                    {
                        break;
                    }
                }
            })
            .await
            .expect("capability-only hydration must publish a catalog update");
            assert_eq!(provider.available_models_display(), vec!["known-model"]);
            assert_eq!(provider.available_service_tiers(), vec!["priority", "flex"]);

            let (stream, mut peer) = crate::transport::stream_pair().unwrap();
            let (_, writer) = stream.into_split();
            let writer = Arc::new(Mutex::new(writer));
            handle_get_model_catalog(44, session_id, &agent, &provider, &writer)
                .await
                .unwrap();
            drop(writer);
            let mut bytes = Vec::new();
            peer.read_to_end(&mut bytes).await.unwrap();
            let event: crate::protocol::ServerEvent = serde_json::from_slice(&bytes).unwrap();
            let crate::protocol::ServerEvent::History {
                available_service_tiers,
                ..
            } = event
            else {
                panic!("expected history")
            };
            assert_eq!(
                available_service_tiers,
                Some(vec!["priority".into(), "flex".into()])
            );
            if let Some(home) = prev_home {
                crate::env::set_var("JCODE_HOME", home);
            } else {
                crate::env::remove_var("JCODE_HOME");
            }
        });
}

struct IdentityProvider {
    credential: Option<jcode_provider_core::ResolvedCredential>,
    label: Option<&'static str>,
}

#[async_trait]
impl Provider for IdentityProvider {
    async fn complete(
        &self,
        _: &[Message],
        _: &[ToolDefinition],
        _: &str,
        _: Option<&str>,
    ) -> Result<EventStream> {
        anyhow::bail!("not used")
    }
    fn name(&self) -> &str {
        "openai"
    }
    fn model(&self) -> String {
        "test-model".into()
    }
    fn fork(&self) -> Arc<dyn Provider> {
        Arc::new(Self {
            credential: self.credential,
            label: self.label,
        })
    }
    fn active_resolved_credential(&self) -> Option<jcode_provider_core::ResolvedCredential> {
        self.credential
    }
    fn oauth_account_label(&self) -> Option<String> {
        self.label.map(str::to_owned)
    }
    fn active_oauth_account_email(&self) -> Option<String> {
        self.label.map(|label| format!("{label}@example.test"))
    }
}

#[test]
fn provider_oauth_email_uses_exact_live_account() {
    let provider = IdentityProvider {
        credential: Some(jcode_provider_core::ResolvedCredential::Oauth),
        label: Some("work"),
    };
    let email = super::super::selected_provider_oauth_email(&provider, true, || {
        provider.active_oauth_account_email()
    })
    .unwrap();
    assert_eq!(email.as_str(), "work@example.test");
}

#[test]
fn provider_oauth_email_never_probes_disabled_api_key_or_unknown_accounts() {
    use jcode_provider_core::ResolvedCredential::{ApiKey, Oauth};
    for (enabled, credential, label) in [
        (false, Some(Oauth), Some("work")),
        (true, Some(ApiKey), Some("work")),
    ] {
        let provider = IdentityProvider { credential, label };
        assert!(
            super::super::selected_provider_oauth_email(&provider, enabled, || {
                panic!("identity lookup must not run")
            })
            .is_none()
        );
    }
}

#[test]
fn provider_oauth_email_accepts_authoritative_oauth_only_and_skips_unknown_identity() {
    let provider = IdentityProvider {
        credential: None,
        label: Some("effective"),
    };
    let email = super::super::selected_provider_oauth_email(&provider, true, || {
        provider.active_oauth_account_email()
    })
    .unwrap();
    assert_eq!(email.as_str(), "effective@example.test");
    let unknown = IdentityProvider {
        credential: Some(jcode_provider_core::ResolvedCredential::Oauth),
        label: None,
    };
    assert!(
        super::super::selected_provider_oauth_email(&unknown, true, || unknown
            .active_oauth_account_email())
        .is_none()
    );
}
