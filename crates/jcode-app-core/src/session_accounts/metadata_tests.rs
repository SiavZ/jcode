// Purpose: Verify session account info and changed events carry persisted, runtime-resolved and failover pin metadata, plus Claude Code default guidance.
// Invariants: Runtime-resolved pins and failover metadata override persisted pins, and an unpinned direct runtime follows the default account.
// Outbound module/file tree:
// crates/jcode-app-core/src/session_accounts/metadata_tests.rs
// ├── crates/jcode-app-core/src/session_accounts.rs
// ├── crates/jcode-base/src/auth/codex.rs
// ├── crates/jcode-base/src/auth/test_sandbox.rs
// ├── crates/jcode-base/src/message.rs
// ├── crates/jcode-base/src/protocol.rs
// ├── crates/jcode-base/src/provider/mod.rs
// ├── external: anyhow [test]
// ├── external: async_trait [test]
// ├── external: chrono [test]
// └── external: std [test]
use super::*;
use crate::message::{Message, ToolDefinition};
use crate::provider::EventStream;
use async_trait::async_trait;

#[derive(Clone, Default)]
struct MetadataProvider {
    pin: Option<AccountPin>,
    resolved: Option<String>,
}

#[async_trait]
impl Provider for MetadataProvider {
    async fn complete(
        &self,
        _messages: &[Message],
        _tools: &[ToolDefinition],
        _system: &str,
        _resume_session_id: Option<&str>,
    ) -> Result<EventStream> {
        anyhow::bail!("metadata tests must not invoke inference")
    }

    fn name(&self) -> &str {
        "direct-compatible"
    }

    fn fork(&self) -> std::sync::Arc<dyn Provider> {
        std::sync::Arc::new(self.clone())
    }

    fn account_pin(&self, kind: AccountProviderKind) -> Option<AccountPin> {
        (kind == AccountProviderKind::OpenAi)
            .then(|| self.pin.clone())
            .flatten()
    }

    fn resolved_account_label(&self, kind: AccountProviderKind) -> Option<String> {
        (kind == AccountProviderKind::OpenAi)
            .then(|| self.resolved.clone())
            .flatten()
    }
}

#[test]
fn claude_code_default_guidance_uses_plural_accounts_command() {
    let _sandbox = crate::auth::test_sandbox::AuthTestSandbox::new().unwrap();
    let error = set_default_label(AccountProviderKind::ClaudeCode, "research team")
        .unwrap_err()
        .to_string();
    assert!(error.contains("/accounts claude-code switch research team"));
    assert!(!error.contains("/account "));
}

fn store_openai_accounts() {
    crate::auth::codex::save_auth_file(&crate::auth::codex::JcodeOpenAiAuthFile {
        openai_accounts: ["otter", "fox", "panda"]
            .into_iter()
            .map(|name| crate::auth::codex::OpenAiAccount {
                record_id: None,
                label: format!("openai-{name}"),
                access_token: format!("access-{name}"),
                refresh_token: format!("refresh-{name}"),
                id_token: None,
                account_id: None,
                expires_at: Some(chrono::Utc::now().timestamp() + 3600),
                email: Some(format!("{name}@example.invalid")),
            })
            .collect(),
        active_openai_account: Some("openai-otter".to_string()),
    })
    .unwrap();
}

fn persisted_fox_pin() -> BTreeMap<String, AccountPin> {
    BTreeMap::from([(
        "openai".to_string(),
        AccountPin::new("openai-fox", Some("fox@example.invalid".to_string())),
    )])
}

#[test]
fn direct_runtime_persisted_pin_metadata_reaches_changed_event_and_history() {
    let _sandbox = crate::auth::test_sandbox::AuthTestSandbox::new().unwrap();
    store_openai_accounts();
    let provider = MetadataProvider::default();
    let pins = persisted_fox_pin();
    let info = account_info_with_pins(&provider, &pins, AccountProviderKind::OpenAi);
    assert_eq!(info.label.as_deref(), Some("openai-fox"));
    assert!(info.pinned);
    assert!(!info.is_default);
    let snapshot = account_infos_with_pins(&provider, &pins);
    assert_eq!(
        snapshot.iter().find(|row| row.provider == "openai"),
        Some(&info)
    );
    assert_eq!(account_infos_from_pins(&pins, &BTreeMap::new()), snapshot);
    let event = account_changed_event_with_pins(
        &provider,
        &pins,
        AccountProviderKind::OpenAi,
        Some("pin changed".to_string()),
    );
    assert!(
        matches!(event, crate::protocol::ServerEvent::SessionAccountChanged {
        label: Some(label), pinned: true, is_default: false, reason: Some(reason), ..
    } if label == "openai-fox" && reason == "pin changed")
    );
}

#[test]
fn direct_runtime_unpin_metadata_follows_default() {
    let _sandbox = crate::auth::test_sandbox::AuthTestSandbox::new().unwrap();
    store_openai_accounts();
    let provider = MetadataProvider::default();
    let info = account_info_with_pins(&provider, &BTreeMap::new(), AccountProviderKind::OpenAi);
    assert_eq!(info.label.as_deref(), Some("openai-otter"));
    assert!(!info.pinned);
    assert!(info.is_default);
}

#[test]
fn runtime_resolved_pin_and_failover_metadata_override_persisted_pin() {
    let _sandbox = crate::auth::test_sandbox::AuthTestSandbox::new().unwrap();
    store_openai_accounts();
    let pins = persisted_fox_pin();
    let provider = MetadataProvider {
        pin: Some(AccountPin::new("openai-panda", None)),
        resolved: Some("openai-panda".to_string()),
    };
    let info = account_info_with_pins(&provider, &pins, AccountProviderKind::OpenAi);
    assert_eq!(info.label.as_deref(), Some("openai-panda"));
    assert!(info.pinned);
    let provider = MetadataProvider {
        pin: None,
        resolved: Some("openai-otter".to_string()),
    };
    let info = account_info_with_pins(&provider, &pins, AccountProviderKind::OpenAi);
    assert_eq!(info.label.as_deref(), Some("openai-otter"));
    assert!(
        !info.pinned,
        "an authoritative live unpin must not be resurrected"
    );
    assert!(info.is_default);
}
