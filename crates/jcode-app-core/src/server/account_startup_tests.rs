// Purpose: Provide sandboxed account stores, a controllable provider and receipt binding helpers for startup tests.
// Invariants: Restore home overrides and config caches and keep the provider offline throughout the fixture.
// Outbound module/file tree:
// crates/jcode-app-core/src/server/account_startup_tests.rs
// ├── crates/jcode-app-core/src/agent.rs
// ├── crates/jcode-app-core/src/server/account_startup.rs
// ├── crates/jcode-app-core/src/server/account_startup/pin_tests.rs
// ├── crates/jcode-app-core/src/server/account_startup_choice.rs
// ├── crates/jcode-app-core/src/server/account_startup_cli_tests.rs
// ├── crates/jcode-app-core/src/server/account_startup_replay_tests.rs
// ├── crates/jcode-app-core/src/server/account_startup_socket_tests.rs
// ├── crates/jcode-app-core/src/server/session_manager.rs
// ├── crates/jcode-app-core/src/tool/mod.rs
// ├── crates/jcode-base/src/auth/account_selectors.rs
// ├── crates/jcode-base/src/auth/claude.rs
// ├── crates/jcode-base/src/auth/codex.rs
// ├── crates/jcode-base/src/auth/test_sandbox.rs
// ├── crates/jcode-base/src/config.rs
// ├── crates/jcode-base/src/env.rs
// ├── crates/jcode-base/src/message.rs
// ├── crates/jcode-base/src/protocol.rs
// ├── crates/jcode-base/src/provider/mod.rs
// ├── crates/jcode-env/src/lib.rs
// ├── crates/jcode-provider-core/src/lib.rs
// ├── external: anyhow [test]
// ├── external: async_trait [test]
// ├── external: serde_json [test]
// ├── external: std [test]
// └── external: uuid [test]
// Inbound consuming file tree:
// crates/jcode-app-core/src/server/account_startup_tests.rs
// ├── crates/jcode-app-core/src/server/account_startup.rs
// ├── crates/jcode-app-core/src/server/account_startup/pin_tests.rs
// ├── crates/jcode-app-core/src/server/account_startup_cli_tests.rs
// ├── crates/jcode-app-core/src/server/account_startup_replay_tests.rs
// └── crates/jcode-app-core/src/server/account_startup_socket_tests.rs
//! Exercise receipt identity capture, replay, connection ownership and cancellation without inference.
#![allow(clippy::await_holding_lock)]
use super::*;
use crate::{
    auth,
    message::{Message, ToolDefinition},
    provider::{EventStream, Provider},
    tool::Registry,
};
use jcode_provider_core::{AccountProviderKind as Family, ResolvedCredential};
use std::sync::atomic::{AtomicBool, Ordering};

struct Home {
    saved: Vec<(&'static str, Option<std::ffi::OsString>)>,
    _sandbox: auth::test_sandbox::AuthTestSandbox,
}
impl Home {
    fn new() -> Self {
        let sandbox = auth::test_sandbox::AuthTestSandbox::new().unwrap();
        let keys = [
            "HOME",
            "JCODE_GLOBAL_HOME",
            "XDG_CONFIG_HOME",
            "CLAUDE_CONFIG_DIR",
            "JCODE_RUNTIME_DIR",
            "TMPDIR",
            "XDG_RUNTIME_DIR",
            "JCODE_TEST_SESSION",
        ];
        let saved = keys
            .into_iter()
            .map(|key| (key, jcode_env::var_os(key)))
            .collect();
        for key in &keys[..7] {
            std::fs::create_dir_all(sandbox.root().join(key)).unwrap();
            crate::env::set_var(key, sandbox.root().join(key));
        }
        crate::env::set_var("JCODE_TEST_SESSION", "1");
        crate::config::Config::invalidate_cache();
        Self {
            saved,
            _sandbox: sandbox,
        }
    }
}
impl Drop for Home {
    fn drop(&mut self) {
        for (key, value) in self.saved.drain(..) {
            match value {
                Some(value) => crate::env::set_var(key, value),
                None => crate::env::remove_var(key),
            }
        }
        crate::config::Config::invalidate_cache();
    }
}
fn saved(family: Family, label: &str, grant: &str) -> String {
    match family {
        Family::Claude => auth::claude::upsert_account(auth::claude::AnthropicAccount {
            record_id: None,
            label: label.into(),
            access: grant.into(),
            refresh: format!("{grant}-refresh"),
            expires: i64::MAX,
            email: None,
            subscription_type: None,
            scopes: vec![],
        }),
        Family::OpenAi => auth::codex::upsert_account(auth::codex::OpenAiAccount {
            record_id: None,
            label: label.into(),
            access_token: grant.into(),
            refresh_token: format!("{grant}-refresh"),
            expires_at: Some(i64::MAX),
            account_id: Some(grant.into()),
            id_token: None,
            email: None,
        }),
        Family::ClaudeCode => panic!("CLI instances are configured, never saved as OAuth grants"),
    }
    .unwrap()
}
struct Api {
    family: Family,
    cli_on_claude_pin: bool,
    cli_active: AtomicBool,
    mode: StdMutex<CredentialMode>,
    pins: StdMutex<Pins>,
    model: StdMutex<String>,
}
impl Api {
    fn new(family: Family, mode: CredentialMode) -> Self {
        Self {
            family,
            cli_on_claude_pin: false,
            cli_active: AtomicBool::new(false),
            mode: StdMutex::new(mode),
            pins: Default::default(),
            model: StdMutex::new("initial".into()),
        }
    }
}
#[async_trait::async_trait]
impl Provider for Api {
    async fn complete(
        &self,
        _: &[Message],
        _: &[ToolDefinition],
        _: &str,
        _: Option<&str>,
    ) -> Result<EventStream> {
        anyhow::bail!("receipt tests never infer")
    }
    fn name(&self) -> &str {
        if self.cli_active.load(Ordering::Relaxed) {
            return "Claude Code";
        }
        match self.family {
            Family::OpenAi => "OpenAI",
            Family::Claude => "Anthropic",
            Family::ClaudeCode => "ClaudeCode",
        }
    }
    fn model(&self) -> String {
        self.model.lock().unwrap().clone()
    }
    fn set_model(&self, model: &str) -> Result<()> {
        // Like production auth routes, the route selects credentials; it is not an OpenRouter-style
        // explicit provider pin, so `provider_model()` stays the bare model.
        let model = if let Some((route, model)) = model.split_once(':') {
            if route.contains("-oauth") || route.contains("-api") {
                *self.mode.lock().unwrap() = if route.contains("-oauth") {
                    CredentialMode::OAuth
                } else {
                    CredentialMode::ApiKey
                };
                model
            } else {
                model
            }
        } else {
            model
        };
        *self.model.lock().unwrap() = model.into();
        Ok(())
    }
    fn credential_mode(&self) -> CredentialMode {
        *self.mode.lock().unwrap()
    }
    fn set_credential_mode(&self, mode: CredentialMode) -> Result<()> {
        *self.mode.lock().unwrap() = mode;
        Ok(())
    }
    fn active_explicit_credential(&self) -> Option<ResolvedCredential> {
        match self.credential_mode() {
            CredentialMode::ApiKey => Some(ResolvedCredential::ApiKey),
            CredentialMode::OAuth => Some(ResolvedCredential::Oauth),
            CredentialMode::Auto => None,
        }
    }
    fn active_resolved_credential(&self) -> Option<ResolvedCredential> {
        self.active_explicit_credential()
    }
    fn account_pin(&self, kind: Family) -> Option<AccountPin> {
        self.pins.lock().unwrap().get(kind.key()).cloned()
    }
    fn set_account_pin(&self, kind: Family, pin: Option<AccountPin>) -> Result<()> {
        let mut pins = self.pins.lock().unwrap();
        match pin {
            Some(pin) => {
                if self.cli_on_claude_pin && kind == Family::Claude {
                    pins.insert(
                        "claude-code".into(),
                        AccountPin {
                            label: "transport-instance".into(),
                            ..pin.clone()
                        },
                    );
                    self.cli_active.store(true, Ordering::Relaxed);
                    *self.mode.lock().unwrap() = CredentialMode::Auto;
                }
                pins.insert(kind.key().into(), pin);
            }
            None => {
                pins.remove(kind.key());
            }
        }
        Ok(())
    }
    fn oauth_account_label(&self) -> Option<String> {
        self.account_pin(self.family).map(|pin| pin.label)
    }
    fn set_route_selection(&self, selection: &crate::provider::RouteSelection) -> Result<()> {
        self.set_model(&selection.routed_model_spec())
    }
    fn fork(&self) -> Arc<dyn Provider> {
        Arc::new(Self {
            family: self.family,
            cli_on_claude_pin: self.cli_on_claude_pin,
            cli_active: AtomicBool::new(self.cli_active.load(Ordering::Relaxed)),
            mode: StdMutex::new(self.credential_mode()),
            pins: StdMutex::new(self.pins.lock().unwrap().clone()),
            model: StdMutex::new(self.model()),
        })
    }
}
fn agent() -> Agent {
    Agent::new(
        Arc::new(Api::new(Family::OpenAi, CredentialMode::ApiKey)),
        Registry::empty(),
    )
}
fn sessions() -> SessionAgents {
    Arc::new(super::super::session_manager::SessionManager::new())
}
fn input(selectors: Vec<String>, target: Option<String>) -> StartupAccountRequest {
    StartupAccountRequest {
        attempt: uuid::Uuid::new_v4().to_string(),
        client_instance_id: "private-startup-window".into(),
        target_session_id: target,
        selectors,
        model: None,
    }
}
fn request(input: &StartupAccountRequest, op: &str) -> Request {
    Request::RuntimeCommand {
        id: 7,
        command: "ssh_account".into(),
        args: vec![op.into(), serde_json::to_string(input).unwrap()],
    }
}
fn subscribe(input: &StartupAccountRequest) -> Request {
    serde_json::from_value(serde_json::json!({"type":"subscribe", "id":8, "working_dir":std::env::current_dir().unwrap(), "client_instance_id":input.client_instance_id, "target_session_id":input.target_session_id})).unwrap()
}
async fn bind(
    receipt: Arc<Receipt>,
    input: &StartupAccountRequest,
    connection: &str,
    agent: &Agent,
) -> Option<Prepared> {
    let mut prepared = prepare(Some(receipt), &mut subscribe(input), connection)
        .await
        .unwrap();
    registered(
        &mut prepared,
        agent.session_id(),
        Some(agent.server_turn_observer()),
    );
    prepared
}
fn apply(receipt: &Receipt, connection: &str, agent: &mut Agent) -> Result<serde_json::Value> {
    choice::apply(receipt, connection, agent, None)
}

#[path = "account_startup_cli_tests.rs"]
mod cli;
#[path = "account_startup/pin_tests.rs"]
mod pin_tests;
#[path = "account_startup_replay_tests.rs"]
mod replay;
#[path = "account_startup_socket_tests.rs"]
mod socket;
