// Purpose: Resolve a captured definition or legacy profile and apply inherited tool restrictions before launch.
// Invariants: Reject invalid personas before creating workers and intersect parent restrictions with the requested policy.
// Outbound module/file tree:
// crates/jcode-app-core/src/server/swarm_spawn_profile.rs
// ├── crates/jcode-app-core/src/server/swarm_agent_defs.rs
// ├── crates/jcode-app-core/src/server/swarm_agent_policy.rs
// ├── crates/jcode-app-core/src/server/swarm_spawn_profile_tests.rs
// ├── crates/jcode-app-core/src/tool/policy/session.rs
// ├── crates/jcode-base/src/agent_def.rs
// ├── crates/jcode-base/src/agent_profile.rs
// ├── crates/jcode-base/src/agent_profile/worker.rs
// ├── crates/jcode-base/src/agent_profile_tools.rs
// ├── crates/jcode-base/src/session/persistence/load.rs
// ├── crates/jcode-base/src/session/persistence/save.rs
// ├── crates/jcode-base/src/session/record.rs
// ├── crates/jcode-config-types/src/lib_agents_defaults.rs
// └── external: anyhow [runtime]
// Inbound consuming file tree:
// crates/jcode-app-core/src/server/swarm_spawn_profile.rs
// ├── crates/jcode-app-core/src/server/comm_session.rs
// ├── crates/jcode-app-core/src/server/comm_session/spawn.rs
// ├── crates/jcode-app-core/src/server/swarm_agent_defs.rs
// └── crates/jcode-app-core/src/server/swarm_spawn_profile_tests.rs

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
pub(in crate::server) fn persist_to_prepared(
    session_id: &str,
    worker: &WorkerProfile,
) -> anyhow::Result<()> {
    let mut session = crate::server::run_blocking_io(|| crate::session::Session::load(session_id))?;
    crate::agent_profile::apply_to_worker_session(&mut session, &worker.0, worker.1.clone())?;
    session.save_prepared()
}

#[cfg(test)]
#[path = "swarm_spawn_profile_tests.rs"]
mod tests;

/// Definitions take precedence when their frontmatter opts into the definition
/// contract; existing body-only profiles keep their current validation and policy.
pub(super) fn resolve_spawn(
    agent: Option<&str>,
    coordinator_dir: Option<&str>,
    agents: &crate::config::AgentsConfig,
    requested_model: Option<String>,
    requested_effort: Option<String>,
    headed: bool,
) -> anyhow::Result<(
    Option<WorkerProfile>,
    super::super::swarm_agent_policy::SpawnRequest,
)> {
    let definition = agent.and_then(|name| {
        crate::agent_def::find_agent_definition(name, coordinator_dir.map(std::path::Path::new))
    });
    let (policy, request) = super::super::swarm_agent_policy::for_spawn(
        definition.as_ref(),
        agents,
        coordinator_dir,
        requested_model,
        requested_effort,
        headed,
    );
    let worker = if let Some(definition) = &definition {
        Some(super::super::swarm_agent_defs::worker_profile(
            definition, &policy,
        )?)
    } else {
        match resolve(agent, coordinator_dir) {
            Ok(worker) => worker,
            Err(error) => {
                // Prefer the combined definition catalog when legacy lookup has no match.
                if !crate::agent_def::load_agent_definitions(
                    coordinator_dir.map(std::path::Path::new),
                )
                .is_empty()
                {
                    return super::super::swarm_agent_defs::resolve(agent, coordinator_dir)
                        .map(|_| (None, request));
                }
                return Err(error);
            }
        }
    };
    Ok((worker, request))
}

/// Apply the captured parent ceiling to the existing worker-shaping path.
pub(super) fn inherit_parent_policy(
    session_id: &str,
    worker: &mut Option<WorkerProfile>,
) -> anyhow::Result<()> {
    let parent = match crate::tool::policy::inherited_tool_restriction(session_id) {
        Some(parent) => Some(parent),
        None => match crate::server::run_blocking_io(|| {
            crate::session::Session::load_startup_stub(session_id)
        }) {
            Ok(session) => session.tool_restriction,
            Err(error)
                if error
                    .downcast_ref::<std::io::Error>()
                    .is_some_and(|error| error.kind() == std::io::ErrorKind::NotFound) =>
            {
                None
            }
            Err(error) => {
                return Err(error).context("Cannot establish the coordinator's tool ceiling");
            }
        },
    };
    let Some(parent) = parent.filter(|parent| !parent.is_empty()) else {
        return Ok(());
    };
    // ponytail: reuse the persisted worker path for a child with no persona.
    let worker = worker.get_or_insert_with(|| {
        (
            AgentProfile {
                name: String::new(),
                instructions: String::new(),
                instruction_sources: Vec::new(),
            },
            ToolNarrowing::default(),
        )
    });
    let mut allowed = parent.tools.map(|tools| tools.into_iter().collect());
    let mut disabled = parent.disallowed_tools.into_iter().collect();
    crate::tool::policy::apply_tool_restriction(&mut allowed, &mut disabled, Some(&worker.1));
    worker.1 = ToolNarrowing {
        tools: allowed.map(|names| {
            let mut names = names.into_iter().collect::<Vec<_>>();
            names.sort();
            names
        }),
        disallowed_tools: {
            let mut names = disabled.into_iter().collect::<Vec<_>>();
            names.sort();
            names
        },
    };
    Ok(())
}
