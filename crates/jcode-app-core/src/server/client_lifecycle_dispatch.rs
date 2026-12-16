//! Purpose: Route every attached request to its owning handler.
//! Invariants: The wire match stays exhaustive. Early replies bypass attachment updates and disconnects stop the reader.
//! Outbound module/file tree:
//! crates/jcode-app-core/src/server/client_lifecycle_dispatch.rs
//! ├── crates/jcode-app-core/src/server/client_lifecycle.rs
//! ├── crates/jcode-app-core/src/server/client_lifecycle_controls.rs
//! ├── crates/jcode-app-core/src/server/client_lifecycle_provider.rs
//! ├── crates/jcode-app-core/src/server/client_lifecycle_runtime.rs
//! ├── crates/jcode-app-core/src/server/client_lifecycle_session.rs
//! ├── crates/jcode-app-core/src/server/client_lifecycle_state.rs
//! ├── crates/jcode-app-core/src/server/client_lifecycle_subscribe.rs
//! ├── crates/jcode-app-core/src/server/client_lifecycle_swarm.rs
//! ├── crates/jcode-app-core/src/server/client_lifecycle_swarm_work.rs
//! ├── crates/jcode-app-core/src/server/client_lifecycle_turns.rs
//! └── crates/jcode-base/src/runtime_activity.rs
use super::*;

impl Connection<'_> {
    pub(super) async fn dispatch(
        &mut self,
        request: Request,
        activity: &mut Option<crate::runtime_activity::ActivityReservation>,
    ) -> Result<Dispatch> {
        match request {
            Request::ScreenContext { .. } => {
                unreachable!("Passive screen control dispatched before acknowledgment")
            }
            Request::ConfigureTools { .. }
            | Request::ListTools { .. }
            | Request::ToolResult { .. } => {
                unreachable!("SDK controls dispatched before acknowledgment")
            }
            Request::Cancel { .. } => unreachable!("Cancel dispatched before acknowledgment"),
            Request::ClientFocus { .. } => {
                unreachable!("focus reports are handled before acknowledgment")
            }
            Request::Message { .. }
            | Request::SoftInterrupt { .. }
            | Request::CancelSoftInterrupts { .. }
            | Request::BackgroundTool { .. }
            | Request::AgentTask { .. } => self.dispatch_turns(request).await,
            Request::Clear { .. }
            | Request::ResumeSession { .. }
            | Request::ResumeAllSessions { .. }
            | Request::SetSessionEnv { .. }
            | Request::SetSessionSaved { .. }
            | Request::PersistSession { .. }
            | Request::RenameSession { .. }
            | Request::SetFeature { .. }
            | Request::Split { .. }
            | Request::Transfer { .. }
            | Request::Compact { .. }
            | Request::TriggerMemoryExtraction { .. } => self.dispatch_session(request).await,
            Request::ListRewindCheckpoints { .. }
            | Request::RewindCheckpoint { .. }
            | Request::Rewind { .. }
            | Request::RewindUndo { .. }
            | Request::Ping { .. }
            | Request::PrepareDisconnect { .. }
            | Request::GetTodos { .. }
            | Request::GetState { .. }
            | Request::GetHistory { .. }
            | Request::GetModelCatalog { .. }
            | Request::GetCompactedHistory { .. }
            | Request::DebugCommand { .. }
            | Request::UpgradeRuntime { .. }
            | Request::Reload { .. } => self.dispatch_state(request).await,
            Request::Subscribe { .. } => self.dispatch_subscribe(request).await,
            Request::CycleModel { .. }
            | Request::RefreshModels { .. }
            | Request::SetPremiumMode { .. }
            | Request::SetModel { .. }
            | Request::SetRoute { .. }
            | Request::SetAgentModel { .. }
            | Request::SetSubagentModel { .. }
            | Request::RunSubagent { .. }
            | Request::SetContextCap { .. }
            | Request::SetReasoningEffort { .. }
            | Request::SetServiceTier { .. }
            | Request::SetTransport { .. }
            | Request::SetPlanningMode { .. }
            | Request::SetCompactionMode { .. }
            | Request::NotifyAuthChanged { .. }
            | Request::SwitchAnthropicAccount { .. }
            | Request::SwitchOpenAiAccount { .. }
            | Request::SetSessionAccount { .. }
            | Request::SetDefaultAccount { .. }
            | Request::SetAccountFailover { .. }
            | Request::ReplaceSessionAccountIdentity { .. }
            | Request::AccountUsage { .. }
            | Request::InvalidateOpenAiUsage { .. }
            | Request::InvalidateAnthropicUsage { .. } => self.dispatch_provider(request).await,
            Request::AgentRegister { .. }
            | Request::StdinResponse { .. }
            | Request::SetToolApproval { .. }
            | Request::ToolApprovalResponse { .. }
            | Request::AskUserResponse { .. }
            | Request::AgentCapabilities { .. }
            | Request::AgentContext { .. }
            | Request::NotifySession { .. }
            | Request::AppletAction { .. }
            | Request::CloseApplet { .. }
            | Request::Transcript { .. }
            | Request::VoiceActivity { .. }
            | Request::InputShell { .. }
            | Request::ClientDebugCommand { .. }
            | Request::ClientDebugResponse { .. } => self.dispatch_controls(request).await,
            Request::RuntimeCommand { .. } => self.dispatch_runtime(request, activity).await,
            Request::CommShare { .. }
            | Request::CommRead { .. }
            | Request::CommMessage { .. }
            | Request::CommList { .. }
            | Request::CommListSwarms { .. }
            | Request::CommSetSwarmLabel { .. }
            | Request::CommListChannels { .. }
            | Request::CommChannelMembers { .. }
            | Request::CommSummary { .. }
            | Request::CommStatus { .. }
            | Request::CommPlanStatus { .. }
            | Request::CommReadContext { .. }
            | Request::CommSubscribeChannel { .. }
            | Request::CommUnsubscribeChannel { .. }
            | Request::CommAwaitMembers { .. } => {
                swarm::dispatch(request, &self.client_event_tx, &self.control).await
            }
            Request::CommProposePlan { .. }
            | Request::CommApprovePlan { .. }
            | Request::CommRejectPlan { .. }
            | Request::CommSpawn { .. }
            | Request::CommListModels { .. }
            | Request::CommStop { .. }
            | Request::CommAssignRole { .. }
            | Request::CommReport { .. }
            | Request::CommResyncPlan { .. }
            | Request::CommAssignTask { .. }
            | Request::CommAssignNext { .. }
            | Request::CommTaskControl { .. } => {
                swarm_work::dispatch(request, &self.client_event_tx, &self.control).await
            }
        }
    }
}
