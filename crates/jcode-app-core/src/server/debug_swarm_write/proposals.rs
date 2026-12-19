// Purpose: Handle the swarm:approve_plan and swarm:reject_plan debug commands by merging or discarding a session's pending plan proposal.
// Invariants: Only the swarm coordinator may decide, an approval never exceeds MAX_PLAN_ITEMS, and a decided proposal is removed from shared context.
// Outbound module/file tree:
// crates/jcode-app-core/src/server/debug_swarm_write/proposals.rs
// ├── crates/jcode-app-core/src/server/debug_swarm_write.rs
// ├── crates/jcode-base/src/plan.rs
// ├── crates/jcode-plan/src/lib.rs
// ├── external: anyhow [runtime]
// └── external: serde_json [runtime]
use super::{DebugSwarmWriteContext, Result, VersionedPlan};
use crate::plan::PlanItem;

pub(super) async fn decide(cmd: &str, ctx: &DebugSwarmWriteContext<'_>) -> Result<Option<String>> {
    if cmd.starts_with("swarm:approve_plan:") {
        let rest = cmd.strip_prefix("swarm:approve_plan:").unwrap_or("").trim();
        let parts: Vec<&str> = rest.splitn(2, ' ').collect();
        if parts.len() < 2 {
            return Err(anyhow::anyhow!(
                "Usage: swarm:approve_plan:<coordinator_session> <proposer_session>"
            ));
        }

        let coord_session = parts[0];
        let proposer_session = parts[1];

        let (swarm_id, is_coordinator) = {
            let members = ctx.swarm_members.read().await;
            let swarm_id = members
                .get(coord_session)
                .and_then(|member| member.swarm_id.clone());
            let is_coord = if let Some(ref swarm_id) = swarm_id {
                let coordinators = ctx.swarm_coordinators.read().await;
                coordinators
                    .get(swarm_id)
                    .map(|coordinator| coordinator == coord_session)
                    .unwrap_or(false)
            } else {
                false
            };
            (swarm_id, is_coord)
        };

        if !is_coordinator {
            return Err(anyhow::anyhow!(
                "Only the coordinator can approve plan proposals."
            ));
        }

        if let Some(swarm_id) = swarm_id {
            let proposal_key = format!("plan_proposal:{}", proposer_session);
            let proposal_value = {
                let shared_ctx = ctx.shared_context.read().await;
                shared_ctx
                    .get(&swarm_id)
                    .and_then(|swarm_ctx| swarm_ctx.get(&proposal_key))
                    .map(|context| context.value.clone())
            };

            return match proposal_value {
                None => Err(anyhow::anyhow!(
                    "No pending plan proposal from session '{}'",
                    proposer_session
                )),
                Some(proposal) => {
                    if let Ok(items) = serde_json::from_str::<Vec<PlanItem>>(&proposal) {
                        let version = {
                            let mut plans = ctx.swarm_plans.write().await;
                            let versioned_plan = plans
                                .entry(swarm_id.clone())
                                .or_insert_with(VersionedPlan::new);
                            let merged_count =
                                versioned_plan.items.len().saturating_add(items.len());
                            if merged_count > jcode_plan::MAX_PLAN_ITEMS {
                                return Err(anyhow::anyhow!(
                                    "Plan approval would contain {} items, exceeding the per-swarm limit of {}",
                                    merged_count,
                                    jcode_plan::MAX_PLAN_ITEMS
                                ));
                            }
                            versioned_plan.items.extend(items.clone());
                            versioned_plan.version += 1;
                            versioned_plan
                                .participants
                                .insert(coord_session.to_string());
                            versioned_plan
                                .participants
                                .insert(proposer_session.to_string());
                            versioned_plan.version
                        };
                        {
                            let mut shared_ctx = ctx.shared_context.write().await;
                            if let Some(swarm_ctx) = shared_ctx.get_mut(&swarm_id) {
                                swarm_ctx.remove(&proposal_key);
                            }
                        }
                        Ok(Some(
                            serde_json::json!({
                                "approved": true,
                                "items_added": items.len(),
                                "plan_version": version,
                                "swarm_id": swarm_id,
                            })
                            .to_string(),
                        ))
                    } else {
                        Err(anyhow::anyhow!(
                            "Failed to parse plan proposal as Vec<PlanItem>"
                        ))
                    }
                }
            };
        }

        return Err(anyhow::anyhow!("Not in a swarm."));
    }

    if cmd.starts_with("swarm:reject_plan:") {
        let rest = cmd.strip_prefix("swarm:reject_plan:").unwrap_or("").trim();
        let parts: Vec<&str> = rest.splitn(3, ' ').collect();
        if parts.len() < 2 {
            return Err(anyhow::anyhow!(
                "Usage: swarm:reject_plan:<coordinator_session> <proposer_session> [reason]"
            ));
        }

        let coord_session = parts[0];
        let proposer_session = parts[1];
        let reason = if parts.len() >= 3 {
            Some(parts[2].to_string())
        } else {
            None
        };

        let (swarm_id, is_coordinator) = {
            let members = ctx.swarm_members.read().await;
            let swarm_id = members
                .get(coord_session)
                .and_then(|member| member.swarm_id.clone());
            let is_coord = if let Some(ref swarm_id) = swarm_id {
                let coordinators = ctx.swarm_coordinators.read().await;
                coordinators
                    .get(swarm_id)
                    .map(|coordinator| coordinator == coord_session)
                    .unwrap_or(false)
            } else {
                false
            };
            (swarm_id, is_coord)
        };

        if !is_coordinator {
            return Err(anyhow::anyhow!(
                "Only the coordinator can reject plan proposals."
            ));
        }

        if let Some(swarm_id) = swarm_id {
            let proposal_key = format!("plan_proposal:{}", proposer_session);
            let proposal_exists = {
                let shared_ctx = ctx.shared_context.read().await;
                shared_ctx
                    .get(&swarm_id)
                    .and_then(|swarm_ctx| swarm_ctx.get(&proposal_key))
                    .is_some()
            };

            if !proposal_exists {
                return Err(anyhow::anyhow!(
                    "No pending plan proposal from session '{}'",
                    proposer_session
                ));
            }

            {
                let mut shared_ctx = ctx.shared_context.write().await;
                if let Some(swarm_ctx) = shared_ctx.get_mut(&swarm_id) {
                    swarm_ctx.remove(&proposal_key);
                }
            }
            let reason_msg = reason
                .as_ref()
                .map(|reason| format!(": {}", reason))
                .unwrap_or_default();
            return Ok(Some(
                serde_json::json!({
                    "rejected": true,
                    "proposer_session": proposer_session,
                    "reason": reason_msg,
                    "swarm_id": swarm_id,
                })
                .to_string(),
            ));
        }

        return Err(anyhow::anyhow!("Not in a swarm."));
    }

    Ok(None)
}
