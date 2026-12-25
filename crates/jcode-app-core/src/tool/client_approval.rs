// Purpose: Resolve a session client for gated agent calls and provider approval callbacks.
// Invariants: Unroute only the matching sender, resolve the current client on each request and reject an explicit negative answer.
// Outbound module/file tree:
// crates/jcode-app-core/src/tool/client_approval.rs
// ├── crates/jcode-app-core/src/tool/client_approval_tests.rs
// ├── crates/jcode-app-core/src/tool/mod.rs
// ├── crates/jcode-app-core/src/tool/policy/execution_guard.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-base/src/util.rs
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
use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, LazyLock, RwLock};
use tokio::sync::mpsc::UnboundedSender;

type Client = UnboundedSender<ClientInputRequest>;

/// The answering connection, and whether its host grants full access; `None`
/// asks it at each turn start.
type Host = (Client, Option<bool>);

/// The answering host, one more clone per open approval, and the hosts it took
/// over from: they answer again when it leaves.
type Route = (Client, Option<bool>, Arc<()>, Vec<Host>);

/// More refusals than this drop those of sessions that no longer exist.
const MAX_REFUSALS: usize = 256;

/// How long a turn waits for that answer. The ACP client may first spend 15 s
/// posting the turn's wake to T3, then 3 s on each of two lookups.
const ACCESS_WAIT: std::time::Duration = std::time::Duration::from_secs(25);

/// Session id -> the connection that answers its approvals. Kept apart from
/// the Agent, whose input channel may belong to another attached client.
static ROUTES: LazyLock<RwLock<HashMap<String, Route>>> = LazyLock::new(Default::default);
/// Sessions a host routed, or a person sent a prompt to, in this daemon.
static KNOWN: LazyLock<RwLock<HashSet<String>>> = LazyLock::new(Default::default);
static NEXT_REQUEST: AtomicU64 = AtomicU64::new(1);

/// Notes of a session for a daemon that starts after this one: it has an
/// approval nobody answered (`ROUTES` rules while it has the session) ...
const LOST: &str = "lost-approvals";
/// ... or a host answered its approvals once. That one stays.
const HOSTED: &str = "approval-hosts";

fn note(kind: &str, session_id: &str) -> Result<std::path::PathBuf> {
    anyhow::ensure!(
        !session_id.contains(['/', '\\']),
        "not a session id: {session_id}"
    );
    Ok(crate::storage::jcode_dir()?.join(kind).join(session_id))
}

/// Unreadable counts as noted: it is no permission.
fn noted(kind: &str, session_id: &str) -> bool {
    let noted = note(kind, session_id).and_then(|path| Ok(path.try_exists()?));
    noted.unwrap_or(true)
}

/// Write the note. The caller holds a clone of the route, or its lock, so
/// `forget` does not cross it.
fn remember(kind: &str, session_id: &str) {
    let written = note(kind, session_id).and_then(|path| {
        if path.try_exists()? {
            return Ok(());
        }
        crate::util::run_blocking_io(|| crate::storage::write_bytes(&path, b""))
    });
    if let Err(error) = written {
        crate::logging::warn(&format!(
            "Could not note {session_id} under {kind}: {error:#}"
        ));
    }
}

fn known(session_id: &str) {
    let mut known = KNOWN.write().unwrap_or_else(|e| e.into_inner());
    known.insert(session_id.to_string());
}

/// An earlier daemon left an open approval, or a host that is not back yet.
fn left_by_earlier_daemon(session_id: &str) -> bool {
    let known = KNOWN.read().unwrap_or_else(|e| e.into_inner());
    noted(LOST, session_id) || (!known.contains(session_id) && noted(HOSTED, session_id))
}

fn forget(session_id: &str) {
    let removed = note(LOST, session_id).and_then(|path| match std::fs::remove_file(path) {
        Err(error) if error.kind() != std::io::ErrorKind::NotFound => Err(error.into()),
        _ => Ok(()),
    });
    if let Err(error) = removed {
        crate::logging::warn(&format!(
            "Gated calls of {session_id} stay refused after a restart: {error:#}"
        ));
    }
}

/// Before `client` attaches to a session whose approvals it is going to route:
/// it is asked from now on, after the host that answers already. While the
/// caller keeps the result, a lost `client` counts as lost with an approval open.
#[must_use]
pub fn route_during_setup(session_id: &str, client: Client) -> Arc<()> {
    let mut routes = ROUTES.write().unwrap_or_else(|e| e.into_inner());
    remember(HOSTED, session_id);
    known(session_id);
    let route = routes
        .entry(session_id.to_string())
        .and_modify(|route| route.3.push((client.clone(), None)))
        .or_insert_with(|| (client, None, Arc::default(), vec![]));
    Arc::clone(&route.2)
}

/// Route this session's approvals to `client` (`set_tool_approval`).
pub fn route(session_id: &str, client: Client, full_access: Option<bool>) {
    let mut routes = ROUTES.write().unwrap_or_else(|e| e.into_inner());
    remember(HOSTED, session_id);
    known(session_id);
    let (open, mut older) = match routes.remove(session_id) {
        Some((host, access, open, mut older)) => {
            older.push((host, access));
            (open, older)
        }
        None => Default::default(),
    };
    older.retain(|(host, _)| !host.is_closed() && !host.same_channel(&client));
    if Arc::strong_count(&open) == 1 {
        forget(session_id);
    }
    routes.insert(session_id.to_string(), (client, full_access, open, older));
}

/// Stop routing to `client`; a newer connection's route stays.
pub fn unroute(session_id: &str, client: &Client) {
    let mut routes = ROUTES.write().unwrap_or_else(|e| e.into_inner());
    let Some(route) = routes.get_mut(session_id) else {
        return;
    };
    route.3.retain(|(host, _)| !host.same_channel(client));
    if route.0.same_channel(client) {
        if Arc::strong_count(&route.2) > 1 {
            refuse(route);
            remember(LOST, session_id);
            prune(&mut routes, MAX_REFUSALS, |id| {
                crate::session::session_path(id).is_ok_and(|p| matches!(p.try_exists(), Ok(false)))
            });
        } else {
            fall_back(&mut routes, session_id);
        }
    }
}

/// Give the route to the last host still connected of those before it.
fn fall_back(routes: &mut HashMap<String, Route>, session_id: &str) {
    forget(session_id);
    let Some((_, _, open, mut older)) = routes.remove(session_id) else {
        return;
    };
    older.retain(|(host, _)| !host.is_closed());
    if let Some((host, access)) = older.pop() {
        // Its grant was for an earlier prompt: ask, or take none.
        let access = access.map(|_| false);
        routes.insert(session_id.to_string(), (host, access, open, older));
    }
}

/// Past `max` refusals, drop those of sessions that are `gone`.
fn prune(routes: &mut HashMap<String, Route>, max: usize, gone: impl Fn(&str) -> bool) {
    if routes.values().filter(|route| route.0.is_closed()).count() > max {
        routes.retain(|id, route| !route.0.is_closed() || !gone(id));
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

/// An approval was answered: with no other open, a restart has nothing to refuse.
fn answered(session_id: &str, asked: Route) {
    let routes = ROUTES.write().unwrap_or_else(|e| e.into_inner());
    let open = Arc::downgrade(&asked.2);
    drop(asked);
    if let Some(route) = routes.get(session_id)
        && !route.0.is_closed()
        && std::ptr::eq(Arc::as_ptr(&route.2), open.as_ptr())
        && Arc::strong_count(&route.2) == 1
    {
        forget(session_id);
    }
}

/// A person's prompt starts a turn: that lifts the refusal.
pub fn turn_starts(session_id: &str) {
    known(session_id);
    let mut routes = ROUTES.write().unwrap_or_else(|e| e.into_inner());
    if routes.get(session_id).is_none_or(|r| r.0.is_closed()) {
        fall_back(&mut routes, session_id);
    }
}

/// Whether a host answers this session's approvals, or did before it left. With
/// no client attached the session's gated calls would run unasked.
pub(crate) fn hosted(session_id: &str) -> bool {
    client(session_id).is_some() || noted(HOSTED, session_id)
}

fn client(session_id: &str) -> Option<Route> {
    ROUTES
        .read()
        .unwrap_or_else(|e| e.into_inner())
        .get(session_id)
        .cloned()
        .or_else(|| {
            left_by_earlier_daemon(session_id).then(|| {
                let closed = tokio::sync::mpsc::unbounded_channel().0;
                (closed, None, Arc::default(), vec![])
            })
        })
}

async fn ask(
    session_id: &str,
    route: Route,
    tool_call_id: String,
    tool_name: String,
    input: Value,
) -> Option<bool> {
    let client = route.0.clone();
    remember(LOST, session_id);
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
        lost(session_id, &client);
        return Some(false);
    }
    match response.await {
        Ok(answer) => {
            answered(session_id, route);
            answer
        }
        Err(error) => {
            crate::logging::debug(&format!("Tool approval response cancelled: {error}"));
            lost(session_id, &client);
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
    let Some(route) = client(&ctx.session_id) else {
        return Ok(());
    };
    let client = route.0.clone();
    let _held = crate::background::ToolHandoff::hold_current();
    let answer = ask(
        &ctx.session_id,
        route,
        ctx.tool_call_id.clone(),
        name.to_string(),
        input.clone(),
    )
    .await;
    // `None`: the same as no client routed, which runs unasked.
    // An agent told only "not allowed" cannot tell the user how to go on.
    anyhow::ensure!(
        answer != Some(false) || !client.is_closed(),
        "This {name} call was not allowed: the app that approves this session's tool calls left while a request was open, or has not come back since Jcode restarted. Calls that need approval stay refused until the user sends a new message or that app connects again."
    );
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
            Box::pin(async move { ask(&session_id, client?, tool_call_id, tool_name, input).await })
        }));
    }
    binding
}

#[cfg(test)]
#[path = "client_approval_tests.rs"]
mod tests;
