// Purpose: Resolve named definitions and convert bounded personas and tool restrictions into worker profiles.
// Invariants: Reject unknown names and oversized instructions. Pass only the applied tool policy to the worker.
// Outbound module/file tree:
// crates/jcode-app-core/src/server/swarm_agent_defs.rs
// ├── crates/jcode-app-core/src/server/swarm_agent_policy.rs
// ├── crates/jcode-app-core/src/server/swarm_spawn_profile.rs
// ├── crates/jcode-base/src/agent_def.rs
// ├── crates/jcode-base/src/agent_profile.rs
// ├── crates/jcode-base/src/agent_profile_tools.rs
// ├── crates/jcode-base/src/env.rs
// ├── crates/jcode-base/src/session/creation.rs
// ├── crates/jcode-base/src/session/persistence/load.rs
// ├── crates/jcode-base/src/session/persistence/save.rs
// ├── crates/jcode-base/src/session/record.rs
// ├── crates/jcode-base/src/storage/test_support.rs
// ├── crates/jcode-env/src/lib.rs
// ├── crates/jcode-env/src/overlay.rs
// ├── crates/jcode-message-types/src/blocks.rs
// ├── external: anyhow [runtime]
// └── external: tempfile [test]
// Inbound consuming file tree:
// crates/jcode-app-core/src/server/swarm_agent_defs.rs
// ├── crates/jcode-app-core/src/server.rs
// └── crates/jcode-app-core/src/server/swarm_spawn_profile.rs
//! Agent definitions at swarm spawn.
//!
//! `spawn` can name a definition with `agent`. The definition is resolved from
//! the coordinator's working directory, and its persona is delivered once to
//! the worker as a hidden message at the start of its transcript, so the system
//! prompt (and prompt caching) stays untouched.

use crate::agent_def::{AgentDefinition, find_agent_definition, load_agent_definitions};
use anyhow::Result;
use std::path::Path;

/// Resolve the requested definition, or `Ok(None)` when none was requested.
/// An unknown name is an error listing the valid ones.
pub(in crate::server) fn resolve(
    agent: Option<&str>,
    working_dir: Option<&str>,
) -> Result<Option<AgentDefinition>> {
    let Some(name) = agent.map(str::trim).filter(|name| !name.is_empty()) else {
        return Ok(None);
    };
    let dir = working_dir.map(Path::new);
    match find_agent_definition(name, dir) {
        Some(definition) => Ok(Some(definition)),
        None => {
            let known: Vec<String> = load_agent_definitions(dir).into_keys().collect();
            if known.is_empty() {
                anyhow::bail!(
                    "Unknown agent definition '{name}'. No definitions are available: add Markdown files under .jcode/agents or .claude/agents."
                )
            }
            anyhow::bail!(
                "Unknown agent definition '{name}'. Available: {}",
                known.join(", ")
            )
        }
    }
}

/// The hidden persona message for `definition`.
#[cfg(test)]
fn persona_text(definition: &AgentDefinition) -> String {
    format!(
        "<system-reminder>\n# Agent persona: {}\n\n{}\n</system-reminder>",
        definition.name,
        definition.persona.trim()
    )
}

/// Adapt the captured definition to the house worker path, which applies and
/// persists narrowing before either headless or visible workers can run.
pub(in crate::server) fn worker_profile(
    definition: &AgentDefinition,
    policy: &super::swarm_agent_policy::AppliedPolicy,
) -> Result<(
    crate::agent_profile::AgentProfile,
    crate::agent_profile::ToolNarrowing,
)> {
    anyhow::ensure!(
        definition.persona.trim().len() <= crate::agent_profile::MAX_WORKER_PERSONA_BYTES,
        "Agent definition {:?} exceeds the worker persona limit",
        definition.name
    );
    Ok((
        crate::agent_profile::AgentProfile {
            name: definition.name.clone(),
            instructions: definition.persona.clone(),
            instruction_sources: Vec::new(),
        },
        crate::agent_profile::ToolNarrowing {
            tools: policy.tools.clone(),
            disallowed_tools: policy.disallowed_tools.clone(),
        },
    ))
}

#[cfg(test)]
fn persist_persona(session_id: &str, definition: &AgentDefinition) {
    let worker = worker_profile(definition, &Default::default()).unwrap();
    super::comm_session::swarm_spawn_profile::persist_to_prepared(session_id, &worker).unwrap();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn no_request_resolves_to_none_and_unknown_lists_choices() {
        let _guard = crate::storage::lock_test_env();
        let home = tempfile::tempdir().unwrap();
        let previous = jcode_env::var_os("JCODE_HOME");
        crate::env::set_var("JCODE_HOME", home.path());
        let project = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(project.path().join(".git")).unwrap();
        std::fs::create_dir_all(project.path().join(".jcode/agents")).unwrap();
        std::fs::write(
            project.path().join(".jcode/agents/reviewer.md"),
            "---\nname: reviewer\ndescription: Reviews code\n---\nBe strict.\n",
        )
        .unwrap();
        let cwd = project.path().display().to_string();
        let none = resolve(None, Some(&cwd)).unwrap();
        let blank = resolve(Some("  "), Some(&cwd)).unwrap();
        let found = resolve(Some("reviewer"), Some(&cwd)).unwrap().unwrap();
        let unknown = resolve(Some("nope"), Some(&cwd)).unwrap_err().to_string();
        let empty_cwd = tempfile::tempdir().unwrap();
        let empty = resolve(Some("nope"), Some(&empty_cwd.path().display().to_string()))
            .unwrap_err()
            .to_string();
        match previous {
            Some(value) => crate::env::set_var("JCODE_HOME", value),
            None => crate::env::remove_var("JCODE_HOME"),
        }
        assert!(none.is_none() && blank.is_none());
        assert_eq!(found.name, "reviewer");
        assert!(unknown.contains("Available: reviewer"), "{unknown}");
        assert!(empty.contains("No definitions are available"), "{empty}");
        let text = persona_text(&found);
        assert!(text.starts_with("<system-reminder>\n# Agent persona: reviewer"));
        assert!(text.contains("Be strict."));
    }
}

#[cfg(test)]
mod persist_tests {
    use super::*;

    #[test]
    fn visible_persona_follows_the_opening_session_context() {
        let _guard = crate::storage::lock_test_env();
        let home = tempfile::tempdir().unwrap();
        let project = tempfile::tempdir().unwrap();
        let previous = jcode_env::var_os("JCODE_HOME");
        crate::env::set_var("JCODE_HOME", home.path());
        let mut session = crate::session::Session::create(None, None);
        session.working_dir = Some(project.path().display().to_string());
        session.save_prepared().unwrap();
        let id = session.id.clone();
        std::fs::create_dir_all(project.path().join(".git")).unwrap();
        std::fs::create_dir_all(project.path().join(".jcode/agents")).unwrap();
        std::fs::write(
            project.path().join(".jcode/agents/reviewer.md"),
            "---\nname: reviewer\ndescription: Reviews code\n---\nBe strict.\n",
        )
        .unwrap();
        let cwd = project.path().display().to_string();
        let definition = resolve(Some("reviewer"), Some(&cwd)).unwrap().unwrap();
        persist_persona(&id, &definition);
        let mut loaded = crate::session::Session::load(&id).unwrap();
        // What the headed client does on attach: must not add a second one.
        let added_on_attach = loaded.ensure_initial_session_context_message();
        match previous {
            Some(value) => crate::env::set_var("JCODE_HOME", value),
            None => crate::env::remove_var("JCODE_HOME"),
        }
        let texts: Vec<String> = loaded
            .messages
            .iter()
            .flat_map(|message| message.content.iter())
            .filter_map(|block| match block {
                crate::message::ContentBlock::Text { text, .. } => Some(text.clone()),
                _ => None,
            })
            .collect();
        assert!(!added_on_attach);
        assert_eq!(texts.len(), 2, "{texts:?}");
        assert!(texts[0].contains("# Session Context"), "{texts:?}");
        assert!(texts[1].contains("# Agent persona: reviewer"), "{texts:?}");
    }
}
