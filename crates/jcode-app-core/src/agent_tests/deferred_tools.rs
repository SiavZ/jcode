// Purpose: Check native and fallback tool surfaces across MCP modes, allowlists and provider switches.
// Invariants: Preserve the eager prefix and keep tools usable when no loader is available.
// Outbound module/file tree:
// crates/jcode-app-core/src/agent_tests/deferred_tools.rs
// ├── crates/jcode-app-core/src/agent.rs
// ├── crates/jcode-app-core/src/agent/construction.rs
// ├── crates/jcode-app-core/src/agent/turn_execution/tool_definitions.rs
// ├── crates/jcode-app-core/src/agent_tests.rs
// ├── crates/jcode-app-core/src/agent_tests/deferred_tools/announcements.rs
// ├── crates/jcode-app-core/src/tool/mod.rs
// ├── crates/jcode-base/src/config.rs
// ├── crates/jcode-base/src/message.rs
// ├── crates/jcode-base/src/provider/mod.rs
// ├── crates/jcode-base/src/storage.rs
// ├── external: anyhow [test]
// ├── external: async_trait [test]
// ├── external: serde_json [test]
// ├── external: std [test]
// ├── external: tokio [test]
// └── external: tokio_stream [test]
// Inbound consuming file tree:
// crates/jcode-app-core/src/agent_tests/deferred_tools.rs
// ├── crates/jcode-app-core/src/agent_tests.rs
// └── crates/jcode-app-core/src/agent_tests/deferred_tools/announcements.rs
use super::*;

struct NativeDeferredToolsProvider;

#[async_trait]
impl Provider for NativeDeferredToolsProvider {
    async fn complete(
        &self,
        _messages: &[Message],
        _tools: &[ToolDefinition],
        _system: &str,
        _resume_session_id: Option<&str>,
    ) -> Result<EventStream> {
        let (_tx, rx) = tokio_mpsc::channel::<Result<StreamEvent>>(1);
        Ok(Box::pin(ReceiverStream::new(rx)))
    }

    fn name(&self) -> &str {
        "claude"
    }

    fn supports_deferred_tools(&self) -> bool {
        true
    }

    fn fork(&self) -> Arc<dyn Provider> {
        Arc::new(Self)
    }
}

async fn native_deferred_agent(mode: crate::config::McpToolsMode) -> Agent {
    let provider: Arc<dyn Provider> = Arc::new(NativeDeferredToolsProvider);
    let registry = Registry::new(provider.clone()).await;
    register_fake_deferred_mcp_surface(&registry).await;
    let mut agent = Agent::new(provider, registry);
    agent.mcp_tools_mode = mode;
    agent
}

fn eager_names(tools: &[ToolDefinition]) -> Vec<String> {
    tools
        .iter()
        .filter(|t| !t.defer_loading)
        .map(|t| t.name.clone())
        .collect()
}

/// With provider-native deferred loading, MCP tools registering after the
/// first turn (async connect, `mcp connect`, reconnect) only extend the
/// deferred set. The eager, cached prefix must be byte-identical and the
/// cache tracker must not be reset.
#[tokio::test]
async fn native_deferred_mcp_late_registration_keeps_eager_prefix() {
    let _guard = crate::storage::lock_test_env();
    for mode in [
        crate::config::McpToolsMode::Auto,
        crate::config::McpToolsMode::Deferred,
    ] {
        let mut agent = native_deferred_agent(mode).await;
        let before = agent.tool_definitions().await;
        assert!(agent.native_deferred_mcp());
        assert!(
            before.iter().any(|t| t.name == "mcp" && !t.defer_loading),
            "mcp stays eager for discovery"
        );
        assert!(
            before
                .iter()
                .all(|t| t.name != "mcp_call" && t.name != "mcp_search"),
            "legacy aliases never expose schemas"
        );

        agent
            .registry
            .register(
                "mcp__late__tool".to_string(),
                Arc::new(FakeMcpTool {
                    name: "late".to_string(),
                }) as Arc<dyn crate::tool::Tool>,
            )
            .await;
        agent.unlock_tools_if_needed("mcp");
        let after = agent.tool_definitions().await;

        assert_eq!(eager_names(&before), eager_names(&after), "mode={mode:?}");
        let serialized = |tools: &[ToolDefinition]| {
            serde_json::to_string(&ToolDefinition::eager(tools)).unwrap()
        };
        assert_eq!(serialized(&before), serialized(&after));
        let late = after
            .iter()
            .find(|t| t.name == "mcp__late__tool")
            .expect("late MCP tool is offered to the provider");
        assert!(late.defer_loading, "late MCP tools are deferred");
        assert!(agent.locked_tools.is_some(), "eager snapshot stays locked");
    }
}

#[tokio::test]
async fn eager_mode_ignores_native_deferred_support() {
    let _guard = crate::storage::lock_test_env();
    let mut agent = native_deferred_agent(crate::config::McpToolsMode::Eager).await;
    agent
        .registry
        .register(
            "mcp__srv__tool".to_string(),
            Arc::new(FakeMcpTool {
                name: "tool".to_string(),
            }) as Arc<dyn crate::tool::Tool>,
        )
        .await;
    let tools = agent.tool_definitions().await;
    assert!(!agent.native_deferred_mcp());
    assert!(tools.iter().all(|t| !t.defer_loading));
    assert!(tools.iter().any(|t| t.name == "mcp__srv__tool"));
}

#[tokio::test]
async fn on_demand_uses_fixed_surface_on_native_provider() {
    let _guard = crate::storage::lock_test_env();
    let mut agent = native_deferred_agent(crate::config::McpToolsMode::OnDemand).await;
    agent
        .registry
        .register(
            "mcp__srv__tool".into(),
            Arc::new(FakeMcpTool {
                name: "tool".into(),
            }),
        )
        .await;
    let tools = agent.tool_definitions().await;
    assert!(tools.iter().any(|t| t.name == "mcp" && !t.defer_loading));
    assert!(!tools.iter().any(|t| t.name.starts_with("mcp__")));
}

#[test]
fn tool_reference_metadata_becomes_reference_blocks() {
    let output = ToolOutput::new("found").with_metadata(serde_json::json!({
        "tool_references": ["mcp__a__x", "mcp__b__y"],
    }));
    let blocks = tool_output_to_content_blocks("call_9".to_string(), output);
    assert!(matches!(blocks[0], ContentBlock::ToolResult { .. }));
    let refs: Vec<(&str, &str)> = blocks
        .iter()
        .filter_map(|b| match b {
            ContentBlock::ToolReference {
                tool_use_id,
                tool_name,
            } => Some((tool_use_id.as_str(), tool_name.as_str())),
            _ => None,
        })
        .collect();
    assert_eq!(refs, vec![("call_9", "mcp__a__x"), ("call_9", "mcp__b__y")]);
}

#[tokio::test]
async fn switching_away_from_native_deferred_restores_mcp_fallback_surface() {
    let _guard = crate::storage::lock_test_env();
    let native = Arc::new(std::sync::atomic::AtomicBool::new(true));
    let provider: Arc<dyn Provider> = Arc::new(SwitchableDeferredProvider(Arc::clone(&native)));
    let registry = Registry::new(provider.clone()).await;
    register_fake_deferred_mcp_surface(&registry).await;
    let mut agent = Agent::new(provider, registry);
    agent.mcp_tools_mode = crate::config::McpToolsMode::Deferred;

    let on_native = agent.tool_definitions().await;
    assert!(
        on_native
            .iter()
            .any(|t| t.name == "mcp" && !t.defer_loading)
    );

    native.store(false, std::sync::atomic::Ordering::SeqCst);
    let fallback = agent.tool_definitions().await;
    assert!(
        fallback.iter().any(|t| t.name == "mcp" && !t.defer_loading),
        "non-native provider must get an eager mcp"
    );
    assert!(fallback.iter().all(|t| !t.defer_loading));

    native.store(true, std::sync::atomic::Ordering::SeqCst);
    let back = agent.tool_definitions().await;
    assert!(back.iter().any(|t| t.name == "mcp" && !t.defer_loading));
}

#[path = "deferred_tools/announcements.rs"]
mod announcements;
/// Rarely used built-ins cost thousands of prompt tokens per request while
/// being called in a few percent of sessions. With native deferred loading
/// they leave the eager prefix and the loader names them.
#[tokio::test]
async fn native_deferral_moves_rare_builtins_behind_the_loader() {
    let _guard = crate::storage::lock_test_env();
    let mut agent = native_deferred_agent(crate::config::McpToolsMode::Auto).await;
    let tools = agent.tool_definitions().await;
    let eager = eager_names(&tools);

    for common in ["bash", "edit", "read", "todo", "websearch"] {
        assert!(
            eager.iter().any(|n| n == common),
            "{common} must stay eager"
        );
    }
    let deferred: Vec<&str> = tools
        .iter()
        .filter(|t| t.defer_loading && !t.name.starts_with("mcp__"))
        .map(|t| t.name.as_str())
        .collect();
    for rare in ["gmail", "calendar", "session_search", "browser", "webfetch"] {
        assert!(deferred.contains(&rare), "{rare} should be deferred");
    }
    let loader = tools
        .iter()
        .find(|t| t.name == "load_tools")
        .expect("loader is offered");
    assert!(!loader.defer_loading);
    for name in &deferred {
        assert!(
            loader.description.contains(name),
            "loader must name {name}: {}",
            loader.description
        );
    }

    // The deferred set must not disturb the locked, cached prefix.
    let again = agent.tool_definitions().await;
    assert_eq!(eager, eager_names(&again));
    assert_eq!(tools.len(), again.len());
}

#[tokio::test]
async fn providers_without_native_deferral_keep_every_builtin_eager() {
    let _guard = crate::storage::lock_test_env();
    let provider: Arc<dyn Provider> = Arc::new(NativeAutoCompactionProvider);
    let registry = Registry::new(provider.clone()).await;
    let mut agent = Agent::new(provider, registry);
    let tools = agent.tool_definitions().await;
    assert!(tools.iter().all(|t| !t.defer_loading));
    assert!(tools.iter().any(|t| t.name == "gmail"));
    assert!(tools.iter().all(|t| t.name != "load_tools"));
}

#[tokio::test]
async fn an_allowlist_without_the_loader_defers_nothing() {
    let _guard = crate::storage::lock_test_env();
    let mut agent = native_deferred_agent(crate::config::McpToolsMode::Auto).await;
    agent.allowed_tools = Some(HashSet::from(["bash".to_string(), "gmail".to_string()]));
    let tools = agent.tool_definitions().await;
    assert_eq!(eager_names(&tools), ["bash", "gmail"]);
}

/// Claude Code style provider: it runs its own tool loop and never offers
/// `mcp_search`/`mcp_call`.
struct InternalToolsProvider;

#[async_trait]
impl Provider for InternalToolsProvider {
    async fn complete(
        &self,
        _messages: &[Message],
        _tools: &[ToolDefinition],
        _system: &str,
        _resume_session_id: Option<&str>,
    ) -> Result<EventStream> {
        let (_tx, rx) = tokio_mpsc::channel::<Result<StreamEvent>>(1);
        Ok(Box::pin(ReceiverStream::new(rx)))
    }

    fn name(&self) -> &str {
        "claude-code"
    }

    fn handles_tools_internally(&self) -> bool {
        true
    }

    fn fork(&self) -> Arc<dyn Provider> {
        Arc::new(Self)
    }
}

#[tokio::test]
async fn late_mcp_reminder_is_not_injected_for_internal_tool_providers() {
    let _guard = crate::storage::lock_test_env();
    let provider: Arc<dyn Provider> = Arc::new(InternalToolsProvider);
    let registry = Registry::new(provider.clone()).await;
    register_fake_deferred_mcp_surface(&registry).await;
    let mut agent = Agent::new(provider, registry);
    agent.mcp_tools_mode = crate::config::McpToolsMode::Auto;
    agent
        .registry
        .register(
            "mcp__late__tool".to_string(),
            Arc::new(FakeMcpTool {
                name: "tool".to_string(),
            }) as Arc<dyn crate::tool::Tool>,
        )
        .await;
    agent.announce_late_mcp_tools().await;
    assert!(
        !transcript_texts(&agent)
            .iter()
            .any(|text| text.contains("mcp_search") || text.contains("mcp_call")),
        "no reminder may name tools the provider does not offer"
    );
}
