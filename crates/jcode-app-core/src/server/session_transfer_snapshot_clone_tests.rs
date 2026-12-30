// Purpose: Round-trip split and transfer children constructed from a configured parent.
// Invariants: Retain inherited configuration while clearing ownership that belongs to the source session.
// Outbound module/file tree:
// crates/jcode-app-core/src/server/session_transfer_snapshot_clone_tests.rs
// ├── crates/jcode-app-core/src/server/session_transfer_snapshot.rs
// ├── crates/jcode-app-core/src/session_env.rs
// ├── crates/jcode-base/src/env.rs
// ├── crates/jcode-base/src/message.rs
// ├── crates/jcode-base/src/provider/mod.rs
// ├── crates/jcode-base/src/session.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-env/src/lib.rs
// ├── external: serde_json [test]
// ├── external: std [test]
// └── external: tempfile [test]
//! Persisted-state regression for both daemon child consumers.
//! Inbound tree: session_transfer_snapshot tests -> split and transfer constructors.
//! Outbound tree: isolated storage -> saved parent -> child save/load -> state assertions.
use super::*;

#[test]
fn daemon_children_preserve_full_configuration_and_reset_source_ownership() {
    let _lock = crate::storage::lock_test_env();
    let home = tempfile::tempdir().unwrap();
    let previous = ["JCODE_HOME", "JCODE_OPENROUTER_CACHE_NAMESPACE"]
        .map(|name| (name, jcode_env::var_os(name)));
    crate::env::set_var("JCODE_HOME", home.path());
    use crate::provider::external::{OpenRouterRuntimeSpec, register_openrouter_factory};
    register_openrouter_factory(|spec| match spec {
        OpenRouterRuntimeSpec::NamedProfile { name, config } => Ok(std::sync::Arc::new(
            jcode_provider_openrouter_runtime::OpenRouterProvider::new_named_openai_compatible(
                &name, &config,
            )?,
        )),
        _ => anyhow::bail!("only named profiles here"),
    });
    let result = std::panic::catch_unwind(|| {
        std::fs::write(
            home.path().join("config.toml"),
            r#"
[providers.custom-provider]
type = "openai-compatible"
auth = "bearer"
api_key = "fixture"
base_url = "http://127.0.0.1:1/local"
default_model = "future-model"
model_catalog = false
[[providers.custom-provider.models]]
id = "future-model"
"#,
        )
        .unwrap();
        crate::config::Config::invalidate_cache();
        let mut parent = Session::create(None, None);
        parent.model = Some("future-model".into());
        parent.provider_key = Some("custom-provider".into());
        parent.route_api_method = Some("openai-compatible:custom-provider".into());
        parent.reasoning_effort = Some("high".into());
        parent.context_cap = Some(32000);
        parent.account_pins.insert(
            "openai".into(),
            crate::session::AccountPin::new("account-a", Some("identity-a".into())),
        );
        parent.account_failover = Some(false);
        parent.account_failover_home = parent.account_pins.clone();
        parent
            .agent_model_overrides
            .insert("review".into(), "inherit".into());
        parent.subagent_model = Some("worker-model".into());
        parent.provider_session_id = Some("source-upstream".into());
        parent.model_usage_turn_id = Some("source-turn".into());
        parent.add_message(
            crate::message::Role::User,
            vec![crate::message::ContentBlock::Text {
                text: "daemon history".into(),
                cache_control: None,
            }],
        );
        parent.save().unwrap();
        assert!(clone_split_session(&parent.id, None).is_err());
        let config = crate::config::config();
        parent.gateway_binding = crate::provider_catalog::configured_gateway_binding(
            &config.providers["custom-provider"],
        );
        parent.save().unwrap();
        let mut unsaved = parent.clone();
        unsaved.reasoning_effort = Some("low".into());
        unsaved.context_cap = Some(1000);
        let (fork_id, _) = clone_split_session(&parent.id, Some(&unsaved)).unwrap();
        let (transfer_id, _) = create_transfer_child_session(&parent.id, &parent, None).unwrap();
        for id in [&fork_id, &transfer_id] {
            let child = Session::load(id).unwrap();
            let source = serde_json::to_value(&parent).unwrap();
            let result = serde_json::to_value(&child).unwrap();
            for key in [
                "model",
                "provider_key",
                "route_api_method",
                "gateway_binding",
                "reasoning_effort",
                "context_cap",
                "account_pins",
                "account_failover",
                "agent_model_overrides",
                "subagent_model",
            ] {
                assert_eq!(result.get(key), source.get(key), "daemon inherited {key}");
            }
            assert_ne!(child.id, parent.id);
            assert_eq!(child.parent_id.as_deref(), Some(parent.id.as_str()));
            assert!(child.provider_session_id.is_none());
            assert!(child.model_usage_turn_id.is_none());
            assert!(child.account_failover_home.is_empty());
            if id == &fork_id {
                assert_eq!(child.messages[0].id, parent.messages[0].id);
                assert_eq!(child.messages.len(), parent.messages.len() + 1);
            } else {
                assert!(child.messages.is_empty());
                assert!(child.compaction.is_none());
            }
            crate::session_env::remove_session_env(id);
        }
    });
    register_openrouter_factory(|_| anyhow::bail!("no OpenRouter runtime in this test binary"));
    crate::config::Config::invalidate_cache();
    for (name, value) in previous {
        match value {
            Some(value) => crate::env::set_var(name, value),
            None => crate::env::remove_var(name),
        }
    }
    if let Err(error) = result {
        std::panic::resume_unwind(error);
    }
}
