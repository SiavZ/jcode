// Purpose: Apply a validated picker route and reasoning effort to the requested live conversation.
// Invariants: Check the attached client, offered route and effort before mutation and publish the actual model after a partial change.
// Outbound module/file tree:
// crates/jcode-app-core/src/server/debug_model_choice.rs
// ├── crates/jcode-app-core/src/agent.rs
// ├── crates/jcode-app-core/src/server.rs
// ├── crates/jcode-app-core/src/server/debug/clients.rs
// ├── crates/jcode-app-core/src/server/debug_model_choice/tests.rs
// ├── crates/jcode-app-core/src/server/provider_control_model_events.rs
// ├── crates/jcode-app-core/src/server/session_manager.rs
// ├── crates/jcode-app-core/src/server/state.rs
// ├── crates/jcode-base/src/config.rs
// ├── crates/jcode-base/src/protocol.rs
// ├── crates/jcode-base/src/provider/mod.rs
// ├── external: anyhow [runtime]
// ├── external: serde [runtime]
// ├── external: serde_json [runtime]
// ├── external: std [runtime]
// └── external: tokio [runtime]
// Inbound consuming file tree:
// crates/jcode-app-core/src/server/debug_model_choice.rs
// ├── crates/jcode-app-core/src/server/debug.rs
// ├── crates/jcode-app-core/src/server/debug/connection.rs
// └── crates/jcode-app-core/src/server/debug_model_choice/tests.rs
//! Apply a complete native picker choice without touching the client's composer.

use crate::agent::Agent;
use crate::provider::RouteSelection;
use anyhow::{Context, Result, bail};
use serde::Deserialize;

#[derive(Deserialize)]
struct Choice {
    selection: RouteSelection,
    reasoning_effort: Option<String>,
    client_id: Option<String>,
}

pub(super) async fn handle(
    raw: &str,
    session: Option<&str>,
    sessions: &super::super::SessionAgents,
    connections: &std::sync::Arc<
        tokio::sync::RwLock<std::collections::HashMap<String, super::ClientConnectionInfo>>,
    >,
    members: &std::sync::Arc<
        tokio::sync::RwLock<std::collections::HashMap<String, super::super::SwarmMember>>,
    >,
) -> Result<String> {
    let choice: Choice =
        serde_json::from_str(raw).context("Expected a native model picker choice")?;
    let session = session
        .filter(|session| !session.is_empty())
        .context("Select an explicit conversation for this model choice")?;
    let client = choice
        .client_id
        .as_deref()
        .context("Load client:model-options before applying a native choice")?;
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
    let result = {
        // Attachment transitions use this same connection -> session lock order.
        let connections = connections.read().await;
        let attached: Vec<_> = connections
            .values()
            .filter(|connection| {
                connection.session_id == session && connection.debug_client_id.is_some()
            })
            .collect();
        if attached.len() != 1 || attached[0].debug_client_id.as_deref() != Some(client) {
            bail!(
                "The selected jcode reconnected, changed conversation, or has another attached view. Reload its native model choices."
            );
        }
        let sessions = sessions.read().await;
        let current = sessions
            .get(session)
            .context("This conversation is no longer running")?;
        let mut agent = current.try_lock().map_err(|_| {
            anyhow::anyhow!("This jcode is busy. Retry the model change after its current turn.")
        })?;
        if agent.session_id() != session {
            bail!("This conversation changed. Reload the native model choices.");
        }
        apply(&mut agent, raw, &tx)
    };
    while let Ok(event) = rx.try_recv() {
        super::super::fanout_session_event(members, session, event).await;
    }
    result
}

pub(super) fn apply(
    agent: &mut Agent,
    raw: &str,
    tx: &tokio::sync::mpsc::UnboundedSender<crate::protocol::ServerEvent>,
) -> Result<String> {
    let choice: Choice =
        serde_json::from_str(raw).context("Expected a native model picker choice")?;
    if choice.reasoning_effort.as_deref().is_some_and(|effort| {
        effort.is_empty() || effort.len() > 64 || effort.chars().any(char::is_control)
    }) {
        bail!("Invalid reasoning level");
    }
    let mut routes = agent.model_routes();
    crate::provider::extend_model_picker_routes(
        Some(&agent.provider_name()),
        &agent.available_models_display(),
        &mut routes,
    );
    let offered = routes
        .into_iter()
        .filter(|route| route.available)
        .find(|route| {
            let route = RouteSelection::from_model_route(route);
            route.model == choice.selection.model
                && route.runtime_key == choice.selection.runtime_key
                && route.api_method == choice.selection.api_method
                && route.provider_label == choice.selection.provider_label
        })
        .context(
            "That model/provider route is no longer available. Reopen /models and choose again.",
        )?;
    let levels = crate::provider::model_route_reasoning_efforts(
        &offered.model,
        &offered.api_method,
        offered.catalog_metadata.as_ref(),
        crate::config::config(),
    );
    if choice
        .reasoning_effort
        .as_deref()
        .map_or(!levels.is_empty(), |effort| !levels.contains(&effort))
    {
        bail!("Choose a reasoning level offered for this model/provider route");
    }
    let offered = RouteSelection::from_model_route(&offered);
    agent.set_route_selection(&offered)?;
    agent.reset_provider_session();
    let effort_result = choice
        .reasoning_effort
        .as_deref()
        .map(|effort| agent.set_reasoning_effort(effort))
        .transpose();
    let output = serde_json::json!({
        "id": offered.picker_choice_id(),
        "model": agent.provider_model(),
        "provider": agent.provider_name(),
        "selection": offered,
        "reasoning_effort": agent.provider_reasoning_effort(),
    })
    .to_string();
    let (event_tx, mut event_rx) = tokio::sync::mpsc::unbounded_channel();
    super::super::provider_control::send_model_changed_result(
        0,
        Ok((
            agent.provider_model(),
            agent.provider_name(),
            agent.active_resolved_credential(),
            agent.provider_reasoning_effort(),
        )),
        agent.provider_model(),
        agent,
        &event_tx,
    );
    while let Ok(mut event) = event_rx.try_recv() {
        if let crate::protocol::ServerEvent::ModelChanged {
            route_selection, ..
        } = &mut event
        {
            *route_selection = Some(offered.clone());
        }
        tx.send(event)
            .context("Model/provider changed, but publishing its updated state failed")?;
    }
    effort_result.with_context(|| format!("Model/provider changed to {} via {}; actual reasoning is {}. Applying or saving the reasoning setting failed", agent.provider_model(), offered.api_method, agent.provider_reasoning_effort().as_deref().unwrap_or("none")))?;
    Ok(output)
}

#[cfg(test)]
#[path = "debug_model_choice/tests.rs"]
mod tests;
