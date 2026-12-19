// Purpose: Exercise output acceptance, ambient visibility, near-miss suggestions and Gemini tool schemas.
// Invariants: Check exhaustion independently of consent and require suggestions to come from available tools.
// Outbound module/file tree:
// crates/jcode-app-core/src/tool/tests_part_03.rs
// ├── crates/jcode-app-core/src/tool/large_output.rs
// ├── crates/jcode-app-core/src/tool/mod.rs
// ├── crates/jcode-app-core/src/tool/name_suggestions.rs
// ├── crates/jcode-app-core/src/tool/registry_builtins.rs
// ├── crates/jcode-app-core/src/tool/registry_catalog.rs
// ├── crates/jcode-app-core/src/tool/registry_dispatch.rs
// ├── crates/jcode-app-core/src/tool/registry_output.rs
// ├── crates/jcode-app-core/src/tool/tests_part_01.rs
// ├── crates/jcode-base/src/compaction.rs
// ├── crates/jcode-base/src/provider/gemini.rs
// ├── crates/jcode-base/src/skill.rs
// ├── external: serde_json [test]
// ├── external: std [test]
// └── external: tokio [test]

#[tokio::test]
async fn test_context_guard_small_output_passes_through() {
    let compaction = Arc::new(RwLock::new(CompactionManager::new().with_budget(200_000)));
    let registry = Registry {
        mcp_policy: Arc::default(),
        plugin_mcp_refresh: Arc::default(),
        tools: Arc::new(RwLock::new(HashMap::new())),
        skills: Arc::new(RwLock::new(crate::skill::SkillRegistry::default())),
        compaction,
    };

    let output = ToolOutput::new("small output");
    let result = registry.guard_context_overflow("test", output, false).await;
    assert_eq!(result.output, "small output");
}

#[tokio::test]
async fn test_context_guard_withholds_huge_single_output_by_default() {
    let compaction = Arc::new(RwLock::new(CompactionManager::new().with_budget(1000)));
    let registry = Registry {
        mcp_policy: Arc::default(),
        plugin_mcp_refresh: Arc::default(),
        tools: Arc::new(RwLock::new(HashMap::new())),
        skills: Arc::new(RwLock::new(crate::skill::SkillRegistry::default())),
        compaction,
    };

    // 30% of 1000 = 300 tokens = 1200 chars max for a single output
    // Create output that's way larger
    let big_output = "x".repeat(8000); // 2000 tokens, well over 30% of 1000
    let output = ToolOutput::new(big_output.clone());
    let result = registry.guard_context_overflow("test", output, false).await;

    // The whole point of the refusal: none of the payload is spent.
    assert!(
        !result.output.contains(&"x".repeat(100)),
        "withheld output must not leak the payload"
    );
    assert!(
        result.output.contains("OUTPUT WITHHELD"),
        "should say the output was withheld, got: {}",
        result.output
    );
    assert!(
        result.output.contains("accept_large_output"),
        "should name the opt-in flag so the caller can retry"
    );
    // A refusal that costs as much as the payload would defeat itself.
    assert!(
        result.output.len() < 1200,
        "refusal should be cheap, was {} chars",
        result.output.len()
    );
}

#[tokio::test]
async fn test_context_guard_returns_truncated_output_when_caller_accepts() {
    let compaction = Arc::new(RwLock::new(CompactionManager::new().with_budget(1000)));
    let registry = Registry {
        mcp_policy: Arc::default(),
        plugin_mcp_refresh: Arc::default(),
        tools: Arc::new(RwLock::new(HashMap::new())),
        skills: Arc::new(RwLock::new(crate::skill::SkillRegistry::default())),
        compaction,
    };

    let big_output = "x".repeat(8000);
    let output = ToolOutput::new(big_output.clone());
    let result = registry.guard_context_overflow("test", output, true).await;

    assert!(
        result.output.len() < big_output.len(),
        "opt-in still truncates to what the budget allows"
    );
    assert!(
        result.output.contains("TRUNCATED"),
        "should say the output was truncated, got: {}",
        result.output
    );
    assert!(
        result.output.starts_with(&"x".repeat(200)),
        "opt-in must actually return the payload prefix"
    );
}

#[tokio::test]
async fn test_context_guard_reports_the_real_cost_and_affordable_size() {
    // 200k budget, 40k already used. A 90k-token result is over the 30%
    // single-output ceiling (60k), so it is withheld. The quoted numbers must
    // match the actual arithmetic, since the caller decides based on them.
    let compaction = Arc::new(RwLock::new(CompactionManager::new().with_budget(200_000)));
    {
        let mut mgr = compaction.write().await;
        mgr.update_observed_input_tokens(40_000);
    }
    let registry = Registry {
        mcp_policy: Arc::default(),
        plugin_mcp_refresh: Arc::default(),
        tools: Arc::new(RwLock::new(HashMap::new())),
        skills: Arc::new(RwLock::new(crate::skill::SkillRegistry::default())),
        compaction,
    };

    let output = ToolOutput::new("x".repeat(360_000)); // ~90k tokens
    let result = registry.guard_context_overflow("test", output, false).await;

    assert!(result.output.contains("OUTPUT WITHHELD"));
    assert!(
        result.output.contains("90k tokens"),
        "should quote the real output size, got: {}",
        result.output
    );
    assert!(
        result.output.contains("45%"),
        "should quote the share of budget (90k of 200k), got: {}",
        result.output
    );
    assert!(
        result.output.contains("200k context budget"),
        "should quote the budget, got: {}",
        result.output
    );
    assert!(
        result.output.contains("40k is already used"),
        "should quote context already spent, got: {}",
        result.output
    );
    assert!(
        result.output.contains("50k"),
        "should quote the affordable size, now bounded by the absolute \
         single-output ceiling rather than 30% of the budget, got: {}",
        result.output
    );
}

#[tokio::test]
async fn test_context_guard_truncates_when_context_nearly_full() {
    let compaction = Arc::new(RwLock::new(CompactionManager::new().with_budget(10_000)));
    {
        let mut mgr = compaction.write().await;
        mgr.update_observed_input_tokens(9500); // 95% full
    }
    let registry = Registry {
        mcp_policy: Arc::default(),
        plugin_mcp_refresh: Arc::default(),
        tools: Arc::new(RwLock::new(HashMap::new())),
        skills: Arc::new(RwLock::new(crate::skill::SkillRegistry::default())),
        compaction,
    };

    // Even a modest output should get truncated when context is 95% full
    let output = ToolOutput::new("x".repeat(4000)); // 1000 tokens
    let result = registry.guard_context_overflow("test", output, false).await;
    assert!(
        result.output.contains("WITHHELD") || result.output.contains("CONTEXT LIMIT"),
        "Should warn about context limits when nearly full"
    );
}

#[tokio::test]
async fn test_context_guard_still_refuses_when_context_is_exhausted() {
    // With almost no room left there is nothing to spend, so accepting the cost
    // cannot buy anything. The opt-in must not become a way to blow past the
    // window entirely.
    let compaction = Arc::new(RwLock::new(CompactionManager::new().with_budget(10_000)));
    {
        let mut mgr = compaction.write().await;
        mgr.update_observed_input_tokens(9_990);
    }
    let registry = Registry {
        mcp_policy: Arc::default(),
        plugin_mcp_refresh: Arc::default(),
        tools: Arc::new(RwLock::new(HashMap::new())),
        skills: Arc::new(RwLock::new(crate::skill::SkillRegistry::default())),
        compaction,
    };

    let payload = "x".repeat(400_000);
    let result = registry
        .guard_context_overflow("test", ToolOutput::new(payload.clone()), true)
        .await;
    assert!(
        result.output.len() < 2_000,
        "exhausted context must not return the payload, got {} chars",
        result.output.len()
    );
    assert!(
        result.output.contains("CONTEXT LIMIT REACHED"),
        "should report the hard limit, got: {}",
        result.output
    );
}

#[tokio::test]
async fn test_context_guard_zero_budget_passes_through() {
    let compaction = Arc::new(RwLock::new(CompactionManager::new().with_budget(0)));
    let registry = Registry {
        mcp_policy: Arc::default(),
        plugin_mcp_refresh: Arc::default(),
        tools: Arc::new(RwLock::new(HashMap::new())),
        skills: Arc::new(RwLock::new(crate::skill::SkillRegistry::default())),
        compaction,
    };

    let output = ToolOutput::new("x".repeat(100_000));
    let result = registry.guard_context_overflow("test", output, false).await;
    assert_eq!(
        result.output.len(),
        100_000,
        "Zero budget should pass through"
    );
}

#[test]
fn test_accepts_large_output_requires_an_unambiguous_yes() {
    use super::accepts_large_output;

    assert!(accepts_large_output(
        &serde_json::json!({ "accept_large_output": true })
    ));
    // Models routinely stringify booleans, so accept the string spelling too.
    assert!(accepts_large_output(
        &serde_json::json!({ "accept_large_output": "true" })
    ));
    assert!(accepts_large_output(
        &serde_json::json!({ "accept_large_output": "TRUE" })
    ));

    // Everything else means no. Spending the rest of the window should never
    // happen because of a truthy-looking value.
    for input in [
        serde_json::json!({}),
        serde_json::json!({ "accept_large_output": false }),
        serde_json::json!({ "accept_large_output": "false" }),
        serde_json::json!({ "accept_large_output": 1 }),
        serde_json::json!({ "accept_large_output": "yes" }),
        serde_json::json!({ "accept_large_output": serde_json::Value::Null }),
        serde_json::json!({ "query": "accept_large_output" }),
    ] {
        assert!(
            !accepts_large_output(&input),
            "should not opt in for {input}"
        );
    }
}

#[tokio::test]
async fn test_request_permission_is_ambient_only() {
    let provider: Arc<dyn Provider> = Arc::new(MockProvider);
    let registry = Registry::new(provider).await;

    let defs = registry.definitions(None).await;
    assert!(
        !defs.iter().any(|d| d.name == "request_permission"),
        "request_permission should not be available in normal sessions"
    );

    registry.register_ambient_tools().await;
    let defs_after = registry.definitions(None).await;
    assert!(
        defs_after.iter().any(|d| d.name == "request_permission"),
        "request_permission should be available after ambient tool registration"
    );
}

#[test]
fn closest_tool_names_suggests_near_misses() {
    let available = ["todo", "end_ambient_cycle", "bash", "read", "write", "edit"];
    // Exact-ish prefix/typo cases the ambient agent hit (#104).
    let s = Registry::closest_tool_names("todos", &available);
    assert_eq!(s.first().map(String::as_str), Some("todo"));

    let s = Registry::closest_tool_names("end_ambient_cyle", &available);
    assert!(s.iter().any(|n| n == "end_ambient_cycle"), "got {s:?}");

    // Case-insensitive containment.
    let s = Registry::closest_tool_names("Bash", &available);
    assert_eq!(s.first().map(String::as_str), Some("bash"));

    // A wildly unrelated name should yield no confident suggestion.
    let s = Registry::closest_tool_names("xyzzy_quux", &available);
    assert!(s.is_empty(), "got {s:?}");
}

#[tokio::test]
async fn unknown_tool_error_lists_available_tools_and_suggestions() {
    let provider: Arc<dyn Provider> = Arc::new(MockProvider);
    let registry = Registry::new(provider).await;
    registry.register_ambient_tools().await;

    let ctx = ToolContext {
        session_id: "test-unknown-tool".to_string(),
        message_id: "test".to_string(),
        tool_call_id: "test".to_string(),
        working_dir: None,
        stdin_request_tx: None,
        graceful_shutdown_signal: None,
        execution_mode: ToolExecutionMode::Direct,
    };
    let err = registry
        .execute("ToolSearch", serde_json::json!({}), ctx)
        .await
        .expect_err("ToolSearch is not a real tool");
    let msg = err.to_string();
    assert!(msg.contains("Unknown tool: ToolSearch"), "got: {msg}");
    assert!(
        msg.contains("Available tools:"),
        "error must list available tools so the model can recover (#104): {msg}"
    );
    assert!(
        msg.contains("end_ambient_cycle"),
        "available list should include registered ambient tools: {msg}"
    );
}

#[tokio::test]
async fn gemini_build_tools_from_registry_definitions_omits_const_keywords() {
    // Moved from jcode-base/src/provider/gemini_tests.rs: this is the one test
    // that needs the upper-layer tool::Registry, so it lives here instead of
    // forcing a base -> app-core dev-dependency cycle.
    fn schema_contains_key(schema: &serde_json::Value, key: &str) -> bool {
        match schema {
            serde_json::Value::Object(map) => {
                map.contains_key(key) || map.values().any(|value| schema_contains_key(value, key))
            }
            serde_json::Value::Array(items) => {
                items.iter().any(|value| schema_contains_key(value, key))
            }
            _ => false,
        }
    }

    let provider: Arc<dyn Provider> = Arc::new(MockProvider);
    let registry = Registry::new(provider).await;
    let defs = registry.definitions(None).await;

    let built = crate::provider::gemini::build_tools(&defs).expect("gemini tools");
    let parameters = &built[0].function_declarations;

    assert!(!schema_contains_key(
        &serde_json::json!(parameters),
        "const"
    ));

    // Gemini rejects the whole generateContent request when any `required` entry
    // names a property the same object does not declare, which made every
    // tool-enabled Gemini call fail (issue #655). Assert on the *converted*
    // declarations: the pre-conversion sweep in
    // `test_tool_definitions_do_not_expose_invalid_array_schemas` cannot prove
    // the adapter output is clean, and the adapter is what Gemini actually sees.
    let mut dangling = Vec::new();
    for declaration in parameters {
        collect_dangling_required(
            &declaration.parameters,
            &format!("tool `{}`", declaration.name),
            &mut dangling,
        );
    }
    assert!(
        dangling.is_empty(),
        "converted Gemini function declarations still require undeclared properties:\n{}",
        dangling.join("\n")
    );
}

/// Collect `required` entries that name a property absent from the same
/// object's `properties` map. Objects without a local `properties` map are
/// exempt, matching what Gemini validates.
fn collect_dangling_required(schema: &Value, path: &str, errors: &mut Vec<String>) {
    match schema {
        Value::Object(map) => {
            if let (Some(Value::Array(required)), Some(Value::Object(properties))) =
                (map.get("required"), map.get("properties"))
            {
                for name in required {
                    if let Some(name) = name.as_str()
                        && !properties.contains_key(name)
                    {
                        errors.push(format!("{path}.required: '{name}' is not declared here"));
                    }
                }
            }
            for (key, value) in map {
                collect_dangling_required(value, &format!("{path}.{key}"), errors);
            }
        }
        Value::Array(values) => {
            for (idx, value) in values.iter().enumerate() {
                collect_dangling_required(value, &format!("{path}[{idx}]"), errors);
            }
        }
        _ => {}
    }
}
