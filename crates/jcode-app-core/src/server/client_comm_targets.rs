// Purpose: Resolve session names, default cross-swarm recipients and broadcast descendants.
// Invariants: Prefer exact IDs, reject ambiguous names and reserve whole-swarm broadcast reach for coordinators.
// Outbound module/file tree:
// crates/jcode-app-core/src/server/client_comm_targets.rs
// ├── crates/jcode-app-core/src/server/state.rs
// ├── crates/jcode-app-core/src/server/swarm.rs
// ├── crates/jcode-protocol/src/lib.rs
// ├── external: anyhow [runtime]
// ├── external: std [runtime]
// └── external: tokio [runtime]
// Inbound consuming file tree:
// crates/jcode-app-core/src/server/client_comm_targets.rs
// └── crates/jcode-app-core/src/server/client_comm_message.rs
use super::*;
pub(super) async fn swarm_id_for_session(
    session_id: &str,
    swarm_members: &Arc<RwLock<HashMap<String, SwarmMember>>>,
) -> Option<String> {
    let members = swarm_members.read().await;
    members.get(session_id).and_then(|m| m.swarm_id.clone())
}

pub(super) async fn friendly_name_for_session(
    session_id: &str,
    swarm_members: &Arc<RwLock<HashMap<String, SwarmMember>>>,
) -> Option<String> {
    let members = swarm_members.read().await;
    members
        .get(session_id)
        .and_then(|member| member.friendly_name.clone())
}

pub(super) async fn resolve_dm_target_session(
    target: &str,
    swarm_session_ids: &[String],
    swarm_members: &Arc<RwLock<HashMap<String, SwarmMember>>>,
) -> anyhow::Result<String> {
    if swarm_session_ids
        .iter()
        .any(|session_id| session_id == target)
    {
        return Ok(target.to_string());
    }

    let members = swarm_members.read().await;
    let mut matches: Vec<(String, String)> = swarm_session_ids
        .iter()
        .filter_map(|session_id| {
            let member = members.get(session_id)?;
            member
                .friendly_name
                .as_deref()
                .filter(|friendly_name| *friendly_name == target)
                .map(|friendly_name| (session_id.clone(), friendly_name.to_string()))
        })
        .collect();
    matches.sort_by(|(left_session, _), (right_session, _)| left_session.cmp(right_session));
    matches.dedup_by(|(left_session, _), (right_session, _)| left_session == right_session);
    match matches.len() {
        1 => Ok(matches.remove(0).0),
        0 => Err(anyhow::anyhow!(
            "Unknown target '{}' - use an exact session_id or a unique friendly name within the swarm.",
            target
        )),
        _ => {
            let match_list = matches
                .iter()
                .map(|(session_id, friendly_name)| format!("{} [{}]", friendly_name, session_id))
                .collect::<Vec<_>>()
                .join(", ");
            Err(anyhow::anyhow!(
                "Friendly name '{}' is ambiguous in swarm. Use an exact session id instead. Matches: {}",
                target,
                match_list
            ))
        }
    }
}

pub(super) fn resolve_comm_delivery_mode(
    scope: &str,
    delivery: Option<CommDeliveryMode>,
    wake: Option<bool>,
) -> CommDeliveryMode {
    if let Some(delivery) = delivery {
        return delivery;
    }
    if wake.unwrap_or(false) {
        return CommDeliveryMode::Wake;
    }
    match scope {
        "dm" => CommDeliveryMode::Wake,
        _ => CommDeliveryMode::Notify,
    }
}

pub(super) async fn default_target(
    swarm_session_ids: &[String],
    swarm_members: &Arc<RwLock<HashMap<String, SwarmMember>>>,
) -> Option<String> {
    let members = swarm_members.read().await;
    let mut coordinators: Vec<&String> = swarm_session_ids
        .iter()
        .filter(|id| members.get(*id).is_some_and(|m| m.role == "coordinator"))
        .collect();
    coordinators.sort();
    let fallback = || {
        let mut ids: Vec<&String> = swarm_session_ids
            .iter()
            .filter(|id| {
                members
                    .get(*id)
                    .is_some_and(|m| m.report_back_to_session_id.is_none())
            })
            .collect();
        ids.sort();
        ids.first().map(|id| (*id).clone())
    };
    match coordinators.first() {
        Some(id) => Some((*id).clone()),
        None => fallback().or_else(|| swarm_session_ids.iter().min().cloned()),
    }
}
pub(super) async fn broadcast_targets(
    from_session: &str,
    swarm_session_ids: &[String],
    swarm_members: &Arc<RwLock<HashMap<String, SwarmMember>>>,
) -> Vec<String> {
    // Broadcast-style sends are subtree-scoped: a sender reaches only the
    // agents it (transitively) spawned, via the report-back ancestry chain.
    // The swarm coordinator keeps whole-swarm reach as an escape hatch.
    // This prevents one agent from producing a member-cap-sized
    // notification storm.
    let members = swarm_members.read().await;
    let sender_is_coordinator = members
        .get(from_session)
        .is_some_and(|member| member.role == "coordinator");
    swarm_session_ids
        .iter()
        .filter(|session_id| session_id.as_str() != from_session)
        .filter(|session_id| {
            sender_is_coordinator
                || crate::server::swarm_is_self_or_ancestor(&members, from_session, session_id)
        })
        .cloned()
        .collect()
}
