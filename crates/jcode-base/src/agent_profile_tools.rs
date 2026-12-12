//! Purpose: Map a profile's Claude-style `tools`/`disallowedTools` onto jcode tool names.
//! Invariants: An allowlist entry never grants more than it names; a denylist entry removes every jcode tool that can do its job.

use serde::{Deserialize, Serialize};

/// Tool narrowing a profile asks for when it shapes a swarm worker. It only
/// ever removes tools: the worker keeps the operator's policy intersected with
/// `tools`, minus `disallowed_tools`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ToolNarrowing {
    /// Allowlist in jcode names. `None` means the profile set no allowlist.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tools: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub disallowed_tools: Vec<String>,
}

impl ToolNarrowing {
    pub fn is_empty(&self) -> bool {
        self.tools.is_none() && self.disallowed_tools.is_empty()
    }
}

/// Largest persona a worker accepts. Profile bodies are user files and the
/// persona is resent with every turn, so an oversized file fails the spawn.
pub const MAX_WORKER_PERSONA_BYTES: usize = 64 * 1024;

/// Shape a new swarm worker's session from a profile: the opening session
/// context, then the persona, and the tool narrowing kept for resume and fork.
pub fn apply_to_worker_session(
    session: &mut crate::session::Session,
    profile: &super::AgentProfile,
    narrowing: ToolNarrowing,
) -> anyhow::Result<()> {
    let persona = profile.instructions.trim();
    anyhow::ensure!(
        persona.len() <= MAX_WORKER_PERSONA_BYTES,
        "Agent profile {:?} is {} bytes; a worker persona is limited to {} bytes",
        profile.name,
        persona.len(),
        MAX_WORKER_PERSONA_BYTES
    );
    session.ensure_initial_session_context_message();
    if !persona.is_empty() {
        session.add_message_with_display_role(
            crate::message::Role::User,
            vec![crate::message::ContentBlock::Text {
                text: format!(
                    "<system-reminder>\n# Agent persona: {}\n\n{persona}\n</system-reminder>",
                    profile.name
                ),
                cache_control: None,
            }],
            Some(crate::session::StoredDisplayRole::System),
        );
    }
    session.tool_restriction = (!narrowing.is_empty()).then_some(narrowing);
    Ok(())
}

/// jcode tools a Claude tool entry stands for. Empty for unknown names.
fn map_entry(name: &str) -> Vec<String> {
    let mapped: &[&str] = match name {
        // apply_patch edits and creates files too, so a deny on either must remove it.
        "Edit" | "MultiEdit" | "Write" | "edit" | "write" => {
            let tool = jcode_tool_types::resolve_tool_name(name);
            return vec![tool.to_string(), "apply_patch".to_string()];
        }
        "Glob" | "LS" => &["agentgrep"],
        "WebFetch" => &["webfetch"],
        "WebSearch" | "web_search" => &["websearch"],
        "Task" | "Agent" => &["swarm", "subagent"],
        "TodoWrite" | "TodoRead" => &["todo"],
        other => {
            let resolved = jcode_tool_types::resolve_tool_name(other);
            let plain = !resolved.is_empty()
                && resolved
                    .chars()
                    .all(|ch| ch.is_ascii_lowercase() || ch.is_ascii_digit() || ch == '_');
            return if plain {
                vec![resolved.to_string()]
            } else {
                Vec::new()
            };
        }
    };
    mapped.iter().map(|tool| (*tool).to_string()).collect()
}

/// Map entries, de-duplicated in first-seen order. A specifier such as
/// `Bash(git push *)` cannot be enforced per command, so in an allowlist it
/// grants nothing (fail closed) and in a denylist it removes the whole tool.
pub(crate) fn map_entries(entries: &[String], allowlist: bool) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for entry in entries {
        let entry = entry.trim();
        let (name, specified) = match entry.split_once('(') {
            Some((name, _)) => (name.trim(), true),
            None => (entry, false),
        };
        if allowlist && specified {
            crate::logging::warn(&format!(
                "Agent profile tool '{entry}' has a specifier jcode cannot enforce; not granting it"
            ));
            continue;
        }
        for tool in map_entry(name) {
            if !out.contains(&tool) {
                out.push(tool);
            }
        }
    }
    out
}

/// A YAML list or a comma separated string, keeping commas inside parentheses.
pub(crate) fn yaml_entries(value: &serde_yaml::Value) -> Vec<String> {
    let parts: Vec<String> = match value {
        serde_yaml::Value::Sequence(items) => items
            .iter()
            .filter_map(|item| item.as_str().map(str::to_owned))
            .collect(),
        serde_yaml::Value::String(text) => {
            let (mut parts, mut current, mut depth) = (Vec::new(), String::new(), 0usize);
            for ch in text.chars() {
                match ch {
                    '(' => depth += 1,
                    ')' => depth = depth.saturating_sub(1),
                    ',' if depth == 0 => {
                        parts.push(std::mem::take(&mut current));
                        continue;
                    }
                    _ => {}
                }
                current.push(ch);
            }
            parts.push(current);
            parts
        }
        _ => Vec::new(),
    };
    parts
        .into_iter()
        .map(|part| part.trim().to_owned())
        .filter(|part| !part.is_empty())
        .collect()
}

/// Read `tools` and `disallowedTools` (also `disallowed-tools`) from frontmatter.
pub(crate) fn from_frontmatter(metadata: &serde_yaml::Value) -> ToolNarrowing {
    let field = |key: &str| metadata.get(key).map(yaml_entries);
    ToolNarrowing {
        tools: field("tools").map(|entries| map_entries(&entries, true)),
        disallowed_tools: match field("disallowedTools").or_else(|| field("disallowed-tools")) {
            Some(entries) => map_entries(&entries, false),
            None => Vec::new(),
        },
    }
}

#[cfg(test)]
#[path = "agent_profile_tools_tests.rs"]
mod tests;
