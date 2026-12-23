// Purpose: Check worker identity, pins and structured subscription runtime choices.
// Invariants: Keep independent forks from overwriting one another’s account selection.
// Outbound module/file tree:
// crates/jcode-app-core/src/serverless_client/inference_routing_tests.rs
// ├── crates/jcode-app-core/src/agent.rs
// ├── crates/jcode-app-core/src/serverless_client/inference.rs
// ├── crates/jcode-app-core/src/tool/mod.rs
// ├── crates/jcode-base/src/auth/test_sandbox.rs
// ├── crates/jcode-base/src/message.rs
// ├── crates/jcode-base/src/provider/mod.rs
// ├── crates/jcode-env/src/lib.rs
// ├── crates/jcode-message-types/src/lib.rs
// ├── external: anyhow [test]
// ├── external: async_trait [test]
// ├── external: std [test]
// └── external: tokio [test]
//! Keep worker inference account proofs and structured runtime routes intact through the gateway wrapper.
use super::*;
use crate::provider::{
    AccountPin, AccountProviderKind, CredentialMode, RouteSelection, RuntimeKey,
};

#[derive(Default)]
struct Local {
    pin: Mutex<Option<AccountPin>>,
    route: Mutex<Option<RouteSelection>>,
}

#[async_trait::async_trait]
impl Provider for Local {
    fn name(&self) -> &str {
        "openai"
    }
    fn model(&self) -> String {
        "gpt-future-worker".into()
    }
    fn fork(&self) -> Arc<dyn Provider> {
        Arc::new(Self {
            pin: Mutex::new(self.pin.lock().unwrap().clone()),
            route: Mutex::new(self.route.lock().unwrap().clone()),
        })
    }
    fn account_pin(&self, _: AccountProviderKind) -> Option<AccountPin> {
        self.pin.lock().unwrap().clone()
    }
    fn set_account_pin(&self, _: AccountProviderKind, pin: Option<AccountPin>) -> Result<()> {
        *self.pin.lock().unwrap() = pin;
        Ok(())
    }
    fn resolved_account_label(&self, kind: AccountProviderKind) -> Option<String> {
        self.account_pin(kind).map(|p| p.label)
    }
    fn serving_account_key(&self) -> Option<String> {
        self.account_pin(AccountProviderKind::OpenAi)
            .and_then(|p| p.identity)
    }
    fn credential_mode(&self) -> CredentialMode {
        CredentialMode::OAuth
    }
    fn set_route_selection(&self, route: &RouteSelection) -> Result<()> {
        *self.route.lock().unwrap() = Some(route.clone());
        Ok(())
    }
    fn set_model(&self, _: &str) -> Result<()> {
        anyhow::bail!("structured runtime identity must not be reduced to a string")
    }
    async fn complete(
        &self,
        _: &[crate::message::Message],
        _: &[jcode_message_types::ToolDefinition],
        _: &str,
        _: Option<&str>,
    ) -> Result<crate::provider::EventStream> {
        anyhow::bail!("this regression never sends inference")
    }
}

#[tokio::test]
async fn agent_pin_changes_the_worker_identity_and_fork_keeps_its_own_pin() {
    let _sandbox = crate::auth::test_sandbox::AuthTestSandbox::new().unwrap();
    let _grant = jcode_env::EnvVarGuard::set(SERVERLESS_GRANT_ENV, "test-grant");
    let _tenant = jcode_env::EnvVarGuard::set(SERVERLESS_TENANT_ENV, "test-tenant");
    // Local inference is only accepted on a worker grant.
    let _provider = jcode_env::EnvVarGuard::set(SERVERLESS_PROVIDER_ENV, "worker");
    let local = Arc::new(Local::default());
    let gateway: Arc<dyn Provider> =
        Arc::new(ServerlessGatewayProvider::from_env_with_inference(local.clone()).unwrap());
    let old = AccountPin::new("otter", Some("workspace-old".into()));
    gateway
        .set_account_pin(AccountProviderKind::OpenAi, Some(old.clone()))
        .unwrap();
    let fork = gateway.fork();
    let mut agent = crate::agent::Agent::new(gateway.clone(), crate::tool::Registry::empty());
    let new = AccountPin {
        label: "fox".into(),
        identity: Some("workspace-new".into()),
        record_id: Some("record-new".into()),
    };
    agent
        .set_account_pin(AccountProviderKind::OpenAi, Some(new.clone()))
        .unwrap();
    assert_eq!(
        local.account_pin(AccountProviderKind::OpenAi),
        Some(new.clone())
    );
    assert_eq!(gateway.account_pin(AccountProviderKind::OpenAi), Some(new));
    assert_eq!(
        gateway.serving_account_key().as_deref(),
        Some("workspace-new")
    );
    assert_eq!(fork.account_pin(AccountProviderKind::OpenAi), Some(old));
    assert_eq!(gateway.credential_mode(), CredentialMode::OAuth);
}

#[test]
fn worker_receives_subscription_runtime_without_string_conversion() {
    let _sandbox = crate::auth::test_sandbox::AuthTestSandbox::new().unwrap();
    let _grant = jcode_env::EnvVarGuard::set(SERVERLESS_GRANT_ENV, "test-grant");
    let _tenant = jcode_env::EnvVarGuard::set(SERVERLESS_TENANT_ENV, "test-tenant");
    // Local inference is only accepted on a worker grant.
    let _provider = jcode_env::EnvVarGuard::set(SERVERLESS_PROVIDER_ENV, "worker");
    let local = Arc::new(Local::default());
    let gateway = ServerlessGatewayProvider::from_env_with_inference(local.clone()).unwrap();
    let route = RouteSelection {
        model: "gpt-future-subscription".into(),
        runtime_key: RuntimeKey::JcodeSubscription,
        api_method: "openai-api-key".into(),
        provider_label: "Jcode".into(),
        detail: String::new(),
    };
    gateway.set_route_selection(&route).unwrap();
    assert_eq!(*local.route.lock().unwrap(), Some(route));
}
