// Purpose: Classify MCP tool names and apply allowlists, denials and restrictive intersections.
// Invariants: Treat the umbrella as covering MCP entries while retaining it in intersections only when both sides allow it.
// Outbound module/file tree:
// crates/jcode-app-core/src/tool/name_policy.rs
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-app-core/src/tool/name_policy.rs
// ├── crates/jcode-app-core/src/tool/mod.rs
// ├── crates/jcode-app-core/src/tool/policy/session.rs
// ├── crates/jcode-app-core/src/tool/registry_catalog.rs
// ├── crates/jcode-app-core/src/tool/registry_mcp_allow_list_tests.rs
// ├── crates/jcode-app-core/src/tool/sdk.rs
// └── crates/jcode-app-core/src/tool/tests_part_01.rs
use std::collections::HashSet;

pub(crate) fn tool_name_is_disabled(disabled: &HashSet<String>, name: &str) -> bool {
    disabled.contains(name) || (disabled.contains("mcp") && is_mcp_tool_name(name))
}

pub(super) fn is_fixed_mcp_tool(name: &str) -> bool {
    matches!(name, "mcp_search" | "mcp_call")
}

fn is_mcp_tool_name(name: &str) -> bool {
    name == "mcp" || name.starts_with("mcp__") || is_fixed_mcp_tool(name)
}

pub(crate) fn tool_name_is_allowed(allowed: &HashSet<String>, name: &str) -> bool {
    allowed.contains(name)
        || (allowed.contains("mcp") && is_mcp_tool_name(name))
        || (name == "mcp" && allowed.iter().any(|tool| is_mcp_tool_name(tool)))
        || (is_fixed_mcp_tool(name) && allowed.iter().any(|tool| tool.starts_with("mcp__")))
}

/// The allowlist that permits only what both lists permit. Entries are
/// compared as written: the broad `mcp` entry survives only when both lists
/// carry it, and otherwise gives way to the other list's specific MCP entries,
/// so the result never allows more than either list.
pub(crate) fn intersect_allowed(a: &HashSet<String>, b: &HashSet<String>) -> HashSet<String> {
    let covers = |list: &HashSet<String>, name: &str| {
        list.contains(name) || (name != "mcp" && list.contains("mcp") && is_mcp_tool_name(name))
    };
    a.iter()
        .filter(|name| covers(b, name))
        .chain(b.iter().filter(|name| covers(a, name)))
        .cloned()
        .collect()
}
