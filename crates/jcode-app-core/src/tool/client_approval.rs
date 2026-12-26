// Purpose: Resolve a session client for gated agent calls and provider approval callbacks.
// Invariants: Resolve the answering host on each request; with none left, only one that last declared full access, or a person's later prompt, lets a gated call run.
// Outbound module/file tree:
// crates/jcode-app-core/src/tool/client_approval.rs
// ├── crates/jcode-app-core/src/tool/client_approval_host_tests.rs
// ├── crates/jcode-app-core/src/tool/client_approval_notes.rs
// ├── crates/jcode-app-core/src/tool/client_approval_routes.rs
// ├── crates/jcode-app-core/src/tool/client_approval_tests.rs
// ├── crates/jcode-app-core/src/tool/mod.rs
// ├── crates/jcode-app-core/src/tool/policy/execution_guard.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-base/src/util.rs
// ├── crates/jcode-provider-core/src/lib.rs
// ├── external: anyhow [runtime]
// ├── external: chrono [runtime]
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
//! defers leaves the call to the session's own policy. Once no host routes the
//! session, the notes on disk decide: see `client_approval_notes`.
use super::{ClientInputRequest, ToolApprovalInputRequest, ToolContext, ToolExecutionMode};
use anyhow::Result;
use serde_json::Value;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use tokio::sync::Notify;

#[path = "client_approval_notes.rs"]
mod notes;
#[path = "client_approval_routes.rs"]
mod routing;
use notes::exclusive;
pub(crate) use notes::sweep as sweep_notes;
pub(crate) use routing::waits_for_host;
use routing::{Client, Route, read, routes, save_host};
pub use routing::{bound, route, route_during_setup, stop_routing, turn_starts, unroute};

/// How long a turn waits for a host's access, or for a mute bridge's first
/// word. The ACP client may first spend 15 s posting the turn's wake to T3,
/// then 3 s on each of two lookups.
const ACCESS_WAIT: std::time::Duration = std::time::Duration::from_secs(25);

/// Who answers a session may have changed: work kept for that looks again.
static BACK: Notify = Notify::const_new();
static NEXT_REQUEST: AtomicU64 = AtomicU64::new(1);

fn back() {
    BACK.notify_waiters();
    super::ambient::nudge_schedule_runner();
}

async fn until(done: impl Fn() -> bool) {
    loop {
        let back = BACK.notified();
        tokio::pin!(back);
        back.as_mut().enable();
        if done() {
            return;
        }
        back.await;
    }
}

/// Whether a session made at `created` may go on at daemon start, when nobody
/// is there: no host is responsible, or it left full access.
pub(crate) fn runs_alone(session_id: &str, created: chrono::DateTime<chrono::Utc>) -> bool {
    !waits_for_host(session_id)
        && (notes::full(session_id).is_some() || !notes::predates_notes(created))
}

/// Wait until the session's host routes again or a person prompts.
pub(crate) async fn host_or_person(session_id: &str) {
    until(|| !waits_for_host(session_id)).await;
}

/// A bridge from before `routes_tool_approvals` drops what it is asked during
/// its attach. Wait for its first word, or go on without it.
async fn first_word(session_id: &str) {
    let mute = || {
        let routes = read();
        let host = routes.get(session_id).and_then(Route::answering);
        host.is_some_and(|host| host.mute)
    };
    if !mute() {
        return;
    }
    let spoken = until(|| !mute());
    if tokio::time::timeout(ACCESS_WAIT, spoken).await.is_err() {
        routing::drop_mute(session_id);
    }
}

/// An open approval. It ends with an answer, a stopped turn or a lost client.
struct Question {
    session_id: String,
    client: Client,
    open: Option<Arc<()>>,
    answered: bool,
}

impl Drop for Question {
    fn drop(&mut self) {
        exclusive(&self.session_id, || {
            let Some(open) = self.open.take().map(|open| Arc::downgrade(&open)) else {
                return;
            };
            let mut routes = routes();
            // A route without this approval, or none, leaves its note alone.
            let Some(route) = routes
                .get_mut(&self.session_id)
                .filter(|route| std::ptr::eq(Arc::as_ptr(&route.open), open.as_ptr()))
            else {
                return;
            };
            let answering = route.answering();
            if !self.answered
                && self.client.is_closed()
                && answering.is_some_and(|host| host.client.same_channel(&self.client))
            {
                // Of a live client only `unroute` drops approvals, and it refuses then.
                route.refused = true;
            } else if answering.is_some() && Arc::strong_count(&route.open) == 1 {
                drop(routes);
                notes::none_open(&self.session_id);
            }
        });
    }
}

enum Gate {
    /// No host is responsible, or the last one left the session full access.
    Free,
    Ask(Question),
    /// The host is gone, or a note is in the way.
    Refuse(Option<anyhow::Error>),
}

fn gate(session_id: &str) -> Gate {
    exclusive(session_id, || {
        let host = read().get(session_id).and_then(|route| {
            let client = route.answering()?.client.clone();
            Some((client, Arc::clone(&route.open)))
        });
        let Some((client, open)) = host else {
            return match notes::refuse(session_id) {
                Ok(false) => Gate::Free,
                Ok(true) => Gate::Refuse(None),
                Err(error) => Gate::Refuse(Some(error)),
            };
        };
        match notes::asking(session_id) {
            Ok(()) => Gate::Ask(Question {
                session_id: session_id.to_string(),
                client,
                open: Some(open),
                answered: false,
            }),
            Err(error) => Gate::Refuse(Some(error)),
        }
    })
}

/// An agent told only "not allowed" cannot tell the user how to go on.
fn no_host(error: Option<anyhow::Error>) -> anyhow::Error {
    let file = error.map_or(String::new(), |error| {
        format!(" Jcode also {error:#}. Tell the user to repair or delete that file.")
    });
    anyhow::anyhow!(
        "the app that approves this session's tool calls left while a request was open, or does not answer requests now. Calls that need approval stay refused until that app answers them again, which an editor may do only from its next prompt on, or the user sends a new message.{file}"
    )
}

/// The host's answer. `None`: the session's own policy decides, as when no host
/// is responsible. An error: there was nobody to ask.
async fn ask(
    session_id: &str,
    tool_call_id: String,
    tool_name: String,
    input: Value,
) -> Result<Option<bool>> {
    first_word(session_id).await;
    let mut question = match gate(session_id) {
        Gate::Free => return Ok(None),
        Gate::Refuse(error) => return Err(no_host(error)),
        Gate::Ask(question) => question,
    };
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
    let request = ClientInputRequest::ToolApproval(request);
    if question.client.send(request).is_err() {
        crate::logging::debug("Tool approval client disconnected before receiving the request");
        return Err(no_host(None));
    }
    let Ok(answer) = response.await else {
        crate::logging::debug("Tool approval client left without an answer");
        return Err(no_host(None));
    };
    question.answered = true;
    drop(question);
    // A client that stopped routing meanwhile cannot leave the call to a policy.
    if answer.is_none() && waits_for_host(session_id) {
        return Err(no_host(None));
    }
    Ok(answer)
}

/// The access the host names for the starting turn. No answer names none.
async fn ask_full_access(client: &Client) -> Option<bool> {
    let (response_tx, response) = tokio::sync::oneshot::channel();
    let request = ClientInputRequest::FullAccessCheck {
        request_id: format!(
            "full-access-{}",
            NEXT_REQUEST.fetch_add(1, Ordering::Relaxed)
        ),
        response_tx,
    };
    if client.send(request).is_err() {
        crate::logging::debug("The host left before its full access check");
        return None;
    }
    let answer = match tokio::time::timeout(ACCESS_WAIT, response).await {
        Ok(Ok(answer)) => answer,
        // It left, or the time is over.
        Ok(Err(_)) | Err(_) => None,
    };
    if answer.is_none() {
        crate::logging::warn("The host did not answer a full access check; keeping approvals");
    }
    answer
}

/// Note the access `client` just named, unless it does not answer any more.
fn declare(session_id: &str, client: &Client, full: bool) {
    exclusive(session_id, || {
        let mut routes = routes();
        let host = routes.get_mut(session_id).and_then(Route::answering_mut);
        let host = host.filter(|host| host.client.same_channel(client) && host.full.is_some());
        let Some(host) = host else { return };
        host.full = Some(full);
        drop(routes);
        save_host(session_id, full);
    });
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
    let _held = crate::background::ToolHandoff::hold_current();
    let (call, tool) = (ctx.tool_call_id.clone(), name.to_string());
    match ask(&ctx.session_id, call, tool, input.clone()).await {
        Ok(answer) => {
            anyhow::ensure!(answer != Some(false), "This {name} call was not allowed.");
            Ok(())
        }
        Err(reason) => anyhow::bail!("This {name} call was not allowed: {reason:#}"),
    }
}

/// For a provider's turn that nobody has to be asked about: a host may attach
/// while it runs, and answers from then on.
fn later(session_id: &str, planning: bool) -> jcode_provider_core::LaterApprover {
    let (waiting, session_id) = (session_id.to_string(), session_id.to_string());
    jcode_provider_core::LaterApprover {
        arrives: Arc::new(move || {
            let session_id = waiting.clone();
            Box::pin(async move { until(|| routing::answers(&session_id)).await })
        }),
        binding: Arc::new(move || {
            let session_id = session_id.clone();
            Box::pin(async move { binding(&session_id, planning, true).await })
        }),
    }
}

/// Approver for tools a provider runs itself (Claude Code), while a host is
/// responsible. Only `native_tools` providers outside planning use full access,
/// so only they ask.
pub async fn binding(
    session_id: &str,
    planning: bool,
    native_tools: bool,
) -> jcode_provider_core::ToolApprovalBinding {
    let mut binding = jcode_provider_core::ToolApprovalBinding {
        planning,
        ..Default::default()
    };
    if native_tools {
        first_word(session_id).await;
    }
    let host = {
        let routes = read();
        let host = routes.get(session_id).and_then(Route::answering);
        host.map(|host| (host.client.clone(), host.grant))
    };
    match host {
        Some((_, Some(grant))) => binding.full_access = grant,
        Some((client, None)) if native_tools && !planning => {
            let named = ask_full_access(&client).await;
            if let Some(full) = named {
                declare(session_id, &client, full);
            }
            binding.full_access = named == Some(true);
        }
        Some(_) => {}
        None if waits_for_host(session_id) => {}
        None => {
            binding.later = native_tools.then(|| later(session_id, planning));
            return binding;
        }
    }
    let session_id = session_id.to_string();
    binding.approver = Some(Arc::new(move |tool_call_id, tool_name, input| {
        // Resolved per call: the answering connection may have changed.
        let session_id = session_id.clone();
        Box::pin(async move {
            let answer = ask(&session_id, tool_call_id, tool_name, input).await;
            answer.unwrap_or_else(|reason| {
                crate::logging::info(&format!("Refused a call of {session_id}: {reason:#}"));
                Some(false)
            })
        })
    }));
    binding
}

#[cfg(test)]
#[path = "client_approval_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "client_approval_host_tests.rs"]
mod host_tests;
