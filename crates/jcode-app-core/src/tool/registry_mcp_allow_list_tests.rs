// Purpose: Check allow and deny rules for the management name and dynamic server tools.
// Invariants: Match the mcp__ namespace without accepting unrelated prefix collisions.
// Outbound module/file tree:
// crates/jcode-app-core/src/tool/registry_mcp_allow_list_tests.rs
// ├── crates/jcode-app-core/src/tool/name_policy.rs
// └── external: std [test]
use super::{tool_name_is_allowed, tool_name_is_disabled};
use std::collections::HashSet;

#[test]
fn allowing_mcp_also_allows_dynamic_server_tools() {
    let allowed = HashSet::from(["mcp".to_string()]);

    assert!(tool_name_is_allowed(&allowed, "mcp"));
    assert!(tool_name_is_allowed(&allowed, "mcp__filesystem__read_file"));
    assert!(!tool_name_is_allowed(&allowed, "mcpish"));
    assert!(!tool_name_is_allowed(&allowed, "bash"));
}

#[test]
fn disabling_mcp_also_disables_dynamic_server_tools() {
    let disabled = HashSet::from(["mcp".to_string()]);

    assert!(tool_name_is_disabled(&disabled, "mcp"));
    assert!(tool_name_is_disabled(
        &disabled,
        "mcp__filesystem__read_file"
    ));
    assert!(!tool_name_is_disabled(&disabled, "mcpish"));
    assert!(!tool_name_is_disabled(&disabled, "bash"));
}
