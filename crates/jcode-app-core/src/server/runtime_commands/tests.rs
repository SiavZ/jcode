// Purpose: Exercise task ownership, runtime state reporting, toggles and role launch arguments.
// Invariants: Use a provider that rejects inference and verify cross-session cancellation leaves the owner in control.
// Outbound module/file tree:
// crates/jcode-app-core/src/server/runtime_commands/tests.rs
// ├── crates/jcode-app-core/src/agent.rs
// ├── crates/jcode-app-core/src/server/runtime_commands/dispatch.rs
// ├── crates/jcode-app-core/src/server/runtime_commands_helpers_01.rs
// ├── crates/jcode-app-core/src/tool/mod.rs
// ├── crates/jcode-base/src/background.rs
// ├── crates/jcode-base/src/bus.rs
// ├── crates/jcode-base/src/env.rs
// ├── crates/jcode-base/src/message.rs
// ├── crates/jcode-base/src/provider/mod.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-env/src/lib.rs
// ├── crates/jcode-harness-api/src/lib.rs
// ├── external: async_trait [test]
// ├── external: chrono [test]
// ├── external: serde_json [test]
// ├── external: std [test]
// ├── external: tempfile [test]
// └── external: tokio [test]
use super::*;
use std::sync::Arc;

#[derive(Default)]
struct NoInferenceProvider {
    tier: std::sync::Mutex<Option<String>>,
}
#[async_trait::async_trait]
impl crate::provider::Provider for NoInferenceProvider {
    async fn complete(
        &self,
        _: &[crate::message::Message],
        _: &[crate::message::ToolDefinition],
        _: &str,
        _: Option<&str>,
    ) -> Result<crate::provider::EventStream> {
        panic!("Runtime status commands must never invoke a provider");
    }
    fn name(&self) -> &str {
        "test"
    }
    fn fork(&self) -> Arc<dyn crate::provider::Provider> {
        Arc::new(Self::default())
    }
    fn service_tier(&self) -> Option<String> {
        self.tier.lock().unwrap().clone()
    }
    fn set_service_tier(&self, tier: &str) -> Result<()> {
        *self.tier.lock().unwrap() = if tier == "off" {
            None
        } else {
            Some(tier.into())
        };
        Ok(())
    }
}

#[tokio::test]
async fn background_cancel_stops_only_this_sessions_tasks() {
    let manager = crate::background::global();
    let info = manager
        .spawn("bash", "tasks-dialog-owner", |_| async {
            tokio::time::sleep(std::time::Duration::from_secs(60)).await;
            Ok(crate::background::TaskResult {
                exit_code: Some(0),
                error: None,
                status: None,
            })
        })
        .await;
    let id = vec![info.task_id.clone()];
    assert!(background_cancel("someone-else", &id).await.is_err());
    assert!(
        background_cancel("tasks-dialog-owner", &["../x".into()])
            .await
            .is_err()
    );
    let (data, _) = background_cancel("tasks-dialog-owner", &id).await.unwrap();
    assert_eq!(data["cancelled"], true);
    let status = manager.status(&info.task_id).await.unwrap();
    assert_eq!(status.status, crate::bus::BackgroundTaskStatus::Failed);
}

#[cfg(unix)]
#[tokio::test]
async fn background_cancel_ownership_check_does_not_settle_another_sessions_task() {
    let manager = crate::background::global();
    let mut exited = jcode_env::command("true").spawn().unwrap();
    exited.wait().unwrap();
    let info = manager.reserve_task_info();
    manager
        .register_detached_task(
            &info,
            "bash",
            None,
            "tasks-dialog-detached-owner",
            exited.id(),
            &chrono::Utc::now().to_rfc3339(),
            true,
            true,
        )
        .await;
    let id = vec![info.task_id.clone()];
    assert!(background_cancel("someone-else", &id).await.is_err());
    let raw: crate::background::TaskStatusFile =
        serde_json::from_slice(&std::fs::read(&info.status_file).unwrap()).unwrap();
    assert_eq!(
        raw.status,
        crate::bus::BackgroundTaskStatus::Running,
        "a foreign session's request must not settle or publish the task"
    );
    let (data, _) = background_cancel("tasks-dialog-detached-owner", &id)
        .await
        .unwrap();
    assert_eq!(data["cancelled"], false, "the owner's request settles it");
}

#[tokio::test]
#[allow(clippy::await_holding_lock)]
async fn runtime_commands_read_actual_state_without_inference() {
    let _lock = crate::storage::lock_test_env();
    let home = tempfile::TempDir::new().unwrap();
    let old = jcode_env::var_os("JCODE_HOME");
    crate::env::set_var("JCODE_HOME", home.path());
    struct Restore(Option<std::ffi::OsString>);
    impl Drop for Restore {
        fn drop(&mut self) {
            if let Some(value) = &self.0 {
                crate::env::set_var("JCODE_HOME", value);
            } else {
                crate::env::remove_var("JCODE_HOME");
            }
        }
    }
    let _restore = Restore(old);
    let provider: Arc<dyn crate::provider::Provider> = Arc::new(NoInferenceProvider::default());
    let registry = crate::tool::Registry::new(provider.clone()).await;
    let mut agent = Agent::new_with_initial_working_dir(provider, registry, home.path().to_str());
    for command in [
        RuntimeCommand::Skills,
        RuntimeCommand::Context,
        RuntimeCommand::Info,
        RuntimeCommand::Cache,
        RuntimeCommand::Memory,
        RuntimeCommand::Agents,
        RuntimeCommand::SubagentModel,
        RuntimeCommand::Autoreview,
        RuntimeCommand::Autojudge,
        RuntimeCommand::Transport,
        RuntimeCommand::Fast,
        RuntimeCommand::Telemetry,
    ] {
        let (data, message) = execute(&mut agent, command, &["status".into()], true, Value::Null)
            .await
            .unwrap();
        assert!(data.is_object(), "{command:?}");
        assert!(!message.is_empty(), "{command:?}");
        if command == RuntimeCommand::Skills {
            assert!(
                data["endorsed"]
                    .as_array()
                    .is_some_and(|skills| !skills.is_empty())
            );
            assert!(message.contains("Endorsed skills"));
        }
        if command == RuntimeCommand::Context {
            assert!(data.get("messages").is_some());
            assert!(data["system_prompt"]["pending_memory_included"] == false);
        }
    }
    execute(
        &mut agent,
        RuntimeCommand::Autoreview,
        &["on".into()],
        true,
        Value::Null,
    )
    .await
    .unwrap();
    assert_eq!(agent.autoreview_enabled(), Some(true));
    execute(
        &mut agent,
        RuntimeCommand::Autojudge,
        &["off".into()],
        true,
        Value::Null,
    )
    .await
    .unwrap();
    assert_eq!(agent.autojudge_enabled(), Some(false));
    execute(
        &mut agent,
        RuntimeCommand::Agents,
        &["review".into(), "inherit".into()],
        true,
        Value::Null,
    )
    .await
    .unwrap();
    assert_eq!(agent.runtime_agent_model_overrides()["review"], "inherit");
    for alias in ["ultra", "ultrafast", "ultra-fast"] {
        let (data, _) = execute(
            &mut agent,
            RuntimeCommand::Fast,
            &[alias.into()],
            true,
            Value::Null,
        )
        .await
        .unwrap();
        assert_eq!(data["service_tier"], "ultrafast");
        assert_eq!(
            agent.provider_handle().service_tier().as_deref(),
            Some("ultrafast")
        );
    }
    agent.provider_handle().set_service_tier("off").unwrap();
    execute(&mut agent, RuntimeCommand::Fast, &[], true, Value::Null)
        .await
        .unwrap();
    assert_eq!(
        agent.provider_handle().service_tier().as_deref(),
        Some("priority")
    );
    execute(&mut agent, RuntimeCommand::Fast, &[], true, Value::Null)
        .await
        .unwrap();
    assert_eq!(agent.provider_handle().service_tier(), None);
    assert!(
        execute(&mut agent, RuntimeCommand::Subagent, &[], true, Value::Null)
            .await
            .is_err()
    );
    assert!(
        execute(
            &mut agent,
            RuntimeCommand::Transport,
            &["typo".into()],
            true,
            Value::Null
        )
        .await
        .is_err()
    );
}
#[test]
fn toggle_and_status_are_distinct() {
    assert_eq!(boolean_action(&[], true, true).unwrap(), Some(false));
    assert_eq!(
        boolean_action(&["status".into()], true, true).unwrap(),
        None
    );
    assert_eq!(boolean_action(&[], false, false).unwrap(), None);
    assert!(boolean_action(&["typo".into()], false, false).is_err());
    assert!(boolean_action(&["on".into(), "off".into()], false, false).is_err());
}
#[test]
fn role_arguments_preserve_model_and_task_and_reject_unsupported_resume() {
    let args = [
        "--model",
        "openai:gpt-5",
        "--type",
        "research",
        "inspect",
        "code",
    ]
    .map(str::to_string);
    assert_eq!(
        role_args(&args, "swarm").unwrap(),
        (
            Some("openai:gpt-5".into()),
            "research".into(),
            "inspect code".into()
        )
    );
    let args = ["openai:gpt-5", "inspect", "code"].map(str::to_string);
    assert_eq!(
        role_args(&args, "review").unwrap().0.as_deref(),
        Some("openai:gpt-5")
    );
    assert!(role_args(&["--model".into()], "swarm").is_err());
    assert!(role_args(&["--continue".into(), "session".into()], "swarm").is_err());
}
