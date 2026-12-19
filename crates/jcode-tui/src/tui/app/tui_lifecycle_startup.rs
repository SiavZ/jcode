// Purpose: Prepare local and minimal constructor inputs and queue startup or ambient work.
// Invariants: Skip local MCP configuration for remote and replay clients and retain existing session model metadata.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/tui_lifecycle_startup.rs
// ├── crates/jcode-app-core/src/perf.rs
// ├── crates/jcode-app-core/src/tool/ambient/session_registry.rs
// ├── crates/jcode-app-core/src/tool/mod.rs
// ├── crates/jcode-base/src/mcp/manager.rs
// ├── crates/jcode-base/src/mcp/protocol/config.rs
// ├── crates/jcode-base/src/session.rs
// ├── crates/jcode-base/src/session/message_helpers.rs
// ├── crates/jcode-base/src/skill.rs
// ├── crates/jcode-provider-core/src/provider.rs
// ├── crates/jcode-tui/src/tui/app.rs
// ├── crates/jcode-tui/src/tui/app/runtime_types.rs
// ├── crates/jcode-tui/src/tui/app/tests/support_failover/part_01.rs
// ├── crates/jcode-tui/src/tui/app/tui_lifecycle_initial_state.rs
// └── external: tokio [runtime]
use super::*;

impl App {
    pub(in crate::tui::app) fn new_minimal_with_session(
        provider: Arc<dyn Provider>,
        registry: Registry,
        mut session: Session,
    ) -> Self {
        let skills = Arc::new(SkillRegistry::default());
        // Remote and replay clients never connect MCP servers locally (the
        // server owns them), so skip parsing ~/.claude.json and friends on the
        // first-frame path.
        let mcp_manager = Arc::new(RwLock::new(McpManager::with_config(
            crate::mcp::McpConfig::default(),
        )));
        if session.model.is_none() {
            session.model = Some(provider.model());
        }
        if session.provider_key.is_none() {
            session.provider_key = crate::session::derive_session_provider_key(provider.name());
        }
        Self::from_session(provider, registry, session, skills, mcp_manager, None)
    }

    pub fn new(provider: Arc<dyn Provider>, registry: Registry) -> Self {
        let t0 = std::time::Instant::now();
        let skills = SkillRegistry::shared_snapshot();
        let t_skills = t0.elapsed();
        let mcp_manager = Arc::new(RwLock::new(McpManager::new()));
        let mut session = Session::create(None, None);
        session.mark_active();
        session.model = Some(provider.model());
        session.provider_key = crate::session::derive_session_provider_key(provider.name());
        session.ensure_initial_session_context_message();
        Self::from_session(
            provider,
            registry,
            session,
            skills,
            mcp_manager,
            Some((t0, t_skills)),
        )
    }

    pub fn new_for_test_harness(provider: Arc<dyn Provider>, registry: Registry) -> Self {
        // Pin the perf tier before anything touches `perf::profile()`: on a
        // loaded host the auto-detected Reduced/Minimal tier changes rendered
        // output (perf badge in the header, animation gating), which makes
        // frame-snapshot tests flake under parallel cargo builds.
        crate::perf::pin_full_profile_for_tests();
        #[cfg(test)]
        super::super::tests::pin_test_thread_home();
        let mut app = Self::new(provider, registry);
        app.runtime_mode = AppRuntimeMode::TestHarness;
        app.is_remote = false;
        app.is_replay = false;
        app
    }

    /// Configure ambient mode: override system prompt and queue an initial message.
    pub fn set_ambient_mode(&mut self, system_prompt: String, initial_message: String) {
        self.ambient_system_prompt = Some(system_prompt);
        crate::tool::ambient::register_ambient_session(self.session.id.clone());
        self.queued_messages.push(initial_message);
        self.is_processing = true;
        self.status = ProcessingStatus::Sending;
        self.processing_started = Some(Instant::now());
        self.pending_turn = true;
    }

    /// Queue a startup message that should be auto-sent when the TUI starts.
    pub fn queue_startup_message(&mut self, message: String) {
        if message.trim().is_empty() {
            return;
        }
        self.queued_messages.push(message);
        self.is_processing = true;
        self.status = ProcessingStatus::Sending;
        self.processing_started = Some(Instant::now());
        self.pending_turn = true;
    }
}
