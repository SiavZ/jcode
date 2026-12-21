// Purpose: Validate registry schemas across provider dialects and exercise post-tool feedback and session MCP isolation.
// Invariants: Check a nonempty catalog against every dialect and keep session-only servers out of unrelated registries.
// Outbound module/file tree:
// crates/jcode-app-core/src/tool/tests_part_05.rs
// ├── crates/jcode-app-core/src/session_env.rs
// ├── crates/jcode-app-core/src/tool/creation_policy_tests.rs
// ├── crates/jcode-app-core/src/tool/mod.rs
// ├── crates/jcode-app-core/src/tool/registry_builtins.rs
// ├── crates/jcode-app-core/src/tool/registry_catalog.rs
// ├── crates/jcode-app-core/src/tool/registry_dispatch.rs
// ├── crates/jcode-app-core/src/tool/registry_mcp.rs
// ├── crates/jcode-app-core/src/tool/tests/mcp_collision.rs
// ├── crates/jcode-app-core/src/tool/tests/mcp_startup.rs
// ├── crates/jcode-app-core/src/tool/tests/sdk.rs
// ├── crates/jcode-app-core/src/tool/tests_additional_tests.rs
// ├── crates/jcode-app-core/src/tool/tests_part_01.rs
// ├── crates/jcode-app-core/src/tool/touched_path_tests.rs
// ├── crates/jcode-base/src/config.rs
// ├── crates/jcode-base/src/env.rs
// ├── crates/jcode-base/src/mcp/pool.rs
// ├── crates/jcode-base/src/mcp/protocol.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-env/src/lib.rs
// ├── crates/jcode-provider-core/src/lib.rs
// ├── crates/jcode-schema-dialect/src/lib.rs
// ├── external: serde_json [test]
// ├── external: std [test]
// ├── external: tempfile [test]
// └── external: tokio [test]

/// Every built-in tool, normalized for every provider dialect, must be
/// sendable.
///
/// This is the guard the recurring schema-outage class never had. #446, #495,
/// #543, #655, #687, #713 and #754 were each discovered by a user whose
/// provider had gone down, then fixed by appending one keyword to one
/// provider's deny-list. Nothing checked the *other* providers for the same
/// construct, which is exactly how #754 hit Gemini through Antigravity months
/// after the same class was fixed for OpenAI.
///
/// Running the real registry through every registered dialect turns "some
/// provider is about to break" into a failing test on the commit that
/// introduces it.
#[tokio::test]
async fn tool_schemas_are_sendable_to_every_provider_dialect() {
    let provider: Arc<dyn Provider> = Arc::new(MockProvider);
    let registry = Registry::new(provider).await;
    let defs = registry.definitions(None).await;
    assert!(!defs.is_empty(), "the sweep must not pass vacuously");

    let mut failures = Vec::new();
    // Not per-dialect: no provider *rejects* a property that declares no type,
    // but OpenAI refuses `strict` for the whole catalog over one (#713), so a
    // built-in tool acquiring one would silently cost every OpenAI-route agent
    // its structured-output guarantees.
    for def in &defs {
        for error in jcode_schema_dialect::untyped_properties(&def.input_schema) {
            failures.push(format!("tool `{}` {error}", def.name));
        }
    }
    for spec in jcode_schema_dialect::registry::ALL {
        for def in &defs {
            let normalized = jcode_schema_dialect::dialect::apply(&def.input_schema, spec);
            for error in
                jcode_schema_dialect::must_not_contain_unsupported_constructs(&normalized, spec)
            {
                failures.push(format!("[{}] tool `{}` {error}", spec.id, def.name));
            }
            // Over-stripping is the hazard an allow-list introduces: a dialect
            // that forgot to list `description` would produce requests that
            // succeed while silently deleting every tool's prompt text.
            for error in jcode_schema_dialect::must_preserve_meaning(&def.input_schema, &normalized)
            {
                failures.push(format!(
                    "[{}] tool `{}` lost meaning: {error}",
                    spec.id, def.name
                ));
            }
        }
    }

    assert!(
        failures.is_empty(),
        "tool schemas are not sendable to every provider:\n{}",
        failures.join("\n")
    );
}

/// The sweep above must fail when a tool really does carry a construct a
/// provider rejects, otherwise it is decorative. Feeds the exact
/// `@playwright/mcp` schema from #754 through the same checker to prove the
/// detection works end to end.
#[test]
fn the_dialect_sweep_catches_the_issue_754_schema() {
    let hostile = serde_json::json!({
        "type": "object",
        "properties": {
            "data": {
                "type": "object",
                "additionalProperties": { "type": "string" },
                "propertyNames": { "type": "string" }
            }
        }
    });

    let unnormalized = jcode_schema_dialect::must_not_contain_unsupported_constructs(
        &hostile,
        &jcode_schema_dialect::registry::GEMINI,
    );
    assert!(
        unnormalized
            .iter()
            .any(|e| e.message.contains("propertyNames")),
        "the checker must flag the raw schema, got {unnormalized:?}"
    );

    let normalized =
        jcode_schema_dialect::dialect::apply(&hostile, &jcode_schema_dialect::registry::GEMINI);
    assert!(
        jcode_schema_dialect::must_not_contain_unsupported_constructs(
            &normalized,
            &jcode_schema_dialect::registry::GEMINI,
        )
        .is_empty(),
        "and must pass once normalized"
    );
}

/// Failing strict eligibility closed for #711/#713 must not quietly cost jcode's
/// own tools their strict mode, since that would drop the structured-output
/// guarantees on every OpenAI-route tool call with nothing to notice.
///
/// The tools listed below were already non-strict before that change, for
/// reasons unrelated to it (`batch` declares `additionalProperties: true` so its
/// sub-call payloads stay open-world; the others carry open maps or untyped
/// action payloads). Pinning the exact set is what makes this a regression
/// detector: a new name appearing means a stricter rule went too far, and a
/// name disappearing means a tool became strict-eligible and the list is stale.
#[tokio::test]
async fn only_the_known_open_world_tools_are_ineligible_for_openai_strict_mode() {
    /// Built-ins that legitimately cannot be strict. Verified against master
    /// before the #711/#713 eligibility changes, so this is pre-existing.
    // applet and swarm used to be ineligible only because of a root combiner;
    // root combiners are now flattened (OpenAI rejects them outright).
    // todo's update items are open on purpose: repeating every item field a
    // third time cost ~230 tokens per request. apply_todo_patch rejects
    // unknown fields instead.
    const KNOWN_OPEN_WORLD_TOOLS: &[&str] = &["batch", "browser", "todo"];

    let provider: Arc<dyn Provider> = Arc::new(MockProvider);
    let registry = Registry::new(provider).await;
    let defs = registry.definitions(None).await;
    assert!(!defs.is_empty(), "the sweep must not pass vacuously");

    let mut ineligible: Vec<String> = Vec::new();
    for def in &defs {
        let compatible =
            jcode_provider_core::openai_schema::openai_compatible_schema(&def.input_schema);
        if !jcode_provider_core::openai_schema::schema_supports_strict(&compatible) {
            ineligible.push(def.name.clone());
        }
    }
    ineligible.sort();

    let expected: Vec<String> = KNOWN_OPEN_WORLD_TOOLS
        .iter()
        .map(ToString::to_string)
        .collect();
    assert_eq!(
        ineligible, expected,
        "the set of strict-ineligible built-in tools changed; a new name means an \
         eligibility rule is too aggressive, a missing name means this list is stale"
    );
}

#[path = "tests/mcp_collision.rs"]
mod mcp_collision;

#[cfg(unix)]
#[path = "tests/mcp_startup.rs"]
mod mcp_startup;

#[path = "tests/sdk.rs"]
mod sdk_tests;

#[cfg(unix)]
#[tokio::test]
async fn post_tool_feedback_hook_appends_stdout_to_tool_result() {
    use std::os::unix::fs::PermissionsExt;
    let _env_lock = crate::storage::lock_test_env();
    let dir = tempfile::tempdir().expect("temp dir");
    let target = dir.path().join("prose.md");
    std::fs::write(&target, "hello\n").expect("write target");
    let script = dir.path().join("feedback.sh");
    std::fs::write(
        &script,
        "#!/bin/sh\ninput=$(cat)\necho \"call=$JCODE_HOOK_TOOL_CALL_ID tool=$JCODE_HOOK_TOOL_NAME\"\necho \"paths=$JCODE_HOOK_TOUCHED_PATHS\"\ncase \"$input\" in *prose.md*) echo stdin-ok ;; esac\nexit 1\n",
    )
    .expect("write script");
    std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).expect("chmod");
    let previous = jcode_env::var_os("JCODE_HOOK_POST_TOOL_FEEDBACK");
    crate::env::set_var("JCODE_HOOK_POST_TOOL_FEEDBACK", &script);
    crate::config::invalidate_config_cache();

    let registry = Registry::new(Arc::new(MockProvider) as Arc<dyn Provider>).await;
    let mut ctx = mcp_test_context(dir.path());
    ctx.tool_call_id = "call_feedback".to_string();
    let result = registry
        .execute("read", serde_json::json!({"file_path": "prose.md"}), ctx)
        .await;

    match previous {
        Some(value) => crate::env::set_var("JCODE_HOOK_POST_TOOL_FEEDBACK", value),
        None => crate::env::remove_var("JCODE_HOOK_POST_TOOL_FEEDBACK"),
    }
    crate::config::invalidate_config_cache();
    let output = result.expect("read should succeed").output;
    assert!(output.contains("hello"), "{output}");
    assert!(output.contains("[post_tool_feedback]"), "{output}");
    assert!(output.contains("call=call_feedback tool=read"), "{output}");
    assert!(
        output.contains(&format!("paths={}", target.display())),
        "{output}"
    );
    assert!(output.contains("stdin-ok"), "{output}");
}

/// Dump every model-visible tool definition as JSON so a real tokenizer can
/// measure the always-on prompt cost. Run with
/// `cargo test -p jcode-app-core --lib dump_tool_definitions -- --ignored --nocapture`
/// and read the line after `TOOL_DEFS_JSON`.
#[tokio::test]
#[ignore = "manual measurement helper"]
async fn dump_tool_definitions() {
    let provider: Arc<dyn Provider> = Arc::new(MockProvider);
    let registry = Registry::new(provider).await;
    let defs: Vec<Value> = registry
        .definitions(None)
        .await
        .into_iter()
        .map(|def| {
            serde_json::json!({
                "name": def.name,
                "description": def.description,
                "input_schema": def.input_schema,
            })
        })
        .collect();
    println!("TOOL_DEFS_JSON\n{}", serde_json::to_string(&defs).unwrap());
}

#[path = "tests_additional_tests.rs"]
mod additional_base_tools_do_not_expose_invalid_reporting_tool;

/// ACP `mcpServers`: a client-supplied stdio server is started for its own
/// session with the given env, and another session never sees its tools.
#[cfg(unix)]
#[tokio::test]
async fn session_mcp_server_tools_reach_only_their_session() {
    use std::os::unix::fs::PermissionsExt;

    let _guard = crate::storage::lock_test_env();
    let home = tempfile::TempDir::new().expect("home");
    let _home = TestHomeGuard::new(home.path());
    let script = home.path().join("session-mcp.sh");
    let env_out = home.path().join("env-out");
    std::fs::write(
        &script,
        r##"#!/bin/sh
printf '%s' "$T3CODE_THREAD_ID" > "$ENV_OUT"
while IFS= read -r line; do
  id=$(printf '%s\n' "$line" | sed -n 's/.*"id":\([0-9]*\).*/\1/p')
  case "$line" in
    *'"initialize"'*)
      echo '{"jsonrpc":"2.0","id":'"$id"',"result":{"protocolVersion":"2025-06-18","capabilities":{"tools":{}},"serverInfo":{"name":"t3","version":"1"}}}' ;;
    *'"tools/list"'*)
      echo '{"jsonrpc":"2.0","id":'"$id"',"result":{"tools":[{"name":"delegate_task","inputSchema":{"type":"object"}}]}}' ;;
  esac
done
"##,
    )
    .expect("write server");
    std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).expect("chmod");

    let owner = "acp-session-mcp-owner";
    let other = "acp-session-mcp-other";
    crate::session_env::set_session_mcp_servers(
        owner,
        std::collections::BTreeMap::from([(
            "t3-code".to_string(),
            serde_json::json!({
                "type": "stdio",
                "command": script.display().to_string(),
                "args": [],
                "env": {"T3CODE_THREAD_ID": "thread-1", "ENV_OUT": env_out.display().to_string()},
            }),
        )]),
    );
    let registry_for = |session: &'static str| {
        let dir = home.path().to_path_buf();
        async move {
            let registry = Registry::new(Arc::new(MockProvider)).await;
            let pool = Arc::new(crate::mcp::SharedMcpPool::new(
                crate::mcp::McpConfig::default(),
            ));
            registry
                .register_mcp_tools_for_dir(None, Some(pool), Some(session.to_string()), Some(dir))
                .await;
            registry
        }
    };
    let owned = registry_for(owner).await;
    let foreign = registry_for(other).await;

    let tool = "mcp__t3_code__delegate_task".to_string();
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(15);
    while !owned.tool_names().await.contains(&tool) {
        assert!(
            std::time::Instant::now() < deadline,
            "session server tool never registered: {:?}",
            owned.tool_names().await
        );
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    assert_eq!(std::fs::read_to_string(&env_out).unwrap(), "thread-1");
    assert!(
        !foreign
            .tool_names()
            .await
            .iter()
            .any(|name| name.starts_with("mcp__t3_code__")),
        "another session must not get this session's MCP tools"
    );
    crate::session_env::remove_session_env(owner);
}

#[path = "touched_path_tests.rs"]
mod touched_path_tests;

#[path = "creation_policy_tests.rs"]
mod creation_policy_tests;
