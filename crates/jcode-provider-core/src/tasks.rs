//! Purpose: Provider-owned tasks that cannot be represented as Jcode worker sessions.

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize, PartialEq, Eq)]
pub struct ProviderTask {
    pub task_id: String,
    #[serde(default)]
    pub run_id: String,
    pub description: String,
    pub kind: String,
    pub status: String,
    pub output: String,
}

impl ProviderTask {
    pub fn is_running(&self) -> bool {
        !matches!(self.status.as_str(), "completed" | "failed" | "stopped")
    }
}
