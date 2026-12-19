//! Purpose: Build the shared tool set and register session-specific tools for the enabled capabilities.
//! Invariants: Stateless tools may be shared. Registry-backed tools use weak handles and UI tools require explicit opt-in.
//! Outbound module/file tree:
//! crates/jcode-app-core/src/tool/registry_builtins.rs
//! ├── crates/jcode-app-core/src/tool/agentgrep.rs
//! ├── crates/jcode-app-core/src/tool/ambient.rs
//! ├── crates/jcode-app-core/src/tool/applet.rs
//! ├── crates/jcode-app-core/src/tool/apply_patch.rs
//! ├── crates/jcode-app-core/src/tool/ask_user.rs
//! ├── crates/jcode-app-core/src/tool/bash.rs
//! ├── crates/jcode-app-core/src/tool/batch.rs
//! ├── crates/jcode-app-core/src/tool/bg.rs
//! ├── crates/jcode-app-core/src/tool/browser.rs
//! ├── crates/jcode-app-core/src/tool/calendar.rs
//! ├── crates/jcode-app-core/src/tool/clock.rs
//! ├── crates/jcode-app-core/src/tool/codemode.rs
//! ├── crates/jcode-app-core/src/tool/communicate.rs
//! ├── crates/jcode-app-core/src/tool/computer/mod.rs
//! ├── crates/jcode-app-core/src/tool/conversation_search.rs
//! ├── crates/jcode-app-core/src/tool/debug_socket.rs
//! ├── crates/jcode-app-core/src/tool/desktop_selfdev.rs
//! ├── crates/jcode-app-core/src/tool/edit.rs
//! ├── crates/jcode-app-core/src/tool/feedback.rs
//! ├── crates/jcode-app-core/src/tool/gmail.rs
//! ├── crates/jcode-app-core/src/tool/jcode_docs.rs
//! ├── crates/jcode-app-core/src/tool/load_tools.rs
//! ├── crates/jcode-app-core/src/tool/lsp.rs
//! ├── crates/jcode-app-core/src/tool/memory.rs
//! ├── crates/jcode-app-core/src/tool/mod.rs
//! ├── crates/jcode-app-core/src/tool/panel.rs
//! ├── crates/jcode-app-core/src/tool/read.rs
//! ├── crates/jcode-app-core/src/tool/registry_catalog.rs
//! ├── crates/jcode-app-core/src/tool/registry_handles.rs
//! ├── crates/jcode-app-core/src/tool/selfdev/mod.rs
//! ├── crates/jcode-app-core/src/tool/session_search.rs
//! ├── crates/jcode-app-core/src/tool/side_panel.rs
//! ├── crates/jcode-app-core/src/tool/skill.rs
//! ├── crates/jcode-app-core/src/tool/todo.rs
//! ├── crates/jcode-app-core/src/tool/user_response.rs
//! ├── crates/jcode-app-core/src/tool/webfetch.rs
//! ├── crates/jcode-app-core/src/tool/websearch.rs
//! ├── crates/jcode-app-core/src/tool/write.rs
//! ├── crates/jcode-base/src/compaction.rs
//! ├── crates/jcode-base/src/logging.rs
//! ├── crates/jcode-base/src/skill.rs
//! ├── external: std [runtime]
//! └── external: tokio [runtime]

use super::*;

impl Registry {
    fn shared_skills_registry() -> Arc<RwLock<SkillRegistry>> {
        SkillRegistry::shared_registry()
    }

    fn insert_tool<T>(tools: &mut HashMap<String, Arc<dyn Tool>>, name: &str, tool: T)
    where
        T: Tool + 'static,
    {
        tools.insert(name.into(), Arc::new(tool) as Arc<dyn Tool>);
    }

    fn insert_tool_timed<T>(
        tools: &mut HashMap<String, Arc<dyn Tool>>,
        timings: &mut Vec<(String, u128)>,
        name: &str,
        make_tool: impl FnOnce() -> T,
    ) where
        T: Tool + 'static,
    {
        let start = std::time::Instant::now();
        Self::insert_tool(tools, name, make_tool());
        timings.push((name.to_string(), start.elapsed().as_millis()));
    }

    /// Create a lightweight empty registry (no tools, no skill loading).
    /// Used by remote-mode clients that don't execute tools locally.
    pub fn empty() -> Self {
        Self {
            tools: Arc::new(RwLock::new(HashMap::new())),
            mcp_policy: Arc::default(),
            plugin_mcp_refresh: Arc::default(),
            skills: Arc::new(RwLock::new(SkillRegistry::default())),
            compaction: Arc::new(RwLock::new(CompactionManager::new())),
        }
    }

    /// Base tools that are stateless and can be shared across sessions.
    /// Created once and cached in a OnceLock, then cloned (cheap Arc bumps) per session.
    pub(super) fn base_tools(
        skills: &Arc<RwLock<SkillRegistry>>,
    ) -> HashMap<String, Arc<dyn Tool>> {
        use std::sync::OnceLock;
        static BASE: OnceLock<HashMap<String, Arc<dyn Tool>>> = OnceLock::new();
        let base = BASE.get_or_init(|| {
            let init_start = std::time::Instant::now();
            let mut timings = Vec::new();
            let mut m = HashMap::new();
            Self::insert_tool_timed(&mut m, &mut timings, "read", read::ReadTool::new);
            Self::insert_tool_timed(&mut m, &mut timings, "write", write::WriteTool::new);
            Self::insert_tool_timed(
                &mut m,
                &mut timings,
                "agentgrep",
                agentgrep::AgentGrepTool::new,
            );
            Self::insert_tool_timed(
                &mut m,
                &mut timings,
                "side_panel",
                side_panel::SidePanelTool::new,
            );
            Self::insert_tool_timed(&mut m, &mut timings, "panel", panel::PanelTool::new);
            Self::insert_tool_timed(&mut m, &mut timings, "edit", edit::EditTool::new);
            // `multiedit` merged into `edit`, and `patch` into `apply_patch`.
            // Both old names still resolve through `resolve_tool_name`.
            Self::insert_tool_timed(
                &mut m,
                &mut timings,
                "apply_patch",
                apply_patch::ApplyPatchTool::new,
            );
            Self::insert_tool_timed(&mut m, &mut timings, "lsp", lsp::LspTool::new);
            Self::insert_tool_timed(&mut m, &mut timings, "bash", bash::BashTool::new);
            Self::insert_tool_timed(&mut m, &mut timings, "browser", browser::BrowserTool::new);
            Self::insert_tool_timed(
                &mut m,
                &mut timings,
                load_tools::LOAD_TOOLS_NAME,
                load_tools::LoadToolsTool::new,
            );
            #[cfg(target_os = "macos")]
            Self::insert_tool_timed(
                &mut m,
                &mut timings,
                "macos_computer_use",
                computer::ComputerTool::new,
            );
            Self::insert_tool_timed(
                &mut m,
                &mut timings,
                "webfetch",
                webfetch::WebFetchTool::new,
            );
            Self::insert_tool_timed(
                &mut m,
                &mut timings,
                "websearch",
                websearch::WebSearchTool::new,
            );
            Self::insert_tool_timed(
                &mut m,
                &mut timings,
                "maintainer_feedback",
                feedback::MaintainerFeedbackTool::new,
            );
            Self::insert_tool_timed(
                &mut m,
                &mut timings,
                "jcode_docs",
                jcode_docs::JcodeDocsTool::new,
            );
            Self::insert_tool_timed(&mut m, &mut timings, "todo", todo::TodoTool::new);
            Self::insert_tool_timed(&mut m, &mut timings, "bg", bg::BgTool::new);
            Self::insert_tool_timed(
                &mut m,
                &mut timings,
                "session_search",
                session_search::SessionSearchTool::new,
            );
            Self::insert_tool_timed(&mut m, &mut timings, "memory", memory::MemoryTool::new);
            // Initiative is temporarily unavailable. Keep its implementation and
            // saved data intact so it can be restored without a migration.
            Self::insert_tool_timed(&mut m, &mut timings, "gmail", gmail::GmailTool::new);
            Self::insert_tool_timed(
                &mut m,
                &mut timings,
                "calendar",
                calendar::CalendarTool::new,
            );
            Self::insert_tool_timed(&mut m, &mut timings, "clock", || clock::Clock);
            Self::insert_tool_timed(&mut m, &mut timings, "schedule", ambient::ScheduleTool::new);
            Self::insert_tool_timed(&mut m, &mut timings, "selfdev", selfdev::SelfDevTool::new);
            Self::insert_tool_timed(
                &mut m,
                &mut timings,
                "desktop_selfdev",
                desktop_selfdev::DesktopSelfDevTool::new,
            );
            let nonzero: Vec<String> = timings
                .iter()
                .filter(|(_, ms)| *ms > 0)
                .map(|(name, ms)| format!("{name}={ms}ms"))
                .collect();
            crate::logging::info(&format!(
                "[TIMING] registry_base_tools_init: total={}ms, nonzero=[{}]",
                init_start.elapsed().as_millis(),
                nonzero.join(", ")
            ));
            m
        });
        // Clone the Arc entries (cheap refcount bumps, not deep copies)
        let mut tools = base.clone();
        // SkillTool needs the skills registry reference (shared across sessions)
        Self::insert_tool(
            &mut tools,
            "skill_manage",
            skill::SkillTool::new(skills.clone()),
        );
        // The swarm tool captures the user-editable swarm prompt in its
        // description. Construct it once per session rather than sharing the
        // process-wide instance. Existing sessions keep their stable tool
        // definition (and provider KV cache), while newly created agents see
        // prompt edits immediately.
        Self::insert_tool(&mut tools, "swarm", communicate::CommunicateTool::new());
        tools
    }

    pub async fn new(_provider: Arc<dyn Provider>) -> Self {
        let start = std::time::Instant::now();
        let skills_start = std::time::Instant::now();
        let skills = Self::shared_skills_registry();
        let skills_ms = skills_start.elapsed().as_millis();
        let compaction_start = std::time::Instant::now();
        let compaction = Arc::new(RwLock::new(CompactionManager::new()));
        let compaction_ms = compaction_start.elapsed().as_millis();
        let registry_struct_start = std::time::Instant::now();
        let registry = Self {
            tools: Arc::new(RwLock::new(HashMap::new())),
            mcp_policy: Arc::default(),
            plugin_mcp_refresh: Arc::default(),
            skills: skills.clone(),
            compaction: compaction.clone(),
        };
        let registry_struct_ms = registry_struct_start.elapsed().as_millis();

        let base_start = std::time::Instant::now();
        let mut tools_map = Self::base_tools(&skills);
        let base_ms = base_start.elapsed().as_millis();

        // Per-session tools that need provider/registry references
        let session_tools_start = std::time::Instant::now();
        Self::insert_tool(
            &mut tools_map,
            "batch",
            batch::BatchTool::new(registry.downgrade()),
        );
        Self::insert_tool(
            &mut tools_map,
            "conversation_search",
            conversation_search::ConversationSearchTool::new(compaction),
        );
        // Codemode is opt-in (`[tools] codemode = true`). When off, the tool
        // is never registered, so it costs nothing and never reaches a model.
        if codemode::enabled() {
            Self::insert_tool(
                &mut tools_map,
                "codemode",
                codemode::CodemodeTool::new(registry.downgrade()),
            );
        }
        let session_tools_ms = session_tools_start.elapsed().as_millis();

        let write_start = std::time::Instant::now();
        *registry.tools.write().await = tools_map;
        let write_ms = write_start.elapsed().as_millis();
        crate::logging::info(&format!(
            "[TIMING] registry_new: skills={}ms, compaction={}ms, registry_struct={}ms, base_tools={}ms, session_tools={}ms, write={}ms, total={}ms",
            skills_ms,
            compaction_ms,
            registry_struct_ms,
            base_ms,
            session_tools_ms,
            write_ms,
            start.elapsed().as_millis()
        ));
        registry
    }

    /// Desktop opts in through its inline response renderer capability.
    /// Keep Desktop-only UI tools out of the base map so terminal/headless
    /// registries never advertise or execute them, including through batch
    /// and codemode.
    pub(crate) async fn set_desktop_ui_enabled(&self, enabled: bool) {
        if enabled {
            self.register(
                "user_response".into(),
                Arc::new(user_response::UserResponseTool),
            )
            .await;
            self.register("applet".into(), Arc::new(applet::AppletTool::new()))
                .await;
        } else {
            self.unregister("user_response").await;
            self.unregister("applet").await;
        }
    }

    /// A TUI that renders `ask_user` dialogs opts in through Subscribe. Like
    /// the Desktop tools, keep it out of the base map so headless sessions
    /// never advertise a question nobody can answer.
    pub(crate) async fn set_ask_user_enabled(&self, enabled: bool) {
        if enabled {
            self.register("ask_user".into(), Arc::new(ask_user::AskUserTool))
                .await;
        } else {
            self.unregister("ask_user").await;
        }
    }

    /// Enable test mode for memory tools (isolated storage)
    /// Called when session is marked as debug
    pub async fn enable_memory_test_mode(&self) {
        let mut tools = self.tools.write().await;

        // Replace memory tool with test version
        tools.insert(
            "memory".to_string(),
            Arc::new(memory::MemoryTool::new_test()) as Arc<dyn Tool>,
        );

        crate::logging::info("Memory test mode enabled - using isolated storage");
    }

    /// Register self-dev tools (only for canary/self-dev sessions)
    pub async fn register_selfdev_tools(&self) {
        // Self-dev management tool
        let selfdev_tool = selfdev::SelfDevTool::new();
        self.register(
            "selfdev".to_string(),
            Arc::new(selfdev_tool) as Arc<dyn Tool>,
        )
        .await;

        // Debug socket tool for direct debug socket access
        let debug_socket_tool = debug_socket::DebugSocketTool::new();
        self.register(
            "debug_socket".to_string(),
            Arc::new(debug_socket_tool) as Arc<dyn Tool>,
        )
        .await;
    }

    /// Register ambient-mode tools (only for ambient sessions)
    pub async fn register_ambient_tools(&self) {
        self.register(
            "end_ambient_cycle".to_string(),
            Arc::new(ambient::EndAmbientCycleTool::new()) as Arc<dyn Tool>,
        )
        .await;

        self.register(
            "schedule_ambient".to_string(),
            Arc::new(ambient::ScheduleAmbientTool::new()) as Arc<dyn Tool>,
        )
        .await;

        self.register(
            "request_permission".to_string(),
            Arc::new(ambient::RequestPermissionTool::new()) as Arc<dyn Tool>,
        )
        .await;

        self.register(
            "send_message".to_string(),
            Arc::new(ambient::SendChannelMessageTool::new()) as Arc<dyn Tool>,
        )
        .await;
    }
}
