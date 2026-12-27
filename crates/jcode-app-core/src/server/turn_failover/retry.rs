// Purpose: Retry an eligible failed turn on distinct pool-approved routes under the original lease.
// Invariants: Bound retries and refuse replay after side effects, a partial persisted reply or a wake of another provider.
// Outbound module/file tree:
// crates/jcode-app-core/src/server/turn_failover/retry.rs
// ├── crates/jcode-agent-runtime/src/lib.rs
// ├── crates/jcode-app-core/src/agent.rs
// ├── crates/jcode-app-core/src/server/turn_failover.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/message.rs
// ├── crates/jcode-base/src/protocol.rs
// ├── crates/jcode-base/src/util.rs
// ├── crates/jcode-message-types/src/lib.rs
// ├── external: anyhow [runtime]
// ├── external: std [runtime]
// └── external: tokio [runtime]
// Inbound consuming file tree:
// crates/jcode-app-core/src/server/turn_failover/retry.rs
// ├── crates/jcode-app-core/src/server/runtime_ssh_loops/followups.rs
// ├── crates/jcode-app-core/src/server/turn_failover.rs
// └── crates/jcode-app-core/src/server/turn_failover_helpers_01.rs
use super::*;
use std::sync::atomic::Ordering;

/// Resolves when a Claude Code follow-up, parked with `error` because the spent
/// account's process still ran background work, can go on elsewhere: that work
/// ended and another account has room. Never resolves for any other turn.
/// `lease` tells of work that ended before this first looks.
pub(in crate::server) async fn wait_until_follow_up_can_move(
    agent: &Arc<Mutex<Agent>>,
    error: &anyhow::Error,
    lease: Option<&crate::agent::TurnLease>,
) {
    let stayed = lease.is_some_and(|lease| lease.stayed_for_work.load(Ordering::Relaxed));
    let stays = {
        let agent = agent.lock().await;
        agent.newest_input_is_wake()
            && agent.on_claude_code()
            && (stayed || agent.provider_work_runs().await)
    };
    let message = crate::util::format_error_chain(error);
    if !stays {
        return std::future::pending().await;
    }
    loop {
        tokio::time::sleep(std::time::Duration::from_secs(1)).await;
        let agent = agent.lock().await;
        if !agent.provider_work_runs().await && claude_code_account_is_ready(&agent, &message) {
            return;
        }
    }
}

/// Given the result of a turn attempt, switch to the next pool-approved
/// account and re-run the same turn while it keeps failing with a
/// usage/rate-limit error.
pub(in crate::server) async fn retry_turn_with_server_failover(
    agent: &mut Agent,
    lease: &crate::agent::TurnLease,
    mut result: anyhow::Result<()>,
    reminder: Option<String>,
    event_tx: mpsc::UnboundedSender<ServerEvent>,
) -> anyhow::Result<()> {
    agent.validate_server_turn(lease)?;
    lease.stayed_for_work.store(false, Ordering::Relaxed);
    let mut attempts = 0;
    // Turn-local only: the relay may not publish local account cooldowns.
    let mut attempted_accounts = HashSet::new();
    while let Err(error) = &result {
        if attempts >= MAX_SERVER_FAILOVERS {
            break;
        }
        // The disk failed, not the account.
        if crate::session::SessionSaveError::is(error) {
            break;
        }
        let message = crate::util::format_error_chain(error);
        // Only retry a turn whose last persisted message is still the
        // request (user prompt or tool results). Never re-ask after the
        // model already produced a partial reply.
        if agent.last_message_role() != Some(crate::message::Role::User) {
            break;
        }
        // Tools already ran inside the failed, unsaved stream (a Claude Code
        // CLI turn runs them itself): a resend would run them again.
        if error
            .downcast_ref::<jcode_agent_runtime::StreamError>()
            .is_some_and(|stream_error| stream_error.side_effects_ran)
        {
            break;
        }
        // A provider wake adopts a turn only that provider's child holds; another
        // provider would get the notice as a prompt. Another Claude Code account
        // is asked to go on with it instead (see `take_unfinished`), unless the
        // switch would end background work of the account's own process.
        if agent.newest_input_is_wake() {
            if !agent.on_claude_code() {
                break;
            }
            if agent.provider_work_runs().await {
                // It stays, but the refusal marks its account like any other.
                lease.stayed_for_work.store(true, Ordering::Relaxed);
                pick_failover_target(agent, &message, &mut attempted_accounts);
                break;
            }
        }
        let Some(target) = pick_failover_target(agent, &message, &mut attempted_accounts) else {
            break;
        };
        if let Err(switch_error) = apply_failover_target(agent, &target, attempts + 1, &event_tx) {
            crate::logging::warn(&format!(
                "Server account failover to {} failed: {switch_error}",
                target.spec
            ));
            break;
        }
        // Keep the dispatched identity even if a runtime does not expose
        // its new binding through the session route on the next failure.
        attempted_accounts.extend(target_pool_key(&target.spec, target.selection.as_ref()));
        attempts += 1;
        result = agent
            .continue_turn_after_failover(lease, reminder.clone(), event_tx.clone())
            .await;
    }
    result
}
