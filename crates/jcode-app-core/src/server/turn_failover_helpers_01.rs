// Purpose: Keep turn failover helpers in bounded source units.


/// A server wake has no local user echo. Persist it as a context entry and
/// publish its delivery before streaming, including when receipt notifications
/// were disabled. Failover retries reuse that entry rather than publishing it
/// again.
pub(super) async fn process_reserved_locked_context_with_server_failover(
    agent: &mut Agent,
    lease: &crate::agent::TurnLease,
    content: &str,
    system_reminder: Option<String>,
    display_role: crate::session::StoredDisplayRole,
    event_tx: mpsc::UnboundedSender<ServerEvent>,
) -> anyhow::Result<()> {
    agent.validate_server_turn(lease)?;
    let reminder = system_reminder.clone();
    let result = agent
        .run_reserved_streaming_mpsc(
            lease,
            content,
            Vec::new(),
            system_reminder,
            event_tx.clone(),
            Some(display_role),
        )
        .await;
    if result.is_ok() {
        crate::runtime_memory_log::emit_event(
            crate::runtime_memory_log::RuntimeMemoryLogEvent::new(
                "turn_completed",
                "message_turn_finished",
            )
            .with_session_id(agent.session_id().to_string())
            .force_attribution(),
        );
        crate::process_memory::release_retained_heap_debounced(
            "server_turn_completed",
            std::time::Duration::from_secs(30),
        );
    }
    let result =
        retry_turn_with_server_failover(agent, lease, result, reminder, event_tx.clone()).await;
    super::runtime_ssh_loops::run_reserved_followups(agent, lease, result, event_tx).await
}


/// [`process_locked_message_with_server_failover`] for callers holding an
/// `Arc<Mutex<Agent>>`.
#[cfg(test)]
pub(super) async fn process_server_initiated_message(
    agent: Arc<Mutex<Agent>>,
    content: &str,
    images: Vec<(String, String)>,
    system_reminder: Option<String>,
    event_tx: mpsc::UnboundedSender<ServerEvent>,
) -> anyhow::Result<()> {
    let mut guard = agent.lock().await;
    process_locked_message_with_server_failover(
        &mut guard,
        content,
        images,
        system_reminder,
        event_tx,
    )
    .await
}


/// Given the result of a turn attempt, switch to the next pool-approved
/// account and re-run the same turn while it keeps failing with a
/// usage/rate-limit error.
pub(super) async fn retry_turn_with_server_failover(
    agent: &mut Agent,
    lease: &crate::agent::TurnLease,
    mut result: anyhow::Result<()>,
    reminder: Option<String>,
    event_tx: mpsc::UnboundedSender<ServerEvent>,
) -> anyhow::Result<()> {
    agent.validate_server_turn(lease)?;
    let mut attempts = 0;
    // Turn-local only: the relay may not publish local account cooldowns.
    let mut attempted_accounts = HashSet::new();
    while let Err(error) = &result {
        if attempts >= MAX_SERVER_FAILOVERS {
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
        // A provider wake adopts a turn only that provider's child holds;
        // another account or provider would get the notice as a prompt.
        if agent
            .last_message_text()
            .is_some_and(jcode_message_types::is_provider_wake)
        {
            break;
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
