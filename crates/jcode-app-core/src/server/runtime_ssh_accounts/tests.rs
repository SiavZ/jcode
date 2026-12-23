// Purpose: Exercise host defaults, reset review and removal confirmation without inference.
// Invariants: Refuse mismatched session, provider or label and distinguish an explicit none value from clearing.
// Outbound module/file tree:
// crates/jcode-app-core/src/server/runtime_ssh_accounts/tests.rs
// ├── crates/jcode-app-core/src/agent.rs
// ├── crates/jcode-app-core/src/server/runtime_ssh_accounts.rs
// ├── crates/jcode-app-core/src/server/runtime_ssh_accounts/settings.rs
// ├── crates/jcode-app-core/src/tool/mod.rs
// ├── crates/jcode-base/src/config.rs
// ├── crates/jcode-base/src/env.rs
// ├── crates/jcode-base/src/message.rs
// ├── crates/jcode-base/src/provider/mod.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-env/src/lib.rs
// ├── external: async_trait [test]
// ├── external: std [test]
// ├── external: tempfile [test]
// └── external: tokio [test]
use super::*;
struct NoInference;
#[async_trait::async_trait]
impl crate::provider::Provider for NoInference {
    async fn complete(
        &self,
        _: &[crate::message::Message],
        _: &[crate::message::ToolDefinition],
        _: &str,
        _: Option<&str>,
    ) -> Result<crate::provider::EventStream> {
        panic!("Account commands must not invoke inference")
    }
    fn name(&self) -> &str {
        "test"
    }
    fn fork(&self) -> Arc<dyn crate::provider::Provider> {
        Arc::new(Self)
    }
}
#[tokio::test]
#[allow(clippy::await_holding_lock)]
async fn host_account_defaults_and_reset_confirmation_do_not_invoke_inference() {
    let _guard = crate::storage::lock_test_env();
    let home = tempfile::TempDir::new().unwrap();
    let old = jcode_env::var_os("JCODE_HOME");
    struct Restore(Option<std::ffi::OsString>);
    impl Drop for Restore {
        fn drop(&mut self) {
            match &self.0 {
                Some(old) => crate::env::set_var("JCODE_HOME", old),
                None => crate::env::remove_var("JCODE_HOME"),
            }
        }
    }
    let _restore = Restore(old);
    crate::env::set_var("JCODE_HOME", home.path());
    let provider: Arc<dyn crate::provider::Provider> = Arc::new(NoInference);
    let registry = crate::tool::Registry::new(provider.clone()).await;
    let mut agent = Agent::new_with_initial_working_dir(provider, registry, home.path().to_str());
    let (data, message) = execute(
        &mut agent,
        "ssh_account",
        &["default-model".into(), "future-model-test".into()],
    )
    .await
    .unwrap();
    assert_eq!(data["scope"], "runtime host");
    assert!(message.contains("future sessions"));
    assert_eq!(
        crate::config::Config::load()
            .provider
            .default_model
            .as_deref(),
        Some("future-model-test")
    );
    let (_, settings) = execute(
        &mut agent,
        "ssh_account",
        &["settings".into(), "openai".into()],
    )
    .await
    .unwrap();
    assert!(settings.contains("future-model-test"));
    for args in [
        vec!["reset", "usage", "limits", "openai", "confirm"],
        vec!["reset", "usage", "limits", "claude", "confirm"],
        vec!["remove", "openai", "missing", "confirm"],
        vec!["openai", "transport", "invalid"],
    ] {
        let args = args.into_iter().map(str::to_string).collect::<Vec<_>>();
        assert!(execute(&mut agent, "ssh_account", &args).await.is_err());
    }
    let (_, message) = execute(
        &mut agent,
        "ssh_account",
        &[
            "reset".into(),
            "usage".into(),
            "limits".into(),
            "openai".into(),
            "cancel".into(),
        ],
    )
    .await
    .unwrap();
    assert!(message.contains("confirmation cleared"));
    REVIEWS
        .get()
        .unwrap()
        .lock()
        .await
        .remove(agent.session_id());
}

#[test]
fn string_handler_is_narrow() {
    assert!(handles("ssh_account"));
    for command in ["account", "auth", "reset", "ssh_account_extra"] {
        assert!(!handles(command));
    }
}
#[tokio::test]
async fn removal_requires_matching_session_provider_and_label_review() {
    let session = "ssh-account-removal-review-test";
    assert!(
        remove_account(session, "claude", "reviewed", true)
            .await
            .is_err()
    );
    let message = remove_account(session, "claude", "reviewed", false)
        .await
        .unwrap();
    assert!(message.contains("Nothing was removed"));
    assert!(
        remove_account(session, "claude", "different", true)
            .await
            .is_err()
    );
    assert!(
        remove_account(session, "openai", "reviewed", true)
            .await
            .is_err()
    );
    assert!(
        remove_account("different-session", "claude", "reviewed", true)
            .await
            .is_err()
    );
    REMOVALS.get().unwrap().lock().await.remove(session);
}
#[test]
fn clearing_settings_preserves_explicit_none_effort() {
    assert_eq!(clear("none"), Some("none"));
    assert_eq!(clear("clear"), None);
    assert_eq!(clear("auto"), None);
}
