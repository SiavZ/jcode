// Purpose: Check effective input budgets and retrying an agent metadata update after storage failure.
// Invariants: Restore both in-memory fields and environment values before retrying.
// Outbound module/file tree:
// crates/jcode-app-core/src/agent/provider_metadata_tests.rs
// ├── crates/jcode-app-core/src/agent.rs
// ├── crates/jcode-app-core/src/agent/construction.rs
// ├── crates/jcode-app-core/src/agent/provider.rs
// ├── crates/jcode-app-core/src/agent/provider/selection.rs
// ├── crates/jcode-app-core/src/agent/provider/settings.rs
// ├── crates/jcode-app-core/src/agent/session_access.rs
// ├── crates/jcode-app-core/src/tool/mod.rs
// ├── crates/jcode-base/src/auth/test_sandbox.rs
// ├── crates/jcode-base/src/message.rs
// ├── crates/jcode-base/src/provider/mod.rs
// ├── crates/jcode-base/src/session.rs
// ├── external: anyhow [test]
// ├── external: async_trait [test]
// ├── external: serde_json [test]
// ├── external: std [test]
// └── external: tokio [test]
//! Actual Agent metadata failure/retry checks.
//! Inbound: agent::provider::metadata_tests. Outbound: Agent wrappers -> Session transaction -> isolated storage.
use super::*;
struct MetadataProvider;
#[async_trait::async_trait]
impl Provider for MetadataProvider {
    async fn complete(
        &self,
        _: &[Message],
        _: &[crate::message::ToolDefinition],
        _: &str,
        _: Option<&str>,
    ) -> Result<crate::provider::EventStream> {
        anyhow::bail!("metadata test must not complete")
    }
    fn name(&self) -> &str {
        "mock"
    }
    fn context_window(&self) -> usize {
        200_000
    }
    fn input_token_limit(&self) -> usize {
        64_000
    }
    fn fork(&self) -> Arc<dyn Provider> {
        Arc::new(Self)
    }
}

#[tokio::test]
async fn context_cap_controls_keep_the_provider_input_budget() {
    let _home = crate::auth::test_sandbox::AuthTestSandbox::new().unwrap();
    let mut agent = Agent::new(Arc::new(MetadataProvider), Registry::empty());
    assert_eq!(agent.set_context_cap(Some(100_000)).await.unwrap(), 64_000);
    assert_eq!(agent.effective_context_budget().await, 64_000);
    assert_eq!(agent.set_context_cap(Some(32_000)).await.unwrap(), 32_000);
    assert_eq!(agent.effective_context_budget().await, 32_000);
    agent.set_context_cap(None).await.unwrap();
    assert_eq!(agent.effective_context_budget().await, 64_000);
}
#[test]
fn agent_metadata_failure_restores_fields_and_environment_then_retry_succeeds() {
    let _home = crate::auth::test_sandbox::AuthTestSandbox::new().unwrap();
    let mut agent = Agent::new(Arc::new(MetadataProvider), Registry::empty());
    agent.session.add_message(
        Role::User,
        vec![ContentBlock::Text {
            text: "original".into(),
            cache_control: None,
        }],
    );
    agent.session.save().unwrap();
    let path = crate::session::session_path(agent.session_id()).unwrap();
    // Restore the original revision after simulating an unwritable path.
    let original = path.with_extension("original");
    std::fs::rename(&path, &original).unwrap();
    std::fs::create_dir(&path).unwrap();
    let env = serde_json::to_value(&agent.session.env_snapshots).unwrap();
    assert!(
        agent
            .set_session_saved(true, Some("phantom".into()))
            .is_err()
    );
    assert!(agent.rename_session_title(Some("phantom".into())).is_err());
    assert!(!agent.session.saved);
    assert!(agent.session.custom_title.is_none());
    assert_eq!(
        serde_json::to_value(&agent.session.env_snapshots).unwrap(),
        env
    );
    std::fs::remove_dir(&path).unwrap();
    std::fs::rename(original, &path).unwrap();
    agent.rename_session_title(Some("real".into())).unwrap();
    assert_eq!(
        crate::session::Session::load(agent.session_id())
            .unwrap()
            .custom_title
            .as_deref(),
        Some("real")
    );
}
