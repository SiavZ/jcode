use super::*;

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
