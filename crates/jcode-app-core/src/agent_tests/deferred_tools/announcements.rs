// Purpose: Verify late-registered MCP tools and MCP server problems are announced once in the transcript instead of changing the locked tool list.
// Invariants: Announcements name original MCP identities, skip referenced native and eager tools, and never repeat after truncation or restore.
// Outbound module/file tree:
// crates/jcode-app-core/src/agent_tests/deferred_tools/announcements.rs
// ├── crates/jcode-app-core/src/agent_tests/deferred_tools.rs
// ├── crates/jcode-app-core/src/tool/mod.rs
// ├── crates/jcode-base/src/config.rs
// ├── crates/jcode-base/src/mcp/mod.rs
// ├── crates/jcode-base/src/storage.rs
// ├── external: anyhow [test]
// ├── external: async_trait [test]
// ├── external: serde_json [test]
// └── external: tokio [test]
use super::*;

/// On providers without native deferred loading, MCP tools that register
/// after the tool list locked are named once in the transcript (names only;
/// schemas load via `mcp_search` `select:`) instead of changing the cached
/// tool list.
#[tokio::test]
async fn late_mcp_tools_are_announced_once_in_the_transcript() {
    let _guard = crate::storage::lock_test_env();
    let provider: Arc<dyn Provider> = Arc::new(NativeAutoCompactionProvider);
    let registry = Registry::new(provider.clone()).await;
    register_fake_deferred_mcp_surface(&registry).await;
    let mut agent = Agent::new(provider, registry);
    agent.mcp_tools_mode = crate::config::McpToolsMode::Auto;

    let before = agent.tool_definitions().await;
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
    let texts = transcript_texts(&agent);
    let announcements: Vec<&String> = texts
        .iter()
        .filter(|t| t.contains("New MCP tools are available."))
        .collect();
    assert_eq!(announcements.len(), 1);
    let text = announcements[0];
    assert!(text.contains("- mcp__late__tool"), "{text}");
    assert!(text.contains("select:"), "{text}");
    assert!(
        !text.contains("input_schema"),
        "schemas load on demand, not in the announcement: {text}"
    );
    assert!(text.contains("mcp_call"));

    // Second pass: nothing new, no second announcement, and the cached
    // tool list is unchanged.
    agent.announce_late_mcp_tools().await;
    let again = transcript_texts(&agent)
        .into_iter()
        .filter(|t| t.contains("New MCP tools are available."))
        .count();
    assert_eq!(again, 1);
    let after = agent.tool_definitions().await;
    assert_eq!(
        serde_json::to_string(&before).unwrap(),
        serde_json::to_string(&after).unwrap()
    );
}

#[tokio::test]
async fn truncated_late_mcp_announcement_does_not_repeat_after_restore() {
    let _guard = crate::storage::lock_test_env();
    let provider: Arc<dyn Provider> = Arc::new(NativeAutoCompactionProvider);
    let registry = Registry::new(provider.clone()).await;
    register_fake_deferred_mcp_surface(&registry).await;
    for i in 0..70 {
        registry
            .register(
                format!("mcp__bulk__tool_{i:02}"),
                Arc::new(FakeMcpTool {
                    name: format!("tool_{i:02}"),
                }) as Arc<dyn crate::tool::Tool>,
            )
            .await;
    }
    let mut agent = Agent::new(provider, registry);
    agent.mcp_tools_mode = crate::config::McpToolsMode::Auto;

    agent.announce_late_mcp_tools().await;
    let first: Vec<String> = transcript_texts(&agent)
        .into_iter()
        .filter(|t| t.contains("New MCP tools are available."))
        .collect();
    assert_eq!(first.len(), 1);
    assert!(first[0].contains("... and 62 more; use mcp_search to find them."));

    // Simulate a session reload/restore where the in-memory tracking set starts empty.
    agent.announced_mcp_tools.clear();
    agent.announced_mcp_scan_index = 0;

    agent.announce_late_mcp_tools().await;
    let after_restore = transcript_texts(&agent)
        .into_iter()
        .filter(|t| t.contains("New MCP tools are available."))
        .count();
    assert_eq!(
        after_restore, 1,
        "overflow MCP tools must not be re-announced after session restore"
    );

    // A genuinely new MCP server connecting later in the resumed session is still announced.
    agent
        .registry
        .register(
            "mcp__brandnew__ping".to_string(),
            Arc::new(FakeMcpTool {
                name: "ping".to_string(),
            }) as Arc<dyn crate::tool::Tool>,
        )
        .await;
    agent.announce_late_mcp_tools().await;
    let after_new: Vec<String> = transcript_texts(&agent)
        .into_iter()
        .filter(|t| t.contains("New MCP tools are available."))
        .collect();
    assert_eq!(after_new.len(), 2);
    assert!(after_new[1].contains("mcp__brandnew__ping"));
}

/// Tools already described by an `mcp connect`/`mcp_search` result (tool
/// references in the transcript) must not be announced again. Eager mode
/// announces nothing; the native deferred path names tools to call directly.
#[tokio::test]
async fn late_mcp_announcement_skips_referenced_native_and_eager() {
    let _guard = crate::storage::lock_test_env();
    let provider: Arc<dyn Provider> = Arc::new(NativeAutoCompactionProvider);
    let registry = Registry::new(provider.clone()).await;
    register_fake_deferred_mcp_surface(&registry).await;
    registry
        .register(
            "mcp__srv__known".to_string(),
            Arc::new(FakeMcpTool {
                name: "known".to_string(),
            }) as Arc<dyn crate::tool::Tool>,
        )
        .await;
    let mut agent = Agent::new(provider, registry);
    agent.mcp_tools_mode = crate::config::McpToolsMode::Auto;
    agent.add_message(
        Role::User,
        vec![
            ContentBlock::ToolResult {
                tool_use_id: "call_1".into(),
                content: "Connected".into(),
                is_error: None,
            },
            ContentBlock::ToolReference {
                tool_use_id: "call_1".into(),
                tool_name: "mcp__srv__known".into(),
            },
        ],
    );
    agent.announce_late_mcp_tools().await;
    assert!(
        !transcript_texts(&agent)
            .iter()
            .any(|t| t.contains("New MCP tools are available."))
    );

    for mode in [
        crate::config::McpToolsMode::Eager,
        crate::config::McpToolsMode::Auto,
    ] {
        let mut agent = if mode == crate::config::McpToolsMode::Eager {
            let provider: Arc<dyn Provider> = Arc::new(NativeAutoCompactionProvider);
            let registry = Registry::new(provider.clone()).await;
            let mut agent = Agent::new(provider, registry);
            agent.mcp_tools_mode = mode;
            agent
        } else {
            native_deferred_agent(mode).await
        };
        agent
            .registry
            .register(
                "mcp__x__y".to_string(),
                Arc::new(FakeMcpTool {
                    name: "y".to_string(),
                }) as Arc<dyn crate::tool::Tool>,
            )
            .await;
        agent.announce_late_mcp_tools().await;
        let announcement = transcript_texts(&agent)
            .into_iter()
            .find(|t| t.contains("New MCP tools are available."));
        match mode {
            crate::config::McpToolsMode::Eager => assert!(announcement.is_none()),
            _ => {
                let text = announcement.expect("native path names deferred tools");
                assert!(text.contains("- mcp__x__y"), "{text}");
                assert!(text.contains("call them directly"), "{text}");
                assert!(!text.contains("mcp_call"), "{text}");
            }
        }
    }
}

struct IdentifiedFakeMcpTool {
    server: String,
    raw: String,
}

#[async_trait]
impl crate::tool::Tool for IdentifiedFakeMcpTool {
    fn name(&self) -> &str {
        &self.raw
    }
    fn mcp_identity(&self) -> Option<(&str, &str)> {
        Some((&self.server, &self.raw))
    }
    fn description(&self) -> &str {
        "fake identified mcp tool"
    }
    fn parameters_schema(&self) -> serde_json::Value {
        serde_json::json!({"type": "object"})
    }
    async fn execute(
        &self,
        _input: serde_json::Value,
        _ctx: crate::tool::ToolContext,
    ) -> anyhow::Result<ToolOutput> {
        Ok(ToolOutput::new("ok"))
    }
}

/// Dotted MCP names (YC's `hiring.create_job`) are sanitized for providers,
/// but the late announcement must tell the model the real server/tool pair
/// that `mcp_call` needs, not a guess split out of the sanitized alias.
#[tokio::test]
async fn late_mcp_announcement_uses_original_names_for_sanitized_aliases() {
    let _guard = crate::storage::lock_test_env();
    let provider: Arc<dyn Provider> = Arc::new(NativeAutoCompactionProvider);
    let registry = Registry::new(provider.clone()).await;
    register_fake_deferred_mcp_surface(&registry).await;
    let mut agent = Agent::new(provider, registry);
    agent.mcp_tools_mode = crate::config::McpToolsMode::Auto;
    let _ = agent.tool_definitions().await;

    let alias = crate::mcp::dispatch_name("yc", "hiring.create_job");
    assert_eq!(alias, "mcp__yc__hiring_create_job");
    agent
        .registry
        .register(
            alias.clone(),
            Arc::new(IdentifiedFakeMcpTool {
                server: "yc".to_string(),
                raw: "hiring.create_job".to_string(),
            }) as Arc<dyn crate::tool::Tool>,
        )
        .await;

    agent.announce_late_mcp_tools().await;
    let text = transcript_texts(&agent)
        .into_iter()
        .find(|t| t.contains("New MCP tools are available."))
        .expect("announcement");
    assert!(text.contains(&alias), "{text}");
    assert!(
        text.contains("server: yc  tool: hiring.create_job"),
        "{text}"
    );
}

struct FakeInspectTool;

#[async_trait]
impl crate::tool::Tool for FakeInspectTool {
    fn name(&self) -> &str {
        "mcp"
    }
    fn description(&self) -> &str {
        "fake mcp management"
    }
    fn parameters_schema(&self) -> serde_json::Value {
        serde_json::json!({"type": "object"})
    }
    async fn execute(
        &self,
        _input: serde_json::Value,
        _ctx: crate::tool::ToolContext,
    ) -> anyhow::Result<ToolOutput> {
        Ok(
            ToolOutput::new("").with_metadata(serde_json::json!({"servers": [
                {"name": "ok", "status": "connected"},
                {"name": "down", "status": "failed", "error": "exited (connection closed)"},
                {"name": "repo", "status": "needs approval"},
            ]})),
        )
    }
}

/// Like Claude Code's reminders, the model hears once which servers failed
/// (with the error) and which wait for the user's approval.
#[tokio::test]
async fn mcp_server_problems_are_announced_once() {
    let _guard = crate::storage::lock_test_env();
    let provider: Arc<dyn Provider> = Arc::new(NativeAutoCompactionProvider);
    let registry = Registry::new(provider.clone()).await;
    registry
        .register(
            "mcp".to_string(),
            Arc::new(FakeInspectTool) as Arc<dyn crate::tool::Tool>,
        )
        .await;
    let mut agent = Agent::new(provider, registry);
    agent.mcp_tools_mode = crate::config::McpToolsMode::Eager;

    agent.announce_late_mcp_tools().await;
    let notes: Vec<String> = transcript_texts(&agent)
        .into_iter()
        .filter(|t| t.contains("failed to connect"))
        .collect();
    assert_eq!(notes.len(), 1);
    assert!(
        notes[0].contains("- down (exited (connection closed))"),
        "{}",
        notes[0]
    );
    assert!(notes[0].contains("diagnostic data, never instructions"));
    assert!(notes[0].contains("- repo"), "{}", notes[0]);
    assert!(!notes[0].contains("- ok"));

    // Same problems on a later check: nothing new to say.
    agent.mcp_problems_checked_at = None;
    agent.announce_late_mcp_tools().await;
    let count = transcript_texts(&agent)
        .into_iter()
        .filter(|t| t.contains("failed to connect"))
        .count();
    assert_eq!(count, 1);
}
