//! Purpose: Route ACP daemon control requests through the bounded reply matcher.
//! Invariants: Only matching replies mutate control state and rejected routes preserve prior selection.
//! Outbound module/file tree:
//! src/cli/acp/control_routes.rs
//! ├── external: anyhow [runtime]
//! ├── src/cli/acp.rs
//! ├── src/cli/acp/control.rs
//! └── src/cli/acp/session_wire.rs
//! Inbound consuming file tree:
//! src/cli/acp/control_routes.rs
//! └── none
use super::*;

/// The daemon answers a model or effort change at once, unless a turn holds the
/// agent: then it queues the change for that turn's end and replies only then.
/// A host that sets options before each turn must not wait for a turn the
/// daemon started itself, or that turn fails to start.
const DEFERRED_REPLY_WAIT: std::time::Duration =
    std::time::Duration::from_millis(if cfg!(test) { 300 } else { 2_000 });

/// The reply to config request `id`, or `None` once the daemon has deferred it.
/// shortcut: a reply slower than `DEFERRED_REPLY_WAIT` counts as deferred (the
/// daemon sends no notice when it defers); add one if a slow idle reply's error must surface.
async fn wait_unless_deferred(
    session: &DaemonSession,
    id: u64,
    accept: impl Fn(&ServerEvent) -> bool,
) -> Result<Option<ServerEvent>> {
    // Cancelling the wait is safe: it restores what it read and keeps any partial frame.
    match tokio::time::timeout(DEFERRED_REPLY_WAIT, control::wait(session, id, accept)).await {
        Ok(reply) => reply.map(Some),
        Err(_) => Ok(None),
    }
}

pub(super) async fn wait_for_done(session: &DaemonSession, request_id: u64) -> Result<()> {
    control::wait(
        session,
        request_id,
        |event| matches!(event, ServerEvent::Done { id } if *id == request_id),
    )
    .await?;
    Ok(())
}
pub(super) async fn request_history(session: &DaemonSession) -> Result<ServerEvent> {
    let id = session.next_id();
    session.send(&Request::GetHistory { id }).await?;
    control::wait(
        session,
        id,
        |event| matches!(event, ServerEvent::History { id: reply, .. } if *reply == id),
    )
    .await
}
pub(super) async fn request_model_catalog(session: &DaemonSession) -> Result<ServerEvent> {
    let id = session.next_id();
    session
        .send(&Request::GetModelCatalog {
            id,
            subscribe_usage_updates: false,
        })
        .await?;
    control::wait(
        session,
        id,
        |event| matches!(event, ServerEvent::History { id: reply, .. } if *reply == id),
    )
    .await
}
/// `keep_if_gone`: a host re-applying a saved choice. A route that no longer
/// exists then leaves the session on its current model instead of failing.
pub(super) async fn set_session_model(
    session: &DaemonSession,
    id: u64,
    value: &str,
    keep_if_gone: bool,
) -> Result<()> {
    let mut request = session.ui_state.lock().await.model_request(id, value);
    if request.is_err() {
        // The catalog read at open can predate routes the daemon lists later.
        let catalog = request_model_catalog(session).await;
        let mut state = session.ui_state.lock().await;
        if let Ok(catalog) = catalog {
            super::subscriptions::apply_catalog(&mut state, catalog);
        }
        request = state.model_request(id, value);
        if keep_if_gone && let Err(error) = &request {
            crate::logging::warn(&format!(
                "ACP kept the current model; saved model {value} is gone: {error:#}"
            ));
            return Ok(());
        }
    }
    let request = request?;
    let selection = match &request {
        Request::SetRoute { selection, .. } => Some(selection.clone()),
        _ => None,
    };
    session.send(&request).await?;
    let replied = wait_for_model_changed(session, id).await?;
    let mut state = session.ui_state.lock().await;
    if replied {
        state.select_route(selection);
    } else {
        // Shown as made at once. The late reply confirms it or restores `previous`.
        let previous = std::mem::replace(&mut state.selected_route, selection.clone());
        state.deferred_route = Some(DeferredRoute {
            id,
            value: value.to_owned(),
            requested: selection,
            previous,
        });
    }
    Ok(())
}
/// Every event the bridge holds was sent before the reply just read. Apply what it
/// says about the current model now, in order, so its replay cannot undo the reply.
/// A catalog keeps its lists for the replay.
fn settle_older_model_reports(session: &DaemonSession, state: &mut SessionUiState) {
    let mut keep = |event: &mut ServerEvent| match event {
        ServerEvent::AvailableModelsUpdated {
            provider_name,
            provider_model,
            ..
        } => {
            state.name_model(provider_name.take(), provider_model.take());
            true
        }
        // Read again, a reply applied here changes nothing: its id is known.
        ServerEvent::ModelChanged { id, .. } => {
            let reply = *id != 0;
            state.apply_model_event(event);
            reply
        }
        ServerEvent::ReasoningEffortChanged { .. } => {
            state.apply_model_event(event);
            false
        }
        _ => true,
    };
    // The wake first: `claim_wake` moves its events to `deferred`.
    if let Some(wake) = &mut *session.wake.lock().unwrap_or_else(|e| e.into_inner()) {
        wake.events.retain_mut(&mut keep);
    }
    let mut deferred = session.deferred.lock().unwrap_or_else(|e| e.into_inner());
    deferred.retain_mut(keep);
}
/// False when the daemon deferred the change: its late `ModelChanged` updates the client.
pub(super) async fn wait_for_model_changed(
    session: &DaemonSession,
    request_id: u64,
) -> Result<bool> {
    let Some(event) = wait_unless_deferred(
        session,
        request_id,
        |event| matches!(event, ServerEvent::ModelChanged { id, .. } if *id == request_id),
    )
    .await?
    else {
        return Ok(false);
    };
    if let ServerEvent::ModelChanged {
        error: Some(error), ..
    } = &event
    {
        anyhow::bail!(error.clone());
    }
    let mut state = session.ui_state.lock().await;
    settle_older_model_reports(session, &mut state);
    state.apply_model_event(&event);
    Ok(true)
}
/// False when the daemon deferred the change to the end of the running turn.
pub(super) async fn wait_for_effort_changed(
    session: &DaemonSession,
    request_id: u64,
) -> Result<bool> {
    let Some(event) = wait_unless_deferred(session, request_id, |event| matches!(event, ServerEvent::ReasoningEffortChanged { id, .. } if *id == request_id)).await? else {
        return Ok(false);
    };
    if let ServerEvent::ReasoningEffortChanged {
        error: Some(error), ..
    } = &event
    {
        anyhow::bail!(error.clone());
    }
    let mut state = session.ui_state.lock().await;
    settle_older_model_reports(session, &mut state);
    state.apply_model_event(&event);
    Ok(true)
}
