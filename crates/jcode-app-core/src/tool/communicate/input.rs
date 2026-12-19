// Purpose: Deserialize swarm tool inputs and derive the spawn prompt and required spawn label.
// Invariants: A spawn prompt prefers a nonblank initial_message over prompt and a missing or blank spawn label is an error.
// Outbound module/file tree:
// crates/jcode-app-core/src/tool/communicate/input.rs
// ├── crates/jcode-app-core/src/tool/communicate.rs
// ├── crates/jcode-base/src/plan.rs
// ├── crates/jcode-base/src/protocol.rs
// ├── external: anyhow [runtime]
// └── external: serde [runtime]
use super::*;

#[derive(Clone, Deserialize)]
pub(super) struct CommunicateInput {
    pub(super) action: String,
    pub(super) key: Option<String>,
    pub(super) value: Option<String>,
    /// Agent profile for a spawned worker's persona and tool narrowing.
    pub(super) agent: Option<String>,
    pub(super) message: Option<String>,
    #[serde(default)]
    pub(super) to_session: Option<String>,
    /// Cross-swarm DM target: swarm label or id (see list_swarms).
    #[serde(default)]
    pub(super) to_swarm: Option<String>,
    pub(super) channel: Option<String>,
    #[serde(default)]
    pub(super) proposer_session: Option<String>,
    #[serde(default)]
    pub(super) reason: Option<String>,
    #[serde(default)]
    pub(super) target_session: Option<String>,
    #[serde(default)]
    pub(super) role: Option<String>,
    #[serde(default)]
    pub(super) working_dir: Option<String>,
    #[serde(default)]
    pub(super) initial_message: Option<String>,
    #[serde(default)]
    pub(super) prompt: Option<String>,
    /// Spawn: ordered todos to seed into the worker's lane.
    #[serde(default)]
    pub(super) tasks: Option<Vec<String>>,
    #[serde(default)]
    pub(super) limit: Option<usize>,
    #[serde(default)]
    pub(super) task_id: Option<String>,
    #[serde(default)]
    pub(super) spawn_if_needed: Option<bool>,
    #[serde(default)]
    pub(super) prefer_spawn: Option<bool>,
    #[serde(default)]
    pub(super) plan_items: Option<Vec<PlanItem>>,
    #[serde(default)]
    pub(super) target_status: Option<Vec<String>>,
    #[serde(default)]
    pub(super) session_ids: Option<Vec<String>>,
    #[serde(default)]
    pub(super) mode: Option<String>,
    #[serde(default)]
    pub(super) timeout_minutes: Option<u64>,
    #[serde(default)]
    pub(super) wake: Option<bool>,
    #[serde(default)]
    pub(super) background: Option<bool>,
    #[serde(default)]
    pub(super) notify: Option<bool>,
    #[serde(default)]
    pub(super) delivery: Option<CommDeliveryMode>,
    #[serde(default)]
    pub(super) force: Option<bool>,
    #[serde(default)]
    pub(super) status: Option<String>,
    #[serde(default)]
    pub(super) validation: Option<String>,
    #[serde(default)]
    pub(super) follow_up: Option<String>,
    #[serde(default)]
    pub(super) spawn_mode: Option<String>,
    /// One-line summary shown collapsed in the recipient's UI for long
    /// message/report bodies. Required when the body exceeds the collapse
    /// threshold.
    #[serde(default)]
    pub(super) tldr: Option<String>,
    /// Optional model override, authorized by the user's opt-in and exact allowlist.
    #[serde(default)]
    pub(super) model: Option<String>,
    /// Short human-readable label for a spawned agent shown in swarm UI.
    /// Required and nonblank for the explicit `spawn` action.
    #[serde(default)]
    pub(super) label: Option<String>,
    /// Phase (todo `stage`) a spawned worker's lane joins. Defaults to the
    /// active phase.
    #[serde(default, alias = "stage")]
    pub(super) phase: Option<u32>,
}

impl CommunicateInput {
    pub(super) fn spawn_initial_message(&self) -> Option<String> {
        self.initial_message
            .as_ref()
            .filter(|message| !message.trim().is_empty())
            .cloned()
            .or_else(|| {
                self.prompt
                    .as_ref()
                    .filter(|prompt| !prompt.trim().is_empty())
                    .cloned()
            })
    }

    pub(super) fn required_spawn_label(&self) -> anyhow::Result<String> {
        let label = self
            .label
            .as_deref()
            .ok_or_else(|| anyhow::anyhow!("'label' is required for spawn action"))?
            .trim();
        if label.is_empty() {
            return Err(anyhow::anyhow!(
                "'label' must not be blank for spawn action"
            ));
        }
        Ok(label.to_string())
    }
}
