// Purpose: Exercise canonical mappings, YAML restrictions and worker persona injection.
// Invariants: Check that restricted allowances cannot widen access and that oversized personas are rejected.
// Outbound module/file tree:
// crates/jcode-base/src/agent_profile_tools_tests.rs
// ├── crates/jcode-base/src/agent_profile.rs
// ├── crates/jcode-base/src/agent_profile/worker.rs
// ├── crates/jcode-base/src/agent_profile_tools.rs
// ├── crates/jcode-base/src/session.rs
// └── external: serde_yaml [test]
use super::super::{MAX_WORKER_PERSONA_BYTES, apply_to_worker_session};
use super::*;

fn entries(items: &[&str]) -> Vec<String> {
    items.iter().map(|item| item.to_string()).collect()
}

#[test]
fn claude_names_map_to_jcode_tools() {
    let mapped = map_entries(
        &entries(&["Read", "Glob", "WebSearch", "WebFetch", "Task", "TodoWrite"]),
        true,
    );
    assert_eq!(
        mapped,
        [
            "read",
            "agentgrep",
            "websearch",
            "webfetch",
            "swarm",
            "subagent",
            "todo"
        ]
    );
}

#[test]
fn edit_and_write_also_cover_apply_patch() {
    assert_eq!(
        map_entries(&entries(&["Edit"]), false),
        ["edit", "apply_patch"]
    );
    assert_eq!(
        map_entries(&entries(&["MultiEdit"]), false),
        ["edit", "apply_patch"]
    );
    assert_eq!(
        map_entries(&entries(&["Write"]), false),
        ["write", "apply_patch"]
    );
}

#[test]
fn specifier_denies_the_whole_tool_but_grants_nothing() {
    let specified = entries(&["Bash(git push *)"]);
    assert_eq!(map_entries(&specified, false), ["bash"]);
    assert!(map_entries(&specified, true).is_empty());
}

#[test]
fn jcode_and_mcp_names_pass_through_and_unknown_is_dropped() {
    let mapped = map_entries(
        &entries(&[
            "agentgrep",
            "shell",
            "mcp__server__tool",
            "NotebookEdit",
            "Bad Name!",
            "",
        ]),
        true,
    );
    assert_eq!(mapped, ["agentgrep", "bash", "mcp__server__tool"]);
}

#[test]
fn frontmatter_lists_and_comma_strings_are_read() {
    let yaml: serde_yaml::Value = serde_yaml::from_str(
        "tools: \"Read, Bash(a, b), Grep\"\ndisallowed-tools:\n  - Bash\n  - read\n",
    )
    .unwrap();
    let narrowing = from_frontmatter(&yaml);
    assert_eq!(narrowing.tools, Some(entries(&["read", "agentgrep"])));
    assert_eq!(narrowing.disallowed_tools, ["bash", "read"]);
    let empty: serde_yaml::Value = serde_yaml::from_str("description: d").unwrap();
    assert!(from_frontmatter(&empty).is_empty());
}

#[test]
fn worker_session_gets_context_then_persona_and_keeps_narrowing() {
    let mut session = crate::session::Session::create(None, None);
    let profile = super::super::AgentProfile {
        name: "reviewer".into(),
        instructions: "Review only.\n".into(),
        instruction_sources: Vec::new(),
    };
    let narrowing = ToolNarrowing {
        tools: Some(vec!["read".into()]),
        disallowed_tools: Vec::new(),
    };
    apply_to_worker_session(&mut session, &profile, narrowing.clone()).unwrap();
    assert!(session.has_session_context_message());
    let persona = format!("{:?}", session.messages.last().unwrap().content);
    assert!(persona.contains("# Agent persona: reviewer") && persona.contains("Review only."));
    assert_eq!(session.tool_restriction, Some(narrowing));

    let huge = super::super::AgentProfile {
        instructions: "x".repeat(MAX_WORKER_PERSONA_BYTES + 1),
        ..profile
    };
    assert!(apply_to_worker_session(&mut session, &huge, ToolNarrowing::default()).is_err());
}
