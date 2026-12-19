// Purpose: Translate Claude denial entries into canonical worker tools.
// Invariants: Remove the entire specified tool and deduplicate mappings in first-seen order.
// Outbound module/file tree:
// crates/jcode-base/src/agent_def/tool_names.rs
// └── crates/jcode-base/src/agent_profile_tools.rs
// Inbound consuming file tree:
// crates/jcode-base/src/agent_def/tool_names.rs
// └── crates/jcode-base/src/agent_def.rs
//! Mapping from Claude Code tool names to jcode tool names.
//!
//! Agent definition files written for Claude Code list tools such as `Read`,
//! `Bash(git push *)` or `Task`. This maps them onto jcode's tools. A
//! specifier in parentheses removes or grants the whole tool, as Claude's own
//! documentation says for `disallowedTools`. Unknown names map to nothing.

/// Map a denial entry through the existing canonical tool policy. Constraints
/// remove the whole tool; definition allowlists use the stricter allow mapper.
pub fn map_claude_tool(entry: &str) -> Vec<String> {
    crate::agent_profile::map_worker_tool_entries(&[entry.to_owned()], false)
}

/// Map a list of entries, de-duplicated, in first-seen order.
pub fn map_claude_tools<'a>(entries: impl IntoIterator<Item = &'a String>) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for entry in entries {
        for tool in map_claude_tool(entry) {
            if !out.contains(&tool) {
                out.push(tool);
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn claude_names_map_to_jcode_tools() {
        assert_eq!(map_claude_tool("Read"), ["read"]);
        assert_eq!(map_claude_tool("MultiEdit"), ["edit", "apply_patch"]);
        assert_eq!(map_claude_tool("Glob"), ["agentgrep"]);
        assert_eq!(map_claude_tool("WebSearch"), ["websearch"]);
        assert_eq!(map_claude_tool("Task"), ["swarm", "subagent"]);
        assert_eq!(map_claude_tool("TodoWrite"), ["todo"]);
    }

    #[test]
    fn specifier_applies_to_the_whole_tool() {
        assert_eq!(map_claude_tool("Bash(git push *)"), ["bash"]);
    }

    #[test]
    fn jcode_names_pass_through_and_unknown_is_dropped() {
        assert_eq!(map_claude_tool("agentgrep"), ["agentgrep"]);
        assert_eq!(map_claude_tool("shell"), ["bash"]);
        assert!(map_claude_tool("NotebookEdit").is_empty());
        assert!(map_claude_tool("Totally Unknown!").is_empty());
        assert!(map_claude_tool("").is_empty());
    }

    #[test]
    fn list_mapping_dedups_in_order() {
        let entries = [
            "Read".to_string(),
            "Grep".to_string(),
            "read".to_string(),
            "Bash(x)".to_string(),
        ];
        assert_eq!(map_claude_tools(&entries), ["read", "agentgrep", "bash"]);
    }
}
