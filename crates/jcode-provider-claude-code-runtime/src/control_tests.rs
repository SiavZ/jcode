// Purpose: Check permission decisions, control response envelopes and SDK MCP dispatch.
// Invariants: Require matching request ids and keep unexposed native duplicates unavailable.
// Outbound module/file tree:
// crates/jcode-provider-claude-code-runtime/src/control_tests.rs
// ├── crates/jcode-message-types/src/lib.rs
// ├── crates/jcode-provider-claude-code-runtime/src/control.rs
// ├── crates/jcode-provider-core/src/lib.rs
// └── external: serde_json [test]
use super::*;

fn tool(name: &str) -> ToolDefinition {
    ToolDefinition {
        name: name.into(),
        description: format!("{name} tool"),
        input_schema: json!({"type":"object","properties":{"text":{"type":"string"}}}),
        defer_loading: false,
    }
}

#[test]
fn exposes_only_jcode_specific_tools() {
    let tools = vec![
        tool("bash"),
        tool("Read"),
        tool("memory"),
        tool("todo"),
        tool("swarm"),
    ];
    let names: Vec<&str> = exposed_tools(&tools)
        .iter()
        .map(|t| t.name.as_str())
        .collect();
    assert_eq!(names, vec!["memory", "todo", "swarm"]);
}

#[test]
fn mcp_initialize_echoes_protocol_version() {
    let msg = json!({"method":"initialize","params":{"protocolVersion":"2025-11-25"},"jsonrpc":"2.0","id":0});
    let McpAction::Reply(reply) = handle_mcp_message(&msg, &[]) else {
        panic!("expected reply");
    };
    assert_eq!(reply["id"], 0);
    assert_eq!(reply["result"]["protocolVersion"], "2025-11-25");
    assert_eq!(reply["result"]["serverInfo"]["name"], "jcode");
}

#[test]
fn mcp_notifications_and_tools_list() {
    let note = json!({"jsonrpc":"2.0","method":"notifications/initialized"});
    assert!(
        matches!(handle_mcp_message(&note, &[]), McpAction::Reply(r) if r["result"] == json!({}))
    );
    let list = json!({"method":"tools/list","jsonrpc":"2.0","id":1});
    let McpAction::Reply(reply) = handle_mcp_message(&list, &[tool("bash"), tool("echo")]) else {
        panic!("expected reply");
    };
    let tools = reply["result"]["tools"].as_array().unwrap();
    assert_eq!(tools.len(), 1);
    assert_eq!(tools[0]["name"], "echo");
    assert_eq!(tools[0]["inputSchema"]["type"], "object");
    assert!(tools[0].get("_meta").is_none());

    let routed = ["edit".to_string()];
    let McpAction::Reply(reply) =
        handle_mcp_message_with_file_tools(&list, &[tool("edit"), tool("echo")], &routed)
    else {
        panic!("expected reply");
    };
    let tools = reply["result"]["tools"].as_array().unwrap();
    let meta = |name: &str| {
        tools.iter().find(|t| t["name"] == name).unwrap()["_meta"]["anthropic/alwaysLoad"].clone()
    };
    assert_eq!(meta("edit"), json!(true));
    assert_eq!(meta("echo"), Value::Null);
}

#[test]
fn mcp_tools_call_from_fixture_shape() {
    let call = json!({"method":"tools/call","params":{"name":"echo","arguments":{"text":"MCPOK"},
        "_meta":{"progressToken":2}},"jsonrpc":"2.0","id":2});
    assert_eq!(
        handle_mcp_message(&call, &[tool("echo")]),
        McpAction::CallTool {
            jsonrpc_id: json!(2),
            tool_name: "echo".into(),
            arguments: json!({"text":"MCPOK"}),
        }
    );
    let unknown = json!({"method":"tools/call","params":{"name":"bash"},"id":3});
    assert!(matches!(handle_mcp_message(&unknown, &[tool("bash")]),
        McpAction::Reply(r) if r["result"]["isError"] == true));
    let reply = mcp_tool_result(
        &json!(2),
        &NativeToolResult::success(String::new(), "MCPOK".into()),
    );
    assert_eq!(reply["result"]["content"][0]["text"], "MCPOK");
    assert_eq!(reply["result"]["isError"], false);
}

#[test]
fn unknown_mcp_method_is_jsonrpc_error() {
    let msg = json!({"method":"resources/list","id":4});
    assert!(
        matches!(handle_mcp_message(&msg, &[]), McpAction::Reply(r) if r["error"]["code"] == -32601)
    );
}

#[test]
fn permission_decisions() {
    let input = json!({"file_path":"/tmp/x","content":"y"});
    let d = decide_permission("default", "mcp__jcode__memory", &input);
    assert!(d.allow);
    assert_eq!(d.response["updatedInput"], input);
    assert!(!decide_permission("default", "Write", &input).allow);
    assert!(decide_permission("bypassPermissions", "Bash", &input).allow);
    assert!(decide_permission("acceptEdits", "Edit", &input).allow);
    assert!(!decide_permission("dontAsk", "Write", &input).allow);
    assert!(!decide_permission("plan", "Write", &input).allow);
    let plan = decide_permission("default", "ExitPlanMode", &json!({"plan":"1. do it"}));
    assert!(!plan.allow);
    assert_eq!(plan.captured_plan.as_deref(), Some("1. do it"));
    assert_eq!(plan.response["message"], PLAN_CAPTURED_MESSAGE);
    let ask = decide_permission("bypassPermissions", "AskUserQuestion", &json!({}));
    assert!(!ask.allow);
    assert_eq!(ask.response["behavior"], "deny");
    assert_eq!(ask.response["message"], ASK_USER_DENIED_MESSAGE);
    let tool = |name: &str| ToolDefinition {
        name: name.into(),
        description: String::new(),
        input_schema: json!({}),
        defer_loading: false,
    };
    let tools = [tool("memory"), tool("ask_user")];
    let ask = decide_permission_with_tools("default", "AskUserQuestion", &json!({}), &tools);
    assert!(!ask.allow);
    assert_eq!(ask.response["message"], ASK_USER_REDIRECT_MESSAGE);
    let ask = decide_permission_with_tools("default", "AskUserQuestion", &json!({}), &tools[..1]);
    assert_eq!(ask.response["message"], ASK_USER_DENIED_MESSAGE);
}

#[test]
fn restrictive_native_permissions_fail_closed() {
    for mode in ["default", "invalid", "", "  ", "auto", "dontAsk", "plan"] {
        for tool_name in ["Bash", "Write", "Edit", "Read", "UnknownTool"] {
            assert_eq!(
                decide_permission(mode, tool_name, &json!({})).response["behavior"],
                "deny",
                "{mode:?}: {tool_name}",
            );
        }
    }
}

#[test]
fn accept_edits_does_not_authorize_non_edit_tools() {
    for tool_name in ["Bash", "Read", "Task", "UnknownTool", "write"] {
        assert!(
            !decide_permission("acceptEdits", tool_name, &json!({})).allow,
            "{tool_name}"
        );
    }
}

#[test]
fn accept_edits_preserves_native_edit_input() {
    let input = json!({"file_path":"/tmp/x", "content":"y"});
    for tool_name in ["Write", "Edit", "MultiEdit", "NotebookEdit"] {
        assert_eq!(
            decide_permission(" ACCEPTEDITS ", tool_name, &input).response,
            json!({"behavior":"allow", "updatedInput":input}),
        );
    }
}

#[test]
fn explicit_bypass_preserves_native_tool_input() {
    let input = json!({"command":"echo harmless"});
    assert_eq!(
        decide_permission(" BYPASSPERMISSIONS ", "Bash", &input).response,
        json!({"behavior":"allow", "updatedInput":input}),
    );
}

#[test]
fn restrictive_modes_preserve_jcode_mcp_policy() {
    for mode in [
        "default",
        "invalid",
        "acceptEdits",
        "dontAsk",
        "plan",
        "auto",
    ] {
        assert!(
            decide_permission(mode, "mcp__jcode__memory", &json!({})).allow,
            "{mode}"
        );
    }
}

#[test]
fn simple_answers() {
    assert_eq!(
        simple_control_answer("elicitation"),
        Some(Ok(json!({"action":"decline"})))
    );
    assert_eq!(
        simple_control_answer("request_user_dialog"),
        Some(Ok(json!({"behavior":"cancelled"})))
    );
    assert!(simple_control_answer("can_use_tool").is_none());
    assert!(matches!(simple_control_answer("bogus"), Some(Err(_))));
}

#[test]
fn control_envelopes() {
    let ok = control_success("r1", json!({"a":1}));
    assert_eq!(ok["response"]["subtype"], "success");
    assert_eq!(ok["response"]["request_id"], "r1");
    let err = control_error("r2", "nope");
    assert_eq!(err["response"]["error"], "nope");
    let init = initialize_request(true, "note");
    assert_eq!(init["sdkMcpServers"], json!(["jcode"]));
    assert_eq!(init["appendSystemPrompt"], "note");
    assert!(initialize_request(false, "").get("sdkMcpServers").is_none());
}

/// The refusal names the finished agent's transcript, so that a new agent can
/// have its context. Nothing is named that is not there.
#[test]
fn the_refusal_names_the_finished_agents_transcript() {
    let dir = tempfile::tempdir().unwrap();
    let agent = "a15d26fc3f8113dd0";
    let transcript = dir.path().join(format!("s1/subagents/agent-{agent}.jsonl"));
    let reason = |to: &str| {
        let request = json!({"callback_id": AGENT_HOOK_ID, "input": {
            "tool_name": "SendMessage", "tool_input": {"to": to, "message": "more"},
            "transcript_path": dir.path().join("s1.jsonl"),
        }});
        let answer = hook_answer(&request, |_| Some(false));
        let reason = &answer["hookSpecificOutput"]["permissionDecisionReason"];
        reason.as_str().unwrap().to_owned()
    };
    assert_eq!(reason(agent), FINISHED_AGENT_DENIED_MESSAGE);
    std::fs::create_dir_all(transcript.parent().unwrap()).unwrap();
    std::fs::write(&transcript, "{}").unwrap();
    assert!(reason(agent).contains(transcript.to_str().unwrap()));
    assert_eq!(reason("reviewer"), FINISHED_AGENT_DENIED_MESSAGE);
}

/// Continuing a finished agent runs it in the background, so it is refused; a
/// message to a running one, or to anyone else, is not.
#[test]
fn only_a_message_to_a_finished_agent_is_refused() {
    let agent = "a15d26fc3f8113dd0";
    for (to, running, refused) in [
        (agent, Some(true), false),
        (agent, Some(false), true),
        (agent, None, true),
        ("reviewer", None, false),
        ("reviewer", Some(false), true),
    ] {
        let request = json!({"callback_id": AGENT_HOOK_ID, "input": {
            "tool_name": "SendMessage", "tool_input": {"to": to, "message": "more"},
        }});
        let answer = hook_answer(&request, |_| running);
        let denied = answer["hookSpecificOutput"]["permissionDecision"] == "deny";
        assert_eq!(denied, refused, "{to} {running:?}");
    }
}
