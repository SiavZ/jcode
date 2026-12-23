// Purpose: Provide todos, environment guards and test providers for the command tests.
// Invariants: SavedEnv restores each captured variable when dropped.
// Outbound module/file tree:
// src/cli/commands/tests/fixtures.rs
// ├── crates/jcode-base/src/env.rs
// ├── crates/jcode-base/src/todo.rs
// ├── crates/jcode-env/src/lib.rs
// ├── external: anyhow [test]
// ├── external: tokio [test]
// └── src/cli/commands_tests.rs
use super::*;

pub(super) fn run_delivery_goal(group: &str) -> crate::todo::TodoGoal {
    crate::todo::TodoGoal {
        group: Some(group.into()),
        delivery_state: Some(crate::todo::DeliveryState::PartiallyDelivered),
        ..Default::default()
    }
}

pub(super) fn test_todo(
    id: &str,
    status: &str,
    priority: &str,
    confidence: Option<ConfidenceState>,
    completion_confidence: Option<ConfidenceState>,
) -> crate::todo::TodoItem {
    crate::todo::TodoItem {
        id: id.to_string(),
        content: format!("todo {id}"),
        status: status.to_string(),
        priority: priority.to_string(),
        confidence,
        completion_confidence,
        ..Default::default()
    }
}

pub(super) fn dependency_todo(id: &str, dependencies: &[&str]) -> crate::todo::TodoItem {
    let mut todo = test_todo(id, "pending", "high", None, None);
    todo.waiting_on = dependencies.iter().map(|id| (*id).to_string()).collect();
    todo
}

pub(super) struct SavedEnv {
    vars: Vec<(String, Option<String>)>,
}

impl SavedEnv {
    pub(super) fn capture(keys: &[&str]) -> Self {
        Self {
            vars: keys
                .iter()
                .map(|key| (key.to_string(), jcode_env::var(key).ok()))
                .collect(),
        }
    }
}

impl Drop for SavedEnv {
    fn drop(&mut self) {
        for (key, value) in &self.vars {
            if let Some(value) = value {
                crate::env::set_var(key, value);
            } else {
                crate::env::remove_var(key);
            }
        }
    }
}

pub(super) struct TestProvider;

#[async_trait]
impl Provider for TestProvider {
    fn supports_video_input(&self) -> bool {
        true
    }

    async fn complete(
        &self,
        _messages: &[Message],
        _tools: &[ToolDefinition],
        _system: &str,
        _resume_session_id: Option<&str>,
    ) -> Result<EventStream> {
        let (tx, rx) = tokio_mpsc::channel::<Result<StreamEvent>>(4);
        tokio::spawn(async move {
            let _ = tx.send(Ok(StreamEvent::TextDelta("ok".to_string()))).await;
            let _ = tx
                .send(Ok(StreamEvent::MessageEnd {
                    stop_reason: Some("end_turn".to_string()),
                }))
                .await;
        });
        Ok(Box::pin(ReceiverStream::new(rx)))
    }

    fn name(&self) -> &str {
        "test"
    }

    fn fork(&self) -> Arc<dyn Provider> {
        Arc::new(Self)
    }
}

pub(super) struct OpenRouterSlotProvider;

#[async_trait]
impl Provider for OpenRouterSlotProvider {
    async fn complete(
        &self,
        _messages: &[Message],
        _tools: &[ToolDefinition],
        _system: &str,
        _resume_session_id: Option<&str>,
    ) -> Result<EventStream> {
        Err(anyhow::anyhow!(
            "the provider label test never sends a request"
        ))
    }

    fn name(&self) -> &str {
        "openrouter"
    }

    fn fork(&self) -> Arc<dyn Provider> {
        Arc::new(Self)
    }
}
