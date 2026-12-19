// Purpose: Fetch member status, tool summaries, context history and reports, and start background member waits.
// Invariants: Member waits always run in the background with a short socket timeout, even when a blocking wait was requested.
// Outbound module/file tree:
// crates/jcode-app-core/src/tool/communicate/status.rs
// ├── crates/jcode-app-core/src/tool/communicate.rs
// ├── crates/jcode-app-core/src/tool/communicate/output.rs
// ├── crates/jcode-app-core/src/tool/communicate/transport.rs
// ├── crates/jcode-app-core/src/tool/mod.rs
// ├── crates/jcode-base/src/protocol.rs
// ├── crates/jcode-swarm-core/src/lib.rs
// ├── external: anyhow [runtime]
// └── external: std [runtime]
use super::*;

async fn fetch_awaited_member_reports(
    ctx: &ToolContext,
    members: &[AwaitedMemberStatus],
) -> HashMap<String, String> {
    let mut reports = HashMap::new();
    for member in members.iter().filter(|member| member.done) {
        let request = Request::CommReadContext {
            id: REQUEST_ID,
            session_id: ctx.session_id.clone(),
            target_session: member.session_id.clone(),
        };
        match send_request(request).await {
            Ok(ServerEvent::CommContextHistory { messages, .. }) => {
                if let Some(report) = latest_assistant_report(&messages) {
                    reports.insert(member.session_id.clone(), report);
                }
            }
            Ok(response) => {
                if check_error(&response).is_some() {
                    continue;
                }
            }
            Err(_) => continue,
        }
    }
    reports
}

pub(super) async fn status(ctx: ToolContext, params: CommunicateInput) -> Result<ToolOutput> {
    let target = resolve_optional_target_session(params.target_session, &ctx.session_id);

    let request = Request::CommStatus {
        id: REQUEST_ID,
        session_id: ctx.session_id.clone(),
        target_session: target.clone(),
    };

    match send_request(request).await {
        Ok(ServerEvent::CommStatusResponse { snapshot, .. }) => {
            Ok(format_status_snapshot(&snapshot))
        }
        Ok(response) => {
            ensure_success(&response)?;
            Ok(ToolOutput::new("No status snapshot returned."))
        }
        Err(e) => Err(anyhow::anyhow!("Failed to get status snapshot: {}", e)),
    }
}

pub(super) async fn report(ctx: ToolContext, params: CommunicateInput) -> Result<ToolOutput> {
    let message = params
        .message
        .ok_or_else(|| anyhow::anyhow!("'message' is required for report action"))?;
    let tldr = validate_swarm_tldr(params.tldr.as_deref(), &message, "this report")
        .map_err(|e| anyhow::anyhow!(e))?;
    let request = Request::CommReport {
        id: REQUEST_ID,
        session_id: ctx.session_id.clone(),
        status: params.status,
        message,
        validation: params.validation,
        follow_up: params.follow_up,
        tldr,
    };
    match send_request(request).await {
        Ok(ServerEvent::CommReportResponse {
            status, message, ..
        }) => Ok(ToolOutput::new(format!(
            "Report recorded with status `{status}`. {message}"
        ))),
        Ok(response) => {
            ensure_success(&response)?;
            Ok(ToolOutput::new("Report recorded."))
        }
        Err(e) => Err(anyhow::anyhow!("Failed to record report: {}", e)),
    }
}

pub(super) async fn summary(ctx: ToolContext, params: CommunicateInput) -> Result<ToolOutput> {
    let target = params
        .target_session
        .ok_or_else(|| anyhow::anyhow!("'target_session' is required for summary action"))?;

    let request = Request::CommSummary {
        id: REQUEST_ID,
        session_id: ctx.session_id.clone(),
        target_session: target.clone(),
        limit: params.limit,
    };

    match send_request(request).await {
        Ok(ServerEvent::CommSummaryResponse { tool_calls, .. }) => {
            Ok(format_tool_summary(&target, &tool_calls))
        }
        Ok(response) => {
            ensure_success(&response)?;
            Ok(ToolOutput::new("No tool call data returned."))
        }
        Err(e) => Err(anyhow::anyhow!("Failed to get summary: {}", e)),
    }
}

pub(super) async fn read_context(ctx: ToolContext, params: CommunicateInput) -> Result<ToolOutput> {
    let target = params
        .target_session
        .ok_or_else(|| anyhow::anyhow!("'target_session' is required for read_context action"))?;

    let request = Request::CommReadContext {
        id: REQUEST_ID,
        session_id: ctx.session_id.clone(),
        target_session: target.clone(),
    };

    match send_request(request).await {
        Ok(ServerEvent::CommContextHistory { messages, .. }) => {
            Ok(format_context_history(&target, &messages))
        }
        Ok(response) => {
            ensure_success(&response)?;
            Ok(ToolOutput::new("No context data returned."))
        }
        Err(e) => Err(anyhow::anyhow!("Failed to read context: {}", e)),
    }
}

pub(super) async fn await_members(
    ctx: ToolContext,
    params: CommunicateInput,
) -> Result<ToolOutput> {
    let target_status = params
        .target_status
        .unwrap_or_else(default_await_target_statuses);
    let mut session_ids = params.session_ids.unwrap_or_default();
    if let Some(target_session) = params.target_session.clone()
        && !session_ids.iter().any(|id| id == &target_session)
    {
        session_ids.push(target_session);
    }
    let timeout_minutes = params.timeout_minutes.unwrap_or(60);
    let timeout_secs = timeout_minutes * 60;
    // Public member waits are always asynchronous. The blocking
    // CommAwaitMembers protocol remains available internally, but agents must not park an entire
    // turn waiting on a worker or a long-lived socket.
    let blocking_was_requested = params.background == Some(false);
    let background = true;
    let notify = params.notify.unwrap_or(true);
    let wake = params.wake.unwrap_or(true);

    let request = Request::CommAwaitMembers {
        id: REQUEST_ID,
        session_id: ctx.session_id.clone(),
        target_status,
        session_ids,
        mode: params.mode.clone(),
        timeout_secs: Some(timeout_secs),
        background,
        notify,
        wake,
    };

    // Background waits return promptly with a snapshot; only blocking
    // waits need the long socket timeout that covers the full wait.
    let socket_timeout = if background {
        std::time::Duration::from_secs(30)
    } else {
        std::time::Duration::from_secs(timeout_secs + 30)
    };

    match send_request_with_timeout(request, Some(socket_timeout)).await {
        Ok(ServerEvent::CommAwaitMembersResponse {
            completed,
            members,
            summary,
            background_started,
            ..
        }) => {
            if background_started {
                let compatibility_note = if blocking_was_requested {
                    "\n\n(Blocking member waits are no longer supported; this wait was started asynchronously.)"
                } else {
                    "\n\n(You can keep working; this wait runs in the background.)"
                };
                return Ok(ToolOutput::new(format!(
                    "{}{}\n\n{}",
                    summary,
                    compatibility_note,
                    crate::tool::BACKGROUND_WAIT_GUIDANCE
                )));
            }
            let reports = fetch_awaited_member_reports(&ctx, &members).await;
            Ok(format_awaited_members_with_reports(
                completed, &summary, &members, &reports,
            ))
        }
        Ok(response) => {
            ensure_success(&response)?;
            Ok(ToolOutput::new("Await completed."))
        }
        Err(e) => Err(anyhow::anyhow!("Failed to await members: {}", e)),
    }
}
