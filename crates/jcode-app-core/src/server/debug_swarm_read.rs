// Purpose: Describe current member connections and resolve directory-based swarm identity for debug queries.
// Invariants: Skip contended provider details and distinguish an environment override from a Git common directory.
// Outbound module/file tree:
// crates/jcode-app-core/src/server/debug_swarm_read.rs
// ├── crates/jcode-app-core/src/agent.rs
// ├── crates/jcode-app-core/src/server.rs
// ├── crates/jcode-app-core/src/server/debug_swarm_read/queries.rs
// ├── crates/jcode-app-core/src/server/debug_swarm_read/workspace.rs
// ├── crates/jcode-app-core/src/server/file_touch_service.rs
// ├── crates/jcode-app-core/src/server/session_manager.rs
// ├── crates/jcode-app-core/src/server/state.rs
// ├── crates/jcode-app-core/src/server/swarm_channels.rs
// ├── crates/jcode-app-core/src/server/util.rs
// ├── crates/jcode-base/src/plan.rs
// ├── crates/jcode-env/src/lib.rs
// ├── external: anyhow [runtime]
// ├── external: serde_json [runtime]
// ├── external: std [runtime]
// └── external: tokio [runtime]
// Inbound consuming file tree:
// crates/jcode-app-core/src/server/debug_swarm_read.rs
// ├── crates/jcode-app-core/src/server.rs
// ├── crates/jcode-app-core/src/server/debug_swarm_read/queries.rs
// └── crates/jcode-app-core/src/server/debug_swarm_read/workspace.rs
use super::swarm_channels::list_channels_for_swarm;
use super::{
    FileTouchService, ServerIdentity, SharedContext, SwarmMember, SwarmState, VersionedPlan,
    git_common_dir_for, swarm_id_for_dir,
};
mod workspace;
use anyhow::Result;
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::Arc;
use tokio::sync::RwLock;

use super::SessionAgents;
type ChannelSubscriptions = Arc<RwLock<HashMap<String, HashMap<String, HashSet<String>>>>>;

mod queries;
pub(super) use queries::maybe_handle_swarm_read_command;

async fn member_rows(
    sessions: &SessionAgents,
    swarm_members: &Arc<RwLock<HashMap<String, SwarmMember>>>,
    server_identity: &ServerIdentity,
) -> String {
    let members = swarm_members.read().await;
    let sessions_guard = sessions.read().await;
    let mut out: Vec<serde_json::Value> = Vec::new();
    for member in members.values() {
        let (provider, model) = if let Some(agent_arc) = sessions_guard.get(&member.session_id) {
            if let Ok(agent) = agent_arc.try_lock() {
                (Some(agent.provider_name()), Some(agent.provider_model()))
            } else {
                (None, None)
            }
        } else {
            (None, None)
        };
        out.push(serde_json::json!({
            "session_id": member.session_id,
            "friendly_name": member.friendly_name,
            "swarm_id": member.swarm_id,
            "working_dir": member.working_dir,
            "status": member.status,
            "detail": member.detail,
            "role": member.role,
            "is_headless": member.is_headless,
            "live_attachments": member.event_txs.len(),
            "joined_secs_ago": member.joined_at.elapsed().as_secs(),
            "status_changed_secs_ago": member.last_status_change.elapsed().as_secs(),
            "provider": provider,
            "model": model,
            "server_name": server_identity.name,
            "server_icon": server_identity.icon,
        }));
    }
    serde_json::to_string_pretty(&out).unwrap_or_else(|_| "[]".to_string())
}

fn swarm_identity(cmd: &str) -> Result<Option<String>> {
    let path_str = cmd.strip_prefix("swarm:id:").unwrap_or("").trim();
    if path_str.is_empty() {
        return Err(anyhow::anyhow!("swarm:id requires a path"));
    }
    let path = PathBuf::from(path_str);
    let env_override = jcode_env::var("JCODE_SWARM_ID")
        .ok()
        .filter(|s| !s.trim().is_empty());
    let git_common = git_common_dir_for(&path);
    let swarm_id = swarm_id_for_dir(Some(path));
    let is_git_repo = git_common.is_some();
    Ok(Some(
        serde_json::json!({
            "path": path_str,
            "swarm_id": swarm_id,
            "source": if env_override.is_some() { "env:JCODE_SWARM_ID" }
                      else if is_git_repo { "git_common_dir" }
                      else { "none" },
            "env_override": env_override,
            "git_common_dir": git_common,
            "git_root": git_common,
            "is_git_repo": is_git_repo,
        })
        .to_string(),
    ))
}
