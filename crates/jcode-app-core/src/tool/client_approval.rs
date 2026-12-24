// Purpose: Resolve a session client for gated agent calls and provider approval callbacks.
// Invariants: Unroute only the matching sender, resolve the current client on each request and reject an explicit negative answer.
// Outbound module/file tree:
// crates/jcode-app-core/src/tool/client_approval.rs
// ├── crates/jcode-app-core/src/tool/client_approval_tests.rs
// ├── crates/jcode-app-core/src/tool/mod.rs
// ├── crates/jcode-app-core/src/tool/policy/execution_guard.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-provider-core/src/lib.rs
// ├── external: anyhow [runtime]
// ├── external: serde_json [runtime]
// ├── external: std [runtime]
// └── external: tokio [runtime]
// Inbound consuming file tree:
// crates/jcode-app-core/src/tool/client_approval.rs
// ├── crates/jcode-app-core/src/agent/planning.rs
// ├── crates/jcode-app-core/src/tool/client_approval_tests.rs
// ├── crates/jcode-app-core/src/tool/mod.rs
// └── crates/jcode-app-core/src/tool/registry_dispatch.rs
//! Ask the attached client (an ACP host) to approve gated tool calls before they run.
//! Off unless a connection routed the session's approvals to itself. A client that
//! defers leaves the call to the session's own policy; one lost once asked rejects it.
use super::{ClientInputRequest, ToolApprovalInputRequest, ToolContext, ToolExecutionMode};
use anyhow::Result;
use serde_json::Value;
use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, LazyLock, RwLock};
use tokio::sync::mpsc::UnboundedSender;

type Client = UnboundedSender<ClientInputRequest>;

/// The answering connection, and whether its host grants full access; `None`
/// asks it at each turn start.
type Route = (Client, Option<bool>, Arc<()>); // one more clone per open approval

/// How long a turn waits for that answer. The ACP client may first spend 15 s
/// posting the turn's wake to T3, then 3 s on each of two lookups.
const ACCESS_WAIT: std::time::Duration = std::time::Duration::from_secs(25);

/// Session id -> the connection that answers its approvals. Kept apart from
/// the Agent, whose input channel may belong to another attached client.
static ROUTES: LazyLock<RwLock<HashMap<String, Route>>> = LazyLock::new(Default::default);
static NEXT_REQUEST: AtomicU64 = AtomicU64::new(1);

/// Route this session's approvals to `client` (`set_tool_approval`).
pub fn route(session_id: &str, client: Client, full_access: Option<bool>) {
    let mut routes = ROUTES.write().unwrap_or_else(|e| e.into_inner());
    let open = routes.remove(session_id).map_or_else(Arc::default, |r| r.2);
    routes.insert(session_id.to_string(), (client, full_access, open));
}

/// Stop routing to `client`; a newer connection's route stays.
pub fn unroute(session_id: &str, client: &Client) {
    let mut routes = ROUTES.write().unwrap_or_else(|e| e.into_inner());
    if let Some(route) = routes.get_mut(session_id)
        && route.0.same_channel(client)
    {
        if Arc::strong_count(&route.2) > 1 {
            refuse(route);
        } else {
            routes.remove(session_id);
        }
    }
}

/// An approval was lost: a closed channel refuses every later one.
fn refuse(route: &mut Route) {
    (route.0, route.1) = (tokio::sync::mpsc::unbounded_channel().0, None);
}

/// A gone `client` lost an approval, so its route refuses; a newer route
/// stays. Of a live client only `unroute` drops approvals, and it refuses then.
fn lost(session_id: &str, client: &Client) {
    let mut routes = ROUTES.write().unwrap_or_else(|e| e.into_inner());
    if let Some(route) = routes.get_mut(session_id)
        && client.is_closed()
        && route.0.same_channel(client)
    {
        refuse(route);
    }
}

pub(crate) fn turn_starts(session_id: &str) {
    let mut routes = ROUTES.write().unwrap_or_else(|e| e.into_inner());
    routes.retain(|id, route| id != session_id || !route.0.is_closed());
}

fn client(session_id: &str) -> Option<Route> {
    ROUTES
        .read()
        .unwrap_or_else(|e| e.into_inner())
        .get(session_id)
        .cloned()
}

async fn ask(
    session_id: &str,
    client: &Client,
    tool_call_id: String,
    tool_name: String,
    input: Value,
) -> Option<bool> {
    let (response_tx, response) = tokio::sync::oneshot::channel();
    let request = ToolApprovalInputRequest {
        request_id: format!(
            "tool-approval-{}",
            NEXT_REQUEST.fetch_add(1, Ordering::Relaxed)
        ),
        tool_call_id,
        tool_name,
        input,
        response_tx,
    };
    if client
        .send(ClientInputRequest::ToolApproval(request))
        .is_err()
    {
        crate::logging::debug("Tool approval client disconnected before receiving the request");
        lost(session_id, client);
        return Some(false);
    }
    match response.await {
        Ok(answer) => answer,
        Err(error) => {
            crate::logging::debug(&format!("Tool approval response cancelled: {error}"));
            lost(session_id, client);
            Some(false)
        }
    }
}

/// Whether the host grants the starting turn full access. No answer means no.
async fn ask_full_access(client: &Client) -> bool {
    let (response_tx, response) = tokio::sync::oneshot::channel();
    let request = ClientInputRequest::FullAccessCheck {
        request_id: format!(
            "full-access-{}",
            NEXT_REQUEST.fetch_add(1, Ordering::Relaxed)
        ),
        response_tx,
    };
    if client.send(request).is_err() {
        return false;
    }
    let answer = tokio::time::timeout(ACCESS_WAIT, response).await;
    if !matches!(answer, Ok(Ok(Some(_)))) {
        crate::logging::warn("The host did not answer a full access check; keeping approvals");
    }
    matches!(answer, Ok(Ok(Some(true))))
}

/// Registry gate, after input transforms and hooks: an agent's gated call
/// waits for the client's answer.
pub(super) async fn admit(
    name: &str,
    input: &Value,
    ctx: &ToolContext,
    custom: bool,
) -> Result<()> {
    if ctx.execution_mode != ToolExecutionMode::AgentTurn
        || !super::policy::requires_client_approval(name, input, custom)
    {
        return Ok(());
    }
    let Some((client, _, _open)) = client(&ctx.session_id) else {
        return Ok(());
    };
    let _held = crate::background::ToolHandoff::hold_current();
    let answer = ask(
        &ctx.session_id,
        &client,
        ctx.tool_call_id.clone(),
        name.to_string(),
        input.clone(),
    )
    .await;
    // `None`: the same as no client routed, which runs unasked.
    anyhow::ensure!(answer != Some(false), "This {name} call was not allowed.");
    Ok(())
}

/// Approver for tools a provider runs itself (Claude Code), while routed. Only
/// `native_tools` providers outside planning use full access, so only they ask.
pub async fn binding(
    session_id: &str,
    planning: bool,
    native_tools: bool,
) -> jcode_provider_core::ToolApprovalBinding {
    let mut binding = jcode_provider_core::ToolApprovalBinding {
        planning,
        ..Default::default()
    };
    if let Some((host, full_access)) = client(session_id).map(|r| (r.0, r.1)) {
        binding.full_access = match full_access {
            Some(full_access) => full_access,
            None => native_tools && !planning && ask_full_access(&host).await,
        };
        let session_id = session_id.to_string();
        binding.approver = Some(Arc::new(move |tool_call_id, tool_name, input| {
            // Resolved per call: the answering connection may have changed.
            let client = client(&session_id);
            let session_id = session_id.clone();
            Box::pin(
                async move { ask(&session_id, &client?.0, tool_call_id, tool_name, input).await },
            )
        }));
    }
    binding
}

#[cfg(test)]
#[path = "client_approval_tests.rs"]
mod tests;
