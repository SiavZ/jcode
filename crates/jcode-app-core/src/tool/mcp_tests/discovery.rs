// Purpose: Check that the unified mcp tool hides alias schemas while matching legacy search and call behavior, ranking, clipping and budget fitting.
// Invariants: Legacy surface and per-alias session policies deny the matching unified actions, and dynamic call arguments stay open in provider schemas and ineligible for OpenAI strict mode.
// Outbound module/file tree:
// crates/jcode-app-core/src/tool/mcp_tests/discovery.rs
// ├── crates/jcode-app-core/src/tool/mcp.rs
// ├── crates/jcode-app-core/src/tool/mcp_search_output.rs
// ├── crates/jcode-app-core/src/tool/mcp_tests.rs
// ├── crates/jcode-app-core/src/tool/policy/session.rs
// ├── crates/jcode-app-core/src/tool/registry_builtins.rs
// ├── crates/jcode-app-core/src/tool/registry_catalog.rs
// ├── crates/jcode-app-core/src/tool/registry_dispatch.rs
// ├── crates/jcode-core/src/util.rs
// ├── crates/jcode-provider-core/src/openai_schema.rs
// ├── crates/jcode-schema-dialect/src/dialect.rs
// ├── crates/jcode-schema-dialect/src/registry.rs
// ├── external: serde_json [test]
// ├── external: std [test]
// └── external: tokio [test]
use super::*;

async fn unified_registry() -> crate::tool::Registry {
    let registry = crate::tool::Registry::empty();
    let manager = Arc::clone(create_test_tool().manager());
    registry
        .register(
            "mcp".into(),
            Arc::new(McpManagementTool::new(manager.clone()).with_registry(registry.clone())),
        )
        .await;
    registry
        .register(
            "mcp_search".into(),
            Arc::new(McpSearchTool::new(manager.clone()).with_registry(registry.clone())),
        )
        .await;
    registry
        .register(
            "mcp_call".into(),
            Arc::new(McpCallTool::new(manager).with_registry(registry.clone())),
        )
        .await;
    registry
}

#[tokio::test]
async fn unified_mcp_hides_alias_schemas_but_preserves_execution() {
    let registry = unified_registry().await;
    let definitions = registry.definitions(None).await;
    assert_eq!(
        definitions
            .iter()
            .map(|d| d.name.as_str())
            .collect::<Vec<_>>(),
        vec!["mcp"]
    );
    let ctx = create_test_context();
    let unified = registry
        .execute("mcp", json!({"action":"search"}), ctx.clone())
        .await
        .unwrap();
    let legacy = registry
        .execute("mcp_search", json!({}), ctx.clone())
        .await
        .unwrap();
    assert_eq!(unified.output, "[]");
    assert_eq!(unified.output, legacy.output);
    assert_eq!(unified.metadata, legacy.metadata);
    for (name, input) in [("mcp", json!({"action":"call"})), ("mcp_call", json!({}))] {
        let error = registry
            .execute(name, input, ctx.clone())
            .await
            .unwrap_err();
        assert!(
            error.to_string().contains("missing field `server`"),
            "{error}"
        );
    }
    let script_defs = registry.definitions_for_session(&ctx.session_id).await;
    assert_eq!(
        script_defs
            .iter()
            .map(|d| d.name.as_str())
            .collect::<Vec<_>>(),
        vec!["mcp"]
    );
}

#[tokio::test]
async fn unified_mcp_respects_legacy_surface_and_management_policies() {
    use std::collections::HashSet;
    let registry = unified_registry().await;
    let mut ctx = create_test_context();
    ctx.session_id = "unified-mcp-action-policy".into();
    let _policy = crate::tool::register_session_tool_policy(
        &ctx.session_id,
        Some(HashSet::from(["mcp_search".into()])),
        HashSet::new(),
    );
    assert_eq!(
        registry
            .definitions(Some(&HashSet::from(["mcp_search".into()])))
            .await
            .len(),
        1
    );
    assert!(
        registry
            .execute("mcp", json!({"action":"search"}), ctx.clone())
            .await
            .is_ok()
    );
    for action in [
        "call",
        "list",
        "connect",
        "disconnect",
        "reload",
        "status",
        "logout",
    ] {
        let error = registry
            .execute("mcp", json!({"action":action}), ctx.clone())
            .await
            .unwrap_err();
        assert!(
            error.to_string().contains("not allowed"),
            "{action}: {error}"
        );
    }
    let _policy = crate::tool::register_session_tool_policy(
        &ctx.session_id,
        Some(HashSet::from(["mcp".into()])),
        HashSet::from(["mcp_call".into()]),
    );
    let error = registry
        .execute(
            "mcp",
            json!({"action":"call", "server":"x", "tool":"y"}),
            ctx.clone(),
        )
        .await
        .unwrap_err();
    assert!(error.to_string().contains("disabled"), "{error}");
    assert!(
        registry
            .execute("mcp", json!({"action":"search"}), ctx.clone())
            .await
            .is_ok()
    );
    let _policy = crate::tool::register_session_tool_policy(
        &ctx.session_id,
        Some(HashSet::from(["mcp__x__y".into()])),
        HashSet::from(["mcp__x__y".into()]),
    );
    let error = registry
        .execute(
            "mcp",
            json!({"action":"call", "server":"x", "tool":"y"}),
            ctx,
        )
        .await
        .unwrap_err();
    assert!(error.to_string().contains("not allowed"), "{error}");
}

#[test]
fn mcp_call_allows_dynamic_argument_keys_in_provider_schemas() {
    let tool = create_test_tool();
    let schema = tool.parameters_schema();
    assert_eq!(
        schema["properties"]["arguments"]["additionalProperties"],
        true
    );

    for spec in [
        &jcode_schema_dialect::registry::OPENROUTER,
        &jcode_schema_dialect::registry::OPENAI,
        &jcode_schema_dialect::registry::ANTHROPIC,
    ] {
        let normalized = jcode_schema_dialect::dialect::apply(&schema, spec);
        let arguments = &normalized["properties"]["arguments"];
        assert_eq!(arguments["type"], "object", "{}", spec.id);
        assert_eq!(arguments["additionalProperties"], true, "{}", spec.id);
        if spec.transforms.require_properties_on_objects {
            // Empty declared properties must not close the dynamic payload (#1214).
            assert_eq!(arguments["properties"], json!({}), "{}", spec.id);
        }
        assert_eq!(normalized["required"], schema["required"], "{}", spec.id);
    }
}

#[test]
fn mcp_call_dynamic_arguments_remain_ineligible_for_openai_strict_mode() {
    let tool = create_test_tool();
    let compatible =
        jcode_provider_core::openai_schema::openai_compatible_schema(&tool.parameters_schema());
    assert!(!jcode_provider_core::openai_schema::schema_supports_strict(
        &compatible
    ));
    assert_eq!(
        compatible["properties"]["arguments"]["additionalProperties"],
        true
    );
}

#[test]
fn search_name_matches_beat_description_matches() {
    let terms = vec!["calendar".to_string()];
    assert_eq!(
        match_rank(
            &terms,
            "mcp__g__calendar_events",
            "g",
            "calendar_events",
            ""
        ),
        Some(MatchRank::Name)
    );
    assert_eq!(
        match_rank(
            &terms,
            "mcp__rho__get_card",
            "rho",
            "get_card",
            "resets on calendar boundaries"
        ),
        Some(MatchRank::Description)
    );
    assert_eq!(match_rank(&terms, "mcp__x__y", "x", "y", "nothing"), None);
    // Every term must match, in any field.
    let terms = vec!["gmail".to_string(), "send".to_string()];
    assert_eq!(
        match_rank(&terms, "mcp__g__gmail_send", "g", "gmail_send", ""),
        Some(MatchRank::Name)
    );
    assert_eq!(
        match_rank(&terms, "mcp__g__gmail_read", "g", "gmail_read", ""),
        None
    );
    // An empty query lists everything.
    assert_eq!(match_rank(&[], "a", "b", "c", ""), Some(MatchRank::Name));
}

#[test]
fn search_descriptions_are_clipped() {
    assert_eq!(clip_description("  short  ", 10), "short");
    let long = "é".repeat(500);
    let clipped = clip_description(&long, 400);
    assert_eq!(clipped.chars().count(), 401);
    assert!(clipped.ends_with('…'));
}

fn search_result(n: usize, description_chars: usize) -> McpSearchResult {
    McpSearchResult {
        name: format!("mcp__s__tool_{n}"),
        server: "s".into(),
        tool: format!("tool_{n}"),
        description: "d".repeat(description_chars),
        input_schema: json!({"type": "object", "properties": {"q": {"type": "string"}}}),
    }
}

#[test]
fn search_results_fit_the_budget_adaptively() {
    // Small results come back whole, long descriptions included.
    let small = vec![search_result(0, 2_000)];
    let (out, detailed) =
        fit_search_results(&small, SEARCH_TOKEN_BUDGET).expect("serializable search results");
    assert_eq!(detailed, 1);
    assert!(out.contains(&"d".repeat(2_000)));

    // Moderately over budget: every match keeps its schema, descriptions shrink.
    let medium: Vec<_> = (0..10).map(|n| search_result(n, 4_000)).collect();
    let (out, detailed) =
        fit_search_results(&medium, SEARCH_TOKEN_BUDGET).expect("serializable search results");
    assert_eq!(detailed, 10);
    assert!(jcode_core::util::estimate_tokens(&out) <= SEARCH_TOKEN_BUDGET);
    assert!(!out.contains("more matches"));

    // Far over budget: leading matches keep detail, the rest are named.
    let large: Vec<_> = (0..400).map(|n| search_result(n, 1_000)).collect();
    let (out, detailed) =
        fit_search_results(&large, SEARCH_TOKEN_BUDGET).expect("serializable search results");
    assert!(detailed > 0 && detailed < 400, "{detailed}");
    assert!(out.contains(&format!("{} more matches", 400 - detailed)));
    assert!(out.contains("mcp__s__tool_399"));
    assert!(jcode_core::util::estimate_tokens(&out) <= SEARCH_TOKEN_BUDGET + 2_000);

    // Opting in returns everything.
    let (_, detailed) =
        fit_search_results(&large, usize::MAX).expect("serializable search results");
    assert_eq!(detailed, 400);
}
