// Purpose: Insert the profile persona after initial session context and store tool narrowing for resume.
// Invariants: Reject oversized personas before changing the session and skip empty instruction bodies.
// Outbound module/file tree:
// crates/jcode-base/src/agent_profile/worker.rs
// ├── crates/jcode-base/src/agent_profile.rs
// ├── crates/jcode-base/src/agent_profile_tools.rs
// ├── crates/jcode-base/src/message.rs
// ├── crates/jcode-base/src/session.rs
// └── external: anyhow [runtime]
// Inbound consuming file tree:
// crates/jcode-base/src/agent_profile/worker.rs
// ├── crates/jcode-app-core/src/server/swarm_spawn_profile.rs
// ├── crates/jcode-base/src/agent_profile.rs
// └── crates/jcode-base/src/agent_profile_tools_tests.rs
use super::ToolNarrowing;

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
