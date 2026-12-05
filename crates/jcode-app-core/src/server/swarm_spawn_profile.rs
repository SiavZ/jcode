//! Purpose: Resolve the agent profile a swarm spawn names and apply it to the new worker.
//! Invariants: An unknown, empty or oversized profile fails the spawn before any worker exists.

use crate::agent_profile::{AgentProfile, MAX_WORKER_PERSONA_BYTES, ToolNarrowing};
use anyhow::Context;

pub(super) type WorkerProfile = (AgentProfile, ToolNarrowing);

/// Load the named profile from the coordinator's project (then the global
/// directory). The coordinator picks the profile, so its project decides.
pub(super) fn resolve(
    agent: Option<&str>,
    coordinator_dir: Option<&str>,
) -> anyhow::Result<Option<WorkerProfile>> {
    let Some(name) = agent.map(str::trim).filter(|name| !name.is_empty()) else {
        return Ok(None);
    };
    let dir = std::path::Path::new(
        coordinator_dir
            .context("Cannot resolve an agent profile: the coordinator has no working directory")?,
    );
    let profiles = crate::agent_profile::list(dir)?;
    if !profiles.iter().any(|profile| profile == name) {
        anyhow::bail!(match profiles.is_empty() {
            true => format!("Unknown agent profile {name:?}: no profiles in .jcode/agents"),
            false => format!(
                "Unknown agent profile {name:?}. Available: {}",
                profiles.join(", ")
            ),
        });
    }
    let (profile, narrowing) = crate::agent_profile::load_for_worker(name, dir)?;
    anyhow::ensure!(
        profile.instructions.trim().len() <= MAX_WORKER_PERSONA_BYTES,
        "Agent profile {name:?} exceeds the {MAX_WORKER_PERSONA_BYTES}-byte worker persona limit"
    );
    Ok(Some((profile, narrowing)))
}

/// A headed worker's client loads its session from disk, so the persona and
/// narrowing go into the prepared session before its window opens.
pub(super) fn persist_to_prepared(session_id: &str, worker: &WorkerProfile) -> anyhow::Result<()> {
    let mut session = crate::session::Session::load(session_id)?;
    crate::agent_profile::apply_to_worker_session(&mut session, &worker.0, worker.1.clone())?;
    session.save_prepared()
}

#[cfg(test)]
#[path = "swarm_spawn_profile_tests.rs"]
mod tests;
