// Purpose: Verify native permissions, tool dispatch, account-labelled limits and crash recovery.
// Invariants: Keep the auth gate test selectable and require restrictive behavior for invalid modes.
// Outbound module/file tree:
// crates/jcode-provider-claude-code-runtime/tests/cases/native_cases_1_tests.rs
// ├── crates/jcode-base/src/lib.rs
// ├── crates/jcode-message-types/src/lib.rs
// ├── crates/jcode-provider-claude-code-runtime/src/control.rs
// ├── crates/jcode-provider-claude-code-runtime/src/lib.rs
// ├── crates/jcode-provider-claude-code-runtime/src/provider.rs
// ├── crates/jcode-provider-claude-code-runtime/tests/cases/harness.rs
// ├── crates/jcode-provider-core/src/lib.rs
// ├── external: serde_json [test]
// ├── external: std [test]
// └── external: tokio [test]
//! Purpose: Keep focused regression cases separate from their shared fixtures.
use super::*;

#[tokio::test]
async fn idle_jcode_tool_call_says_the_turn_ended() {
    let fake = Fake::new();
    let provider = fake.provider();
    let events = run_turn(&provider, &[Message::user("idlemcp")], None).await;
    assert_eq!(text(&events), "ended");
    let deadline = std::time::Instant::now() + Duration::from_secs(10);
    let reply = loop {
        let reply = fake
            .inputs()
            .into_iter()
            .find(|row| row["message"]["response"]["response"]["mcp_response"]["id"] == 9);
        if let Some(reply) = reply {
            break reply;
        }
        assert!(std::time::Instant::now() < deadline, "idle call answered");
        tokio::time::sleep(Duration::from_millis(50)).await;
    };
    let result = &reply["message"]["response"]["response"]["mcp_response"]["result"];
    assert_eq!(
        result["content"][0]["text"],
        "The jcode turn that requested this tool has ended."
    );
    provider.shutdown().await;
}

#[tokio::test]
async fn child_gets_the_requesting_clients_lane_env() {
    let fake = Fake::new();
    let provider = fake.provider();
    let lane = vec![
        ("AM_ME".to_string(), "lane-a".to_string()),
        ("YARAN_HOME".to_string(), "/lanes/yaran".to_string()),
    ];
    let messages = [Message::user("text")];
    jcode_base::hooks::with_client_terminal_env(lane, run_turn(&provider, &messages, None)).await;
    let launch = &fake.launches()[0];
    assert_eq!(launch["lane"]["AM_ME"], "lane-a");
    assert_eq!(launch["lane"]["YARAN_HOME"], "/lanes/yaran");
    provider.shutdown().await;
}

#[tokio::test]
async fn spawn_argv_matches_the_sdk_protocol() {
    let fake = Fake::new();
    let provider = fake.provider();
    provider.set_reasoning_effort("high").unwrap();
    run_turn(&provider, &[Message::user("text")], None).await;
    let launch = &fake.launches()[0];
    let argv: Vec<&str> = launch["argv"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_str().unwrap())
        .collect();
    for flag in [
        "--output-format",
        "stream-json",
        "--input-format",
        "--permission-prompt-tool",
        "stdio",
        "--include-partial-messages",
        "--mcp-config",
    ] {
        assert!(argv.contains(&flag), "missing {flag} in {argv:?}");
    }
    assert!(argv.iter().any(|a| a.starts_with("--session-id=")));
    assert!(argv.windows(2).any(|w| w == ["--effort", "high"]));
    assert!(argv.windows(2).any(|w| w == ["--model", "claude-opus-5-5"]));
    assert!(
        launch["config_dir"].is_null(),
        "default instance has no CLAUDE_CONFIG_DIR"
    );
    provider.shutdown().await;
}

#[tokio::test]
async fn builtin_tool_turn_renders_tool_use_and_result() {
    let fake = Fake::new();
    let provider = fake.provider();
    let events = run_turn(&provider, &[Message::user("tool")], None).await;
    let start = events
        .iter()
        .position(|e| matches!(e, StreamEvent::ToolUseStart { name, .. } if name == "Read"));
    let result = events.iter().position(|e| {
        matches!(e, StreamEvent::ToolResult { content, is_error: false, .. } if content.contains("hello"))
    });
    assert!(start.is_some() && result.is_some(), "{events:?}");
    assert!(start < result);
    assert!(text(&events).contains("The file says hello"));
    assert!(
        !events
            .iter()
            .any(|e| matches!(e, StreamEvent::NativeToolCall { .. })),
        "built-in tools never round-trip through jcode"
    );
    provider.shutdown().await;
}

#[tokio::test]
async fn permission_request_is_answered_by_mode() {
    let fake = Fake::new();
    let provider = fake.provider();
    let events = run_turn(&provider, &[Message::user("perm")], None).await;
    assert_eq!(text(&events), "permission:allow");
    provider.shutdown().await;

    let fake = Fake::new();
    let provider = ClaudeCodeProvider::with_settings(ClaudeCodeSettings {
        permission_mode: "dontAsk".into(),
        ..fake.settings()
    });
    let events = run_turn(&provider, &[Message::user("perm")], None).await;
    assert_eq!(text(&events), "permission:deny");
    provider.shutdown().await;
}

#[tokio::test]
async fn instance_permission_arguments_control_native_tool_replies() {
    for args in [
        "--permission-mode=default",
        "--permission-mode plan",
        "--permission-mode=acceptEdits",
        "--permission-mode=dontAsk",
        "--permission-mode=invalid",
        "--permission-mode",
    ] {
        let fake = Fake::new();
        let provider = ClaudeCodeProvider::with_settings(ClaudeCodeSettings {
            instances: vec![ClaudeCodeInstance {
                id: "restricted".into(),
                launch_args: Some(args.into()),
                ..Default::default()
            }],
            ..fake.settings()
        });
        let events = run_turn(&provider, &[Message::user("perm Bash")], None).await;
        assert_eq!(text(&events), "permission:deny", "{args}");
        provider.shutdown().await;
    }
}

#[tokio::test]
async fn approving_client_answers_native_permission_requests() {
    // `None`: the client cannot answer, so the configured bypass decides.
    for (answer, expected) in [
        (Some(false), "permission:deny"),
        (Some(true), "permission:allow"),
        (None, "permission:allow"),
    ] {
        let fake = Fake::new();
        // The configured bypass default must yield to the approving client.
        let provider = fake.provider();
        let asked = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        let seen = asked.clone();
        provider.bind_tool_approval(jcode_provider_core::ToolApprovalBinding {
            planning: false,
            full_access: false,
            approver: Some(std::sync::Arc::new(move |id, name, input: Value| {
                seen.lock()
                    .unwrap()
                    .push((id, name, input["file_path"].clone()));
                Box::pin(async move { answer })
            })),
        });
        let events = run_turn(&provider, &[Message::user("perm Bash")], None).await;
        assert_eq!(text(&events), expected, "{answer:?}");
        assert_eq!(launched_permission_mode(&fake), "default");
        assert_eq!(
            *asked.lock().unwrap(),
            vec![(
                "toolu_w".to_string(),
                "Bash".to_string(),
                json!("/tmp/p.txt")
            )]
        );
        provider.shutdown().await;
    }
}

#[tokio::test]
async fn full_access_tracks_the_host_on_a_reused_session() {
    let fake = Fake::new();
    let provider = fake.provider();
    let mut messages = Vec::new();
    for full_access in [false, true, false] {
        provider.bind_tool_approval(jcode_provider_core::ToolApprovalBinding {
            planning: false,
            full_access,
            approver: Some(std::sync::Arc::new(|_, _, _| {
                Box::pin(async { Some(false) })
            })),
        });
        messages.push(Message::user("perm Bash"));
        let events = run_turn(&provider, &messages, None).await;
        let expected = if full_access {
            "permission:allow"
        } else {
            "permission:deny"
        };
        assert_eq!(text(&events), expected);
        messages.push(Message::assistant_text(expected));
    }
    let modes: Vec<_> = fake
        .launches()
        .iter()
        .map(|launch| {
            let args = launch["argv"].as_array().unwrap();
            args[args.iter().position(|a| a == "--permission-mode").unwrap() + 1].clone()
        })
        .collect();
    assert_eq!(modes, ["default", "bypassPermissions", "default"]);
    provider.shutdown().await;
}

#[tokio::test]
async fn planning_binding_launches_plan_mode_and_denies_edits() {
    let fake = Fake::new();
    let provider = fake.provider();
    provider.bind_tool_approval(jcode_provider_core::ToolApprovalBinding {
        planning: true,
        full_access: true,
        approver: Some(std::sync::Arc::new(|_, _, _| {
            Box::pin(async { Some(true) })
        })),
    });
    let events = run_turn(&provider, &[Message::user("perm Write")], None).await;
    assert_eq!(text(&events), "permission:deny");
    assert_eq!(launched_permission_mode(&fake), "plan");
    provider.shutdown().await;
}

#[tokio::test]
async fn unanswered_approval_keeps_a_restrictive_configured_mode() {
    let fake = Fake::new();
    let provider = ClaudeCodeProvider::with_settings(ClaudeCodeSettings {
        permission_mode: "default".into(),
        ..fake.settings()
    });
    provider.bind_tool_approval(jcode_provider_core::ToolApprovalBinding {
        planning: false,
        full_access: true,
        approver: Some(std::sync::Arc::new(|_, _, _| Box::pin(async { None }))),
    });
    let events = run_turn(&provider, &[Message::user("perm Bash")], None).await;
    assert_eq!(text(&events), "permission:deny");
    provider.shutdown().await;
}

#[tokio::test]
async fn explicit_default_denies_native_permission_requests() {
    for tool_name in ["Bash", "Write", "Edit"] {
        assert_eq!(
            native_permission_behavior("default", tool_name).await,
            "permission:deny",
            "{tool_name}"
        );
    }
}

#[tokio::test]
async fn invalid_permission_mode_denies_native_permission_requests() {
    for tool_name in ["Bash", "Write", "Edit"] {
        assert_eq!(
            native_permission_behavior("invalid", tool_name).await,
            "permission:deny",
            "{tool_name}"
        );
    }
}

#[tokio::test]
async fn accept_edits_denies_bash_permission_request() {
    assert_eq!(
        native_permission_behavior("acceptEdits", "Bash").await,
        "permission:deny"
    );
}

#[tokio::test]
async fn accept_edits_allows_native_edit_permission_requests() {
    for tool_name in ["Write", "Edit", "MultiEdit", "NotebookEdit"] {
        assert_eq!(
            native_permission_behavior("acceptEdits", tool_name).await,
            "permission:allow",
            "{tool_name}"
        );
    }
}

#[tokio::test]
async fn explicit_bypass_allows_bash_permission_request() {
    assert_eq!(
        native_permission_behavior("bypassPermissions", "Bash").await,
        "permission:allow"
    );
}

#[tokio::test]
async fn restrictive_mode_preserves_jcode_mcp_permission_policy() {
    assert_eq!(
        native_permission_behavior("default", "mcp__jcode__echo").await,
        "permission:allow"
    );
}

#[tokio::test]
async fn jcode_tool_is_bridged_over_sdk_mcp() {
    let fake = Fake::new();
    let provider = fake.provider();
    let answer = |name: &str, input: &Value| {
        assert_eq!(name, "echo");
        NativeToolResult::success(
            String::new(),
            format!("echo:{}", input["text"].as_str().unwrap()),
        )
    };
    let events = run_turn(&provider, &[Message::user("mcp echo")], Some(&answer)).await;
    assert!(
        events.iter().any(|e| matches!(
            e,
            // The call carries the CLI's tool_use id, not the control request id.
            StreamEvent::NativeToolCall { request_id, tool_name, input }
                if request_id == "toolu_m" && tool_name == "echo" && input["text"] == "MCPOK"
        )),
        "{events:?}"
    );
    // Rendered under the bare jcode tool name.
    assert!(
        events
            .iter()
            .any(|e| matches!(e, StreamEvent::ToolUseStart { name, .. } if name == "echo"))
    );
    assert!(text(&events).contains("mcp:echo:MCPOK"), "{events:?}");
    provider.shutdown().await;
}

#[tokio::test]
async fn native_duplicate_tools_are_not_exposed() {
    let fake = Fake::new();
    let provider = fake.provider();
    let events = run_turn(&provider, &[Message::user("mcp bash")], None).await;
    // `bash` is not served over MCP, so the call is refused without reaching jcode.
    assert!(
        !events
            .iter()
            .any(|e| matches!(e, StreamEvent::NativeToolCall { .. }))
    );
    assert!(text(&events).contains("Unknown jcode tool"), "{events:?}");
    provider.shutdown().await;
}

#[tokio::test]
async fn rejected_rate_limit_stops_the_turn_with_retry_after() {
    let fake = Fake::new();
    let provider = fake.provider();
    let mut stream = provider
        .complete(&[Message::user("ratelimit")], &tools(), SYSTEM, None)
        .await
        .unwrap();
    let mut events = Vec::new();
    while let Ok(Some(item)) = tokio::time::timeout(Duration::from_secs(20), stream.next()).await {
        events.push(item.unwrap());
    }
    let errs = errors(&events);
    assert_eq!(errs.len(), 1, "{events:?}");
    assert!(errs[0].0.contains("5-hour limit"), "{errs:?}");
    assert!(errs[0].1.unwrap() > 3600);
    let events = run_turn(
        &provider,
        &[Message::user("ratelimit"), Message::user("text")],
        None,
    )
    .await;
    assert_eq!(text(&events), "Hello from fake claude");
    assert_eq!(fake.launches().len(), 1);
    provider.shutdown().await;
}

#[tokio::test]
async fn usage_limit_turn_ends_without_an_interrupt() {
    let fake = Fake::new();
    let provider = fake.provider();
    let events = run_turn(&provider, &[Message::user("limit")], None).await;
    let errs = errors(&events);
    assert_eq!(errs.len(), 1, "{events:?}");
    assert!(errs[0].0.contains("5-hour limit"), "{errs:?}");
    let events = run_turn(
        &provider,
        &[Message::user("limit"), Message::user("text")],
        None,
    )
    .await;
    assert_eq!(text(&events), "Hello from fake claude");
    assert_eq!(fake.launches().len(), 1, "the child stays usable");
    // Counted after the next turn, so the fake has read anything sent before it.
    let interrupts = fake
        .inputs()
        .iter()
        .filter(|row| row["message"]["request"]["subtype"] == "interrupt")
        .count();
    assert_eq!(interrupts, 0, "{:?}", fake.inputs());
    provider.shutdown().await;
}

#[tokio::test]
async fn auth_failure_points_at_the_instance_login() {
    let fake = Fake::new();
    let home = fake.root.join("work-home");
    let provider = ClaudeCodeProvider::with_settings(ClaudeCodeSettings {
        default_instance: "work".into(),
        instances: vec![ClaudeCodeInstance {
            id: "work".into(),
            home: Some(home.display().to_string()),
            ..ClaudeCodeInstance::default()
        }],
        ..fake.settings()
    });
    let events = run_turn(&provider, &[Message::user("authfail")], None).await;
    let errs = errors(&events);
    assert_eq!(errs.len(), 1, "{events:?}");
    assert!(
        errs[0]
            .0
            .contains(&format!("CLAUDE_CONFIG_DIR={}", home.display())),
        "{errs:?}"
    );
    assert!(errs[0].0.contains("auth login"));
    assert_eq!(
        fake.launches()[0]["config_dir"],
        json!(home.display().to_string())
    );
    provider.shutdown().await;
}

/// A spent account must read as that account's limit, not a jcode auth break.
#[tokio::test]
async fn auth_never_again_usage_limit_error_names_the_account() {
    let fake = Fake::new();
    let provider = ClaudeCodeProvider::with_settings(ClaudeCodeSettings {
        default_instance: "claude-hiq".into(),
        instances: vec![ClaudeCodeInstance {
            id: "claude-hiq".into(),
            ..ClaudeCodeInstance::default()
        }],
        ..fake.settings()
    });
    let events = run_turn(&provider, &[Message::user("limit")], None).await;
    let errs = errors(&events);
    assert_eq!(errs.len(), 1, "{events:?}");
    assert!(
        errs[0]
            .0
            .starts_with("Claude Code (claude-hiq) 5-hour limit reached; resets in"),
        "{errs:?}"
    );
    assert!(
        errs[0]
            .0
            .contains("[account-usage-limit resets_at=4102444800]")
    );
    provider.shutdown().await;
}

#[tokio::test]
async fn crash_restarts_with_resume_once() {
    let fake = Fake::new();
    let provider = fake.provider();
    let first = run_turn(&provider, &[Message::user("session")], None).await;
    let session = text(&first);
    assert!(session.starts_with("session:new:"), "{session}");
    let session_id = session.trim_start_matches("session:new:").to_string();

    let events = run_turn(
        &provider,
        &[
            Message::user("session"),
            Message::assistant_text(&session),
            Message::user("crash"),
        ],
        None,
    )
    .await;
    assert_eq!(text(&events), "recovered after crash", "{events:?}");
    let launches = fake.launches();
    assert_eq!(launches.len(), 2);
    let argv = launches[1]["argv"].as_array().unwrap();
    assert!(
        argv.iter()
            .any(|a| a.as_str() == Some(&format!("--resume={session_id}"))),
        "{argv:?}"
    );
    provider.shutdown().await;
}
