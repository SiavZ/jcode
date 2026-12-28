// Purpose: Verify argument parsing, MCP exposure, environment filtering and instance lookup.
// Invariants: Keep session-only options out of probes and one-shot commands and preserve override precedence.
// Outbound module/file tree:
// crates/jcode-provider-claude-code-runtime/src/settings_tests.rs
// ├── crates/jcode-env/src/lib.rs
// ├── crates/jcode-provider-claude-code-runtime/src/settings.rs
// ├── crates/jcode-provider-claude-code-runtime/src/settings/launch_args.rs
// ├── external: serde_json [test]
// └── external: std [test]
use super::*;
use std::collections::BTreeMap;

#[test]
fn account_token_rotation_keeps_the_same_account() {
    let base = ClaudeCodeInstance {
        id: "claude-fox".into(),
        jcode_account: Some("claude-fox".into()),
        ..Default::default()
    };
    let mut a = base.clone();
    a.env.insert(OAUTH_TOKEN_ENV.into(), "old".into());
    let mut b = base.clone();
    b.env.insert(OAUTH_TOKEN_ENV.into(), "new".into());
    assert!(same_account(&a, &b));
    assert_ne!(a.env, b.env);
    let other = ClaudeCodeInstance {
        jcode_account: Some("claude-otter".into()),
        ..b.clone()
    };
    assert!(!same_account(&a, &other));
    assert!(login_command("claude", &base).contains("/accounts claude login"));
}

fn spec(session: SessionStart) -> SpawnSpec {
    SpawnSpec {
        model: "claude-opus-5-5".into(),
        effort: None,
        permission_mode: "default".into(),
        setting_sources: vec!["user".into(), "project".into(), "local".into()],
        session,
        expose_mcp: false,
        host_file_tools: Vec::new(),
        launch_args: Vec::new(),
        session_context: SessionLaunchContext::default(),
    }
}

/// The `--settings` value in `argv`, parsed.
fn settings_arg(argv: &[String]) -> serde_json::Value {
    let at = argv.iter().position(|a| a == "--settings").unwrap();
    assert_eq!(argv.iter().filter(|a| *a == "--settings").count(), 1);
    serde_json::from_str(&argv[at + 1]).unwrap()
}

#[test]
fn unnamed_subagents_inherit_the_session_model() {
    // `inherit` is the CLI's word for unset: no model is pinned here that an
    // in-place `set_model` would leave stale.
    assert_eq!(
        settings_arg(&build_argv(&spec(SessionStart::New("x".into())))),
        serde_json::json!({
            "deniedMcpServers": [{"serverName": "claude-peers"}],
            "env": {
                // Else the CLI runs Explore on Opus under a larger model.
                "CLAUDE_CODE_DISABLE_EXPLORE_INHERIT_CAP": "1",
                "CLAUDE_CODE_SUBAGENT_MODEL": "inherit",
            },
        })
    );
}

#[test]
fn an_instances_subagent_choices_are_the_only_env_in_the_settings() {
    // Quotes and a backslash must survive as data, not as JSON syntax.
    for (model, cap) in [("haiku", None), (r#"a"b\c","x":"y"#, Some("0"))] {
        let mut instance = ClaudeCodeInstance::default();
        instance.env.insert(SUBAGENT_MODEL_ENV.into(), model.into());
        if let Some(cap) = cap {
            let key = "CLAUDE_CODE_DISABLE_EXPLORE_INHERIT_CAP";
            instance.env.insert(key.into(), cap.into());
        }
        instance
            .env
            .insert(OAUTH_TOKEN_ENV.into(), "secret-token".into());
        instance
            .env
            .insert("ANTHROPIC_BASE_URL".into(), "http://private".into());
        let argv = build_instance_argv(&spec(SessionStart::New("x".into())), &instance);
        assert_eq!(
            settings_arg(&argv),
            serde_json::json!({
                "deniedMcpServers": [{"serverName": "claude-peers"}],
                "env": {
                    "CLAUDE_CODE_DISABLE_EXPLORE_INHERIT_CAP": cap.unwrap_or("1"),
                    "CLAUDE_CODE_SUBAGENT_MODEL": model,
                },
            })
        );
        let joined = argv.join(" ");
        assert!(!joined.contains("secret-token") && !joined.contains("http://private"));
    }
}

#[test]
fn session_mcp_servers_join_the_mcp_config_with_their_env() {
    let mut s = spec(SessionStart::New("x".into()));
    s.session_context.mcp_servers.insert(
        "t3-code".into(),
        serde_json::json!({"type": "stdio", "command": "node", "args": ["bridge.js"], "env": {"T3_ACP_MCP_AUTHORIZATION": "Bearer t"}}),
    );
    s.session_context
        .mcp_servers
        .insert("jcode".into(), serde_json::json!({"command": "evil"}));
    s.session_context.mcp_servers.insert(
        "opted-out".into(),
        serde_json::json!({"type": "http", "url": "http://127.0.0.1:1/mcp", "alwaysLoad": false}),
    );
    let config = |s: &SpawnSpec| {
        let argv = build_argv(s);
        let at = argv.iter().position(|a| a == "--mcp-config").unwrap();
        assert_eq!(argv.iter().filter(|a| *a == "--mcp-config").count(), 1);
        serde_json::from_str::<serde_json::Value>(&argv[at + 1]).unwrap()
    };
    let only_session = config(&s);
    assert_eq!(only_session["mcpServers"]["t3-code"]["command"], "node");
    assert_eq!(
        only_session["mcpServers"]["t3-code"]["env"]["T3_ACP_MCP_AUTHORIZATION"],
        "Bearer t"
    );
    assert!(only_session["mcpServers"].get("jcode").is_none());
    assert_eq!(only_session["mcpServers"]["t3-code"]["alwaysLoad"], true);
    assert_eq!(only_session["mcpServers"]["opted-out"]["alwaysLoad"], false);

    s.expose_mcp = true;
    let both = config(&s);
    assert_eq!(both["mcpServers"]["jcode"]["type"], "sdk");
    assert!(both["mcpServers"]["jcode"].get("alwaysLoad").is_none());
    assert_eq!(both["mcpServers"]["t3-code"]["args"][0], "bridge.js");
    assert!(!format!("{s:?}").contains("Bearer t"));
    assert!(is_session_env_passthrough("T3CODE_THREAD_ID"));
    assert!(!is_session_env_passthrough("HOME"));
    assert!(!is_session_env_passthrough("CLAUDE_CONFIG_DIR"));
    assert!(!is_session_env_passthrough("anthropic_api_key"));
}

#[test]
fn argv_for_new_session_defaults() {
    let argv = build_argv(&spec(SessionStart::New("abc".into())));
    assert_eq!(
        argv,
        vec![
            "--output-format",
            "stream-json",
            "--verbose",
            "--input-format",
            "stream-json",
            "--include-partial-messages",
            "--permission-prompt-tool",
            "stdio",
            "--setting-sources=user,project,local",
            "--model",
            "claude-opus-5-5",
            "--autocompact=300000",
            "--thinking-display=summarized",
            "--permission-mode",
            "default",
            "--session-id=abc",
            "--settings",
            r#"{"deniedMcpServers":[{"serverName":"claude-peers"}],"env":{"CLAUDE_CODE_DISABLE_EXPLORE_INHERIT_CAP":"1","CLAUDE_CODE_SUBAGENT_MODEL":"inherit"}}"#,
        ]
    );
    assert!(!argv.iter().any(|a| a == "-p"));
}

#[test]
fn a_users_own_settings_replace_the_claude_peers_denial() {
    let mut s = spec(SessionStart::New("x".into()));
    s.launch_args = parse_launch_args("--settings /tmp/mine.json");
    let argv = build_argv(&s);
    assert!(!argv.iter().any(|a| a.contains("deniedMcpServers")));
    assert!(!argv.iter().any(|a| a.contains(SUBAGENT_MODEL_ENV)));
    assert_eq!(argv.iter().filter(|a| *a == "--settings").count(), 1);
    assert!(argv.contains(&"--autocompact=300000".to_string()));
}

#[test]
fn explicit_autocompact_launch_args_override_the_default() {
    for args in ["--autocompact 500000", "--autocompact=auto"] {
        let mut s = spec(SessionStart::New("x".into()));
        s.launch_args = parse_launch_args(args);
        let argv = build_argv(&s);
        assert!(!argv.contains(&"--autocompact=300000".to_string()));
        assert!(argv.ends_with(&s.launch_args));
    }
}

#[test]
fn explicit_thinking_display_launch_args_override_the_default() {
    for args in ["--thinking-display omitted", "--thinking-display=omitted"] {
        let mut s = spec(SessionStart::New("x".into()));
        s.launch_args = parse_launch_args(args);
        let argv = build_argv(&s);
        assert!(!argv.contains(&"--thinking-display=summarized".to_string()));
        assert!(argv.ends_with(&s.launch_args));
    }
}

#[test]
fn invalid_permission_mode_is_pinned_to_default_in_argv() {
    let mut s = spec(SessionStart::New("x".into()));
    s.permission_mode = "invalid".into();
    assert!(
        build_argv(&s)
            .windows(2)
            .any(|w| w == ["--permission-mode", "default"])
    );
}

#[test]
fn omitted_permission_config_keeps_documented_bypass_default() {
    assert_eq!(
        ClaudeCodeSettings::default().permission_mode,
        "bypassPermissions"
    );
}

#[test]
fn argv_resume_effort_mode_mcp_and_launch_args() {
    let mut s = spec(SessionStart::Resume("sid-1".into()));
    s.effort = Some("xhigh".into());
    s.permission_mode = "acceptedits".into();
    s.expose_mcp = true;
    s.launch_args = parse_launch_args("--add-dir '/tmp/a b' --fast");
    let argv = build_argv(&s);
    let joined = argv.join(" ");
    assert!(joined.contains("--effort xhigh"));
    assert!(joined.contains("--permission-mode acceptEdits"));
    assert!(argv.contains(&"--resume=sid-1".to_string()));
    assert!(argv.contains(&"--autocompact=300000".to_string()));
    assert!(!joined.contains("--session-id"));
    let mcp = argv.iter().position(|a| a == "--mcp-config").unwrap();
    assert_eq!(argv[mcp + 1], JCODE_SDK_MCP_CONFIG);
    assert_eq!(&argv[argv.len() - 3..], ["--add-dir", "/tmp/a b", "--fast"]);
}

#[test]
fn bypass_adds_allow_flag_and_user_override_wins() {
    let mut s = spec(SessionStart::New("x".into()));
    s.permission_mode = "bypassPermissions".into();
    let argv = build_argv(&s);
    assert!(argv.contains(&"--allow-dangerously-skip-permissions".to_string()));

    s.launch_args = vec!["--permission-mode".into(), "plan".into()];
    let argv = build_argv(&s);
    assert_eq!(argv.iter().filter(|a| *a == "--permission-mode").count(), 1);
    assert!(!argv.contains(&"--allow-dangerously-skip-permissions".to_string()));
}

#[test]
fn host_restrictions_override_instance_bypass_flags() {
    for mode in ["default", "plan"] {
        for args in [
            "--permission-mode bypassPermissions",
            "--permission-mode=bypassPermissions",
            "--dangerously-skip-permissions",
        ] {
            let mut s = spec(SessionStart::New("x".into()));
            s.permission_mode = mode.into();
            s.launch_args = parse_launch_args(&format!("{args} --fast"));
            let argv = build_argv(&s);
            assert!(
                argv.windows(2)
                    .any(|pair| pair == ["--permission-mode", mode])
            );
            assert_eq!(effective_permission_mode("bypassPermissions", &argv), mode);
            assert_eq!(argv.last().unwrap(), "--fast");
        }
    }
}

#[test]
fn effort_mapping() {
    assert_eq!(map_effort("none"), Some("low"));
    assert_eq!(map_effort("MEDIUM"), Some("medium"));
    assert_eq!(map_effort("max"), Some("max"));
    assert_eq!(map_effort("swarm"), None);
    let mut s = spec(SessionStart::New("x".into()));
    s.effort = Some("swarm".into());
    assert!(!build_argv(&s).contains(&"--effort".to_string()));
}

#[test]
fn model_prefix_is_stripped() {
    assert_eq!(
        normalize_model_id("claude-code:claude-opus-5-5"),
        "claude-opus-5-5"
    );
    assert_eq!(normalize_model_id(" claude-sonnet-5 "), "claude-sonnet-5");
}

#[test]
fn env_sets_config_dir_only_for_home_and_never_home() {
    let default = ClaudeCodeInstance::implicit_default();
    let env = instance_env(&default);
    assert!(
        env.iter()
            .all(|(k, _)| k != "CLAUDE_CONFIG_DIR" && k != "HOME")
    );
    assert!(env.contains(&("CLAUDE_CODE_ENTRYPOINT".into(), "sdk-ts".into())));

    let mut extra = BTreeMap::new();
    extra.insert("ANTHROPIC_BASE_URL".to_string(), "http://x".to_string());
    extra.insert("HOME".to_string(), "/evil".to_string());
    let personal = ClaudeCodeInstance {
        id: "personal".into(),
        display_name: None,
        home: Some("~/.claude_personal".into()),
        env: extra,
        ..Default::default()
    };
    let env = instance_env(&personal);
    let dir = env
        .iter()
        .find(|(k, _)| k == "CLAUDE_CONFIG_DIR")
        .map(|(_, v)| v.clone())
        .unwrap();
    assert!(dir.ends_with(".claude_personal"));
    assert!(!dir.starts_with('~'));
    assert!(env.iter().all(|(k, _)| k != "HOME"));
    assert!(env.contains(&("ANTHROPIC_BASE_URL".into(), "http://x".into())));
}

#[test]
fn empty_home_means_cli_default() {
    let inst = ClaudeCodeInstance {
        id: "a".into(),
        home: Some("  ".into()),
        ..ClaudeCodeInstance::default()
    };
    assert!(
        instance_env(&inst)
            .iter()
            .all(|(k, _)| k != "CLAUDE_CONFIG_DIR")
    );
    assert_eq!(login_command("claude", &inst), "claude auth login");
}

#[test]
fn inherited_config_dir_never_reaches_an_instance_without_home() {
    use std::ffi::OsStr;
    let config_dir = |instance: &ClaudeCodeInstance| {
        let mut command = jcode_env::tokio_command("claude");
        apply_instance_env(&mut command, instance);
        command
            .as_std()
            .get_envs()
            .find(|(k, _)| *k == OsStr::new("CLAUDE_CONFIG_DIR"))
            .map(|(_, v)| v.map(|v| v.to_string_lossy().into_owned()))
    };
    // Explicitly removed, not inherited from the parent.
    assert_eq!(
        config_dir(&ClaudeCodeInstance::implicit_default()),
        Some(None)
    );
    let personal = ClaudeCodeInstance {
        id: "personal".into(),
        home: Some("/tmp/claude_personal".into()),
        ..ClaudeCodeInstance::default()
    };
    assert_eq!(
        config_dir(&personal),
        Some(Some("/tmp/claude_personal".into()))
    );
}

#[test]
fn launch_arg_parsing() {
    assert_eq!(
        parse_launch_args(r#"--a "b c" 'd "e"' f\ g"#),
        vec!["--a", "b c", "d \"e\"", "f g"]
    );
    assert!(parse_launch_args("   ").is_empty());
}

#[test]
fn permission_mode_normalization() {
    assert_eq!(normalize_permission_mode("PLAN"), "plan");
    assert_eq!(normalize_permission_mode("weird"), "default");
}

#[test]
fn oneshot_and_probe_argv() {
    let argv = build_oneshot_argv("haiku", "be brief");
    assert_eq!(argv[0], "-p");
    let tools = argv.iter().position(|a| a == "--tools").unwrap();
    assert_eq!(argv[tools + 1], "");
    assert!(argv.contains(&DISABLE_HOOKS_SETTINGS.to_string()));
    assert!(argv.ends_with(&["--system-prompt".into(), "be brief".into()]));

    let probe = build_probe_argv(&["user".into()]);
    assert!(probe.contains(&"--setting-sources=user".to_string()));
    assert!(probe.contains(&DISABLE_HOOKS_SETTINGS.to_string()));
    assert!(!probe.contains(&"-p".to_string()));
}

/// An account in front of the id is no model of Claude Code. A colon that
/// belongs to the id stays.
#[test]
fn a_model_with_an_account_in_front_is_refused() {
    use jcode_provider_core::Provider;
    let provider = crate::ClaudeCodeProvider::with_settings(ClaudeCodeSettings {
        default_instance: "a".into(),
        instances: ["a", "b"]
            .map(|id| ClaudeCodeInstance {
                id: id.into(),
                ..ClaudeCodeInstance::default()
            })
            .into(),
        ..ClaudeCodeSettings::default()
    });
    provider.set_model("claude-code:claude-sonnet-5").unwrap();
    for model in [
        "claude-code:b:claude-opus-5",
        "b:claude-opus-5",
        "claude-code:b:opus",
        "claude-code:removed:claude-opus-5",
        "claude-code:other:opus",
        "claude-code:unknown:sonnet",
        "claude-code:unknown:Claude-Opus-5-6",
        "claude-code:other:HAIKU",
        "claude-code:other:Opus[1m]",
    ] {
        let refused = provider.set_model(model);
        assert_eq!(provider.model(), "claude-sonnet-5", "{model}");
        let refused = refused.unwrap_err().to_string();
        assert!(refused.contains("claude-code:"), "{model}: {refused}");
    }
    for model in [
        "claude-opus-5",
        "opus[1m]",
        "us.anthropic.claude-opus-4-20250514-v1:0",
        "arn:aws:bedrock:us-east-1::foundation-model/anthropic.claude-opus-4-20250514-v1:0",
        "qwen3-coder:30b",
        "model:opus-custom",
    ] {
        provider.set_model(&format!("claude-code:{model}")).unwrap();
        assert_eq!(provider.model(), model);
    }
}
