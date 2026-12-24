// Purpose: Exercise picker state, service tiers, refresh failure, stream routing and redaction.
// Invariants: Use synthetic tool results and isolated catalog fixtures, and preserve the last good models on refresh errors.
// Outbound module/file tree:
// crates/jcode-provider-cursor-runtime/src/cursor_tests.rs
// ├── crates/jcode-base/src/env.rs
// ├── crates/jcode-base/src/message.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-env/src/lib.rs
// ├── crates/jcode-message-types/src/lib.rs
// ├── crates/jcode-provider-core/src/lib.rs
// ├── crates/jcode-provider-cursor-runtime/src/agent_transport.rs
// ├── crates/jcode-provider-cursor-runtime/src/catalog.rs
// ├── crates/jcode-provider-cursor-runtime/src/catalog_cache.rs
// ├── crates/jcode-provider-cursor-runtime/src/cursor_tests/execution.rs
// ├── crates/jcode-provider-cursor-runtime/src/cursor_tests/mcp.rs
// ├── crates/jcode-provider-cursor-runtime/src/lib.rs
// ├── crates/jcode-provider-cursor-runtime/src/multiplexer.rs
// ├── crates/jcode-provider-cursor-runtime/src/wire.rs
// ├── external: chrono [test]
// ├── external: reqwest [test]
// ├── external: serde_json [test]
// ├── external: tempfile [test]
// └── external: tokio [test]
use super::*;

mod execution;
mod mcp;

#[test]
fn failed_catalog_refresh_returns_error_and_preserves_models() {
    let _guard = jcode_base::storage::lock_test_env();
    let previous = jcode_env::var_os("CURSOR_API_KEY");
    jcode_base::env::set_var("CURSOR_API_KEY", "synthetic-test-key");
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let result = runtime.block_on(async {
        let mut provider = CursorCliProvider::new();
        provider.client = reqwest::Client::builder()
            .proxy(reqwest::Proxy::all("http://127.0.0.1:1").unwrap())
            .timeout(std::time::Duration::from_millis(500))
            .build()
            .unwrap();
        *provider.fetched_models.write().unwrap() = vec!["cached-cursor-model".into()];
        let result = provider.refresh_model_catalog().await;
        assert!(
            provider
                .available_models_display()
                .contains(&"cached-cursor-model".into())
        );
        result
    });
    match previous {
        Some(value) => jcode_base::env::set_var("CURSOR_API_KEY", value),
        None => jcode_base::env::remove_var("CURSOR_API_KEY"),
    }
    assert!(result.is_err());
}

#[test]
fn routed_prompt_includes_system_and_namespaced_tool_directive() {
    let tools = vec![ToolDefinition {
        name: "read".to_string(),
        description: "Read a file".to_string(),
        input_schema: serde_json::json!({"type": "object"}),
        defer_loading: false,
    }];
    let prompt = agent_transport::routed_prompt("Read notes.txt", "Be precise.", &tools);
    assert!(prompt.contains("Be precise."));
    assert!(prompt.contains("cc_read"));
    assert!(prompt.contains("no built-in tools"));
    assert!(prompt.ends_with("Read notes.txt"));
}

#[test]
fn summary_compaction_stays_disabled_until_prompt_truncation_is_safe() {
    let provider = CursorCliProvider::new();
    assert!(!provider.supports_compaction());
    assert!(!provider.uses_jcode_compaction());
}

#[test]
fn fast_mode_maps_to_the_cursor_fast_param() {
    let provider = CursorCliProvider::new();
    provider.set_model("composer-2.5").unwrap();
    // Composer defaults to Fast on Cursor's API.
    assert_eq!(provider.service_tier().as_deref(), Some("priority"));

    provider.set_service_tier("off").unwrap();
    assert_eq!(provider.service_tier(), None);

    provider.set_model("grok-4.6").unwrap();
    assert_eq!(provider.service_tier(), None);
    provider.set_service_tier("priority").unwrap();
    assert_eq!(provider.service_tier().as_deref(), Some("priority"));
    // The override survives a fork (subagents, swarm workers).
    assert_eq!(provider.fork().service_tier().as_deref(), Some("priority"));

    assert!(provider.set_service_tier("flex").is_err());
    assert_eq!(provider.available_service_tiers(), vec!["priority", "off"]);
}

#[test]
fn available_models_include_composer_models() {
    let provider = CursorCliProvider::new();
    let models = provider.available_models();
    assert!(models.contains(&"composer-2"));
    assert!(models.contains(&"composer-2.5"));
}

#[test]
fn available_models_display_includes_custom_current_model() {
    let provider = CursorCliProvider::new();
    provider.set_model("future-cursor-model").unwrap();

    let models = provider.available_models_display();
    assert!(models.contains(&"future-cursor-model".to_string()));
}

#[test]
fn available_models_display_prefers_fetched_cursor_models() {
    let provider = CursorCliProvider::new();
    *provider.fetched_models.write().unwrap() = vec![
        "claude-4-sonnet-thinking".to_string(),
        "gpt-5.2".to_string(),
    ];

    let models = provider.available_models_display();
    assert_eq!(
        models.first().map(|model| model.as_str()),
        Some("claude-4-sonnet-thinking")
    );
    assert!(models.iter().any(|model| model == "gpt-5.2"));
    assert!(models.iter().any(|model| model == "composer-2.5"));
}

#[test]
fn merge_cursor_models_deduplicates_dynamic_entries() {
    let models = merge_cursor_models(
        &[
            "composer-2".to_string(),
            "claude-4-sonnet-thinking".to_string(),
            "claude-4-sonnet-thinking".to_string(),
        ],
        "claude-4-sonnet-thinking",
    );

    assert_eq!(
        models
            .iter()
            .filter(|model| model.as_str() == "claude-4-sonnet-thinking")
            .count(),
        1
    );
    assert!(models.iter().any(|model| model == "composer-2"));
}

#[test]
fn available_models_display_seeds_from_persisted_catalog() {
    let _guard = jcode_base::storage::lock_test_env();
    let temp = tempfile::TempDir::new().expect("tempdir");
    let prev_home = jcode_env::var_os("JCODE_HOME");
    jcode_base::env::set_var("JCODE_HOME", temp.path());

    let path = CursorCliProvider::persisted_catalog_path().expect("catalog path");
    jcode_base::storage::write_json(
        &path,
        &PersistedCatalog {
            models: vec!["cursor-disk-model".to_string()],
            fetched_at_rfc3339: chrono::Utc::now().to_rfc3339(),
        },
    )
    .expect("write persisted catalog");

    let provider = CursorCliProvider::new();
    assert!(
        provider
            .available_models_display()
            .contains(&"cursor-disk-model".to_string())
    );

    if let Some(prev_home) = prev_home {
        jcode_base::env::set_var("JCODE_HOME", prev_home);
    } else {
        jcode_base::env::remove_var("JCODE_HOME");
    }
}

#[test]
fn set_model_accepts_composer_models() {
    let provider = CursorCliProvider::new();

    provider.set_model("composer-2").unwrap();
    assert_eq!(provider.model(), "composer-2");

    provider.set_model("composer-2.5").unwrap();
    assert_eq!(provider.model(), "composer-2.5");
}

#[test]
fn runtime_cursor_api_key_reads_env() {
    let previous = jcode_env::var_os("CURSOR_API_KEY");
    jcode_base::env::set_var("CURSOR_API_KEY", "cursor-env-test");

    assert_eq!(runtime_cursor_api_key().as_deref(), Some("cursor-env-test"));

    if let Some(previous) = previous {
        jcode_base::env::set_var("CURSOR_API_KEY", previous);
    } else {
        jcode_base::env::remove_var("CURSOR_API_KEY");
    }
}

#[tokio::test]
async fn test_tool_result_multiplexer_concurrent_dispatch() {
    let mux = ToolResultMultiplexer::new();
    let stream1 = "stream-1111-uuid";
    let stream2 = "stream-2222-uuid";
    let (tx1, mut rx1) = mpsc::channel::<NativeToolResult>(4);
    let (tx2, mut rx2) = mpsc::channel::<NativeToolResult>(4);

    let _guard1 = mux.register(stream1, tx1);
    let _guard2 = mux.register(stream2, tx2);

    let res1 = NativeToolResult::success(format!("{}:10:call_a", stream1), "output 1".to_string());
    let res2 = NativeToolResult::success(format!("{}:11:call_b", stream2), "output 2".to_string());

    mux.dispatch(res1.clone()).unwrap();
    mux.dispatch(res2.clone()).unwrap();

    let got1 = tokio::time::timeout(std::time::Duration::from_millis(500), rx1.recv())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(got1.request_id, format!("{}:10:call_a", stream1));
    assert_eq!(got1.result.output.as_deref(), Some("output 1"));

    let got2 = tokio::time::timeout(std::time::Duration::from_millis(500), rx2.recv())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(got2.request_id, format!("{}:11:call_b", stream2));
    assert_eq!(got2.result.output.as_deref(), Some("output 2"));
    assert_eq!(got2.msg_type, "native_tool_result");
    assert!(!got2.is_error);

    drop(_guard1);
    let res1_after = NativeToolResult::success(
        format!("{}:12:call_c", stream1),
        "output 1 after drop".to_string(),
    );
    assert!(mux.dispatch(res1_after).is_err());
    // After dropping _guard1, rx1 channel sender is dropped or removed from routes.
    // Since tx1 was moved into _guard1/routes, rx1 will see channel close (Ok(None)).
    let got1_none = tokio::time::timeout(std::time::Duration::from_millis(100), rx1.recv())
        .await
        .unwrap();
    assert!(got1_none.is_none());
}

#[test]
fn test_thinking_delta_stream_events() {
    let leaf = wire::field_str(1, "pondering the universe");
    let f4 = wire::field_ld(4, &leaf);
    let top = wire::field_ld(1, &f4);
    let thinking = agent_transport::extract_thinking_text(&top);
    assert_eq!(thinking.as_deref(), Some("pondering the universe"));
    let event = jcode_message_types::StreamEvent::ThinkingDelta(thinking.unwrap());
    match event {
        jcode_message_types::StreamEvent::ThinkingDelta(t) => {
            assert_eq!(t, "pondering the universe")
        }
        _ => panic!("Expected ThinkingDelta"),
    }
}

#[test]
fn test_outbound_tool_result_secret_redaction() {
    let raw_secret = "sk-ant-oat01-ABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789";
    let output = format!("access={}", raw_secret);
    let redacted = jcode_base::message::redact_secrets(&output);
    assert!(!redacted.contains(raw_secret));
    assert!(redacted.contains("[REDACTED"));

    let mcp_res_bytes = wire::encode_mcp_success_result(1, "call_1", &redacted, false);
    let hay = String::from_utf8_lossy(&mcp_res_bytes);
    assert!(!hay.contains(raw_secret));
    assert!(hay.contains("[REDACTED"));
}

/// Regression: Cursor's AgentService now sends `McpStateExecArgs` (exec field
/// 36) for the `ccbridge` server before dispatching an MCP call. jcode used to
/// decode it as `Unknown` and never answer, so the turn stalled on heartbeats.
#[test]
fn mcp_state_request_decodes_and_reports_bridge_tools_ready() {
    let mut state_args = wire::field_str(1, wire::JCODE_TOOL_PROVIDER);
    state_args.extend(wire::field_varint(2, 0));
    let mut exec = wire::field_varint(1, 7);
    exec.extend(wire::field_str(15, "exec-state"));
    exec.extend(wire::field_ld(36, &state_args));

    let decoded = wire::decode_exec_server_message(&exec).expect("decode mcp_state");
    let args = match decoded.variant {
        wire::ExecServerMessageVariant::McpState(args) => args,
        other => panic!("expected McpState, got {other:?}"),
    };
    assert_eq!(args.server_identifiers, vec![wire::JCODE_TOOL_PROVIDER]);
    assert!(!args.kick_only);

    let tools = vec![jcode_message_types::ToolDefinition {
        name: "mcp__chrome-devtools__list_pages".to_string(),
        description: "List pages".to_string(),
        input_schema: serde_json::json!({"type": "object", "properties": {}}),
        defer_loading: false,
    }];
    let reply = wire::encode_mcp_state_result(7, "exec-state", &args, &tools)
        .expect("encode mcp_state result");

    // ExecClientMessage: id=1, exec_id=15, mcp_state_exec_result=36
    let fields: Vec<_> = wire::iter_fields(&reply).collect();
    assert!(fields.iter().any(|f| f.field == 1 && f.varint == 7));
    let result = fields
        .iter()
        .find(|f| f.field == 36)
        .expect("mcp_state_exec_result field 36");
    // McpStateExecResult.success(1) -> McpStateSuccess.servers(1) -> McpStateServer
    let success = wire::iter_fields(result.data)
        .find(|f| f.field == 1)
        .expect("success case");
    let server = wire::iter_fields(success.data)
        .find(|f| f.field == 1)
        .expect("one server");
    let server_fields: Vec<_> = wire::iter_fields(server.data).collect();
    let ident = server_fields
        .iter()
        .find(|f| f.field == 2)
        .map(|f| std::str::from_utf8(f.data).unwrap());
    assert_eq!(ident, Some(wire::JCODE_TOOL_PROVIDER));
    let tool_defs: Vec<_> = server_fields.iter().filter(|f| f.field == 5).collect();
    assert_eq!(tool_defs.len(), 1, "bridged tools are listed on the server");
    let tool_name = wire::iter_fields(tool_defs[0].data)
        .find(|f| f.field == 5)
        .map(|f| std::str::from_utf8(f.data).unwrap().to_string());
    assert!(tool_name.unwrap().contains("list_pages"));
}

/// Cursor may precheck tool allowlisting before dispatching (exec fields
/// 41/42/43). An unanswered precheck stalls the turn the same way an
/// unanswered mcp_state did, so each must decode and get a reply.
#[test]
fn allowlist_prechecks_decode_and_reply_on_matching_field() {
    let mut mcp = wire::field_str(1, wire::JCODE_TOOL_PROVIDER);
    mcp.extend(wire::field_str(2, "cc_list_pages"));
    let mut exec = wire::field_varint(1, 9);
    exec.extend(wire::field_ld(42, &mcp));
    match wire::decode_exec_server_message(&exec).unwrap().variant {
        wire::ExecServerMessageVariant::McpAllowlistPrecheck {
            provider_identifier,
        } => {
            assert_eq!(provider_identifier, wire::JCODE_TOOL_PROVIDER)
        }
        other => panic!("expected McpAllowlistPrecheck, got {other:?}"),
    }
    for field in [41u64, 43] {
        let mut exec = wire::field_varint(1, 9);
        exec.extend(wire::field_ld(field, &wire::field_str(1, "x")));
        assert_eq!(
            wire::decode_exec_server_message(&exec).unwrap().variant,
            wire::ExecServerMessageVariant::OtherAllowlistPrecheck(field)
        );
    }

    let reply = wire::encode_allowlist_precheck_result(9, "e", 42, true);
    let result = wire::iter_fields(&reply)
        .find(|f| f.field == 42)
        .expect("mcp_allowlist_precheck_result field 42");
    let allowed = wire::iter_fields(result.data)
        .find(|f| f.field == 1)
        .unwrap();
    assert_eq!(allowed.varint, 1);
}
