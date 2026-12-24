// Purpose: Track provider handles and assemble session activity, credential and reload facts for history and state requests.
// Invariants: Retain weak handles only, gate OAuth email on consent and credentials and leave recovery directives pending until acceptance.
// Outbound module/file tree:
// crates/jcode-app-core/src/server/client_state.rs
// ├── crates/jcode-app-core/src/agent.rs
// ├── crates/jcode-app-core/src/server.rs
// ├── crates/jcode-app-core/src/server/client_session.rs
// ├── crates/jcode-app-core/src/server/client_state/catalog.rs
// ├── crates/jcode-app-core/src/server/client_state/history.rs
// ├── crates/jcode-app-core/src/server/client_state/history_window.rs
// ├── crates/jcode-app-core/src/server/client_state/live_history.rs
// ├── crates/jcode-app-core/src/server/client_state_tests.rs
// ├── crates/jcode-app-core/src/server/debug/clients.rs
// ├── crates/jcode-app-core/src/server/history_paging.rs
// ├── crates/jcode-app-core/src/server/history_provider_label.rs
// ├── crates/jcode-app-core/src/server/history_provider_tests.rs
// ├── crates/jcode-app-core/src/server/history_serving.rs
// ├── crates/jcode-app-core/src/server/history_timing.rs
// ├── crates/jcode-app-core/src/server/model_refresh.rs
// ├── crates/jcode-app-core/src/server/reload.rs
// ├── crates/jcode-app-core/src/server/reload_recovery.rs
// ├── crates/jcode-app-core/src/server/reload_state.rs
// ├── crates/jcode-app-core/src/server/util.rs
// ├── crates/jcode-app-core/src/tool/selfdev/mod.rs
// ├── crates/jcode-app-core/src/turn_cancel_registry.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/provider/mod.rs
// ├── crates/jcode-base/src/session.rs
// ├── crates/jcode-base/src/transport/mod.rs
// ├── crates/jcode-message-types/src/lib.rs
// ├── crates/jcode-protocol/src/lib.rs
// ├── crates/jcode-provider-core/src/lib.rs
// ├── crates/jcode-telemetry-core/src/consent.rs
// ├── external: anyhow [runtime]
// ├── external: serde_json [runtime]
// ├── external: std [runtime]
// └── external: tokio [runtime]
// Inbound consuming file tree:
// crates/jcode-app-core/src/server/client_state.rs
// ├── crates/jcode-app-core/src/server.rs
// ├── crates/jcode-app-core/src/server/account_startup_control.rs
// ├── crates/jcode-app-core/src/server/client_checkpoint.rs
// ├── crates/jcode-app-core/src/server/client_lifecycle.rs
// ├── crates/jcode-app-core/src/server/client_lifecycle_startup.rs
// ├── crates/jcode-app-core/src/server/client_lifecycle_state.rs
// ├── crates/jcode-app-core/src/server/client_session/restore.rs
// ├── crates/jcode-app-core/src/server/client_session/resume.rs
// ├── crates/jcode-app-core/src/server/client_state/catalog.rs
// ├── crates/jcode-app-core/src/server/client_state/history.rs
// ├── crates/jcode-app-core/src/server/client_state/live_history.rs
// ├── crates/jcode-app-core/src/server/client_state_tests.rs
// ├── crates/jcode-app-core/src/server/client_state_tests/account_pins.rs
// ├── crates/jcode-app-core/src/server/client_state_tests/discovery.rs
// ├── crates/jcode-app-core/src/server/client_state_tests/history_snapshot.rs
// ├── crates/jcode-app-core/src/server/client_state_tests/recovery.rs
// ├── crates/jcode-app-core/src/server/headless.rs
// ├── crates/jcode-app-core/src/server/headless_recovery.rs
// ├── crates/jcode-app-core/src/server/headless_recovery_tests/reconnect.rs
// ├── crates/jcode-app-core/src/server/model_refresh.rs
// ├── crates/jcode-app-core/src/server/provider_control_model_events.rs
// ├── crates/jcode-app-core/src/server/turn_failover.rs
// └── crates/jcode-app-core/src/server/worker_revive.rs
pub(super) use super::model_refresh::spawn_model_prefetch_update;
use super::{ClientConnectionInfo, SessionAgents, server_has_newer_binary};
use crate::agent::Agent;
use crate::message::ContentBlock;
use crate::protocol::{
    HistoryMessage, ServerEvent, SessionActivitySnapshot, TokenUsageTotals, encode_event,
};
use crate::provider::Provider;
use crate::session::{Session, SessionStatus};
use crate::transport::WriteHalf;
use anyhow::Result;
use std::collections::{BTreeMap, HashMap};
use std::sync::{Arc, LazyLock, Mutex as StdMutex};
use std::time::{Duration, Instant};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum HistoryPayloadMode {
    Full,
}
use tokio::io::AsyncWriteExt;
use tokio::sync::{Mutex, RwLock};

const RELOAD_RESTORE_MARKER_MAX_AGE: Duration = Duration::from_secs(60);

/// Provider handle of each shared agent, readable without the agent lock.
/// An agent's provider is fixed at construction, so this never goes stale.
/// Keyed by the agent's `Arc` address, checked against a `Weak` so a reused
/// address never matches a dead agent. The provider is held weakly too: the
/// agent owns it, so a closed session's provider is freed with the agent.
type AgentProviderEntry = (std::sync::Weak<Mutex<Agent>>, std::sync::Weak<dyn Provider>);
static AGENT_PROVIDERS: LazyLock<StdMutex<HashMap<usize, AgentProviderEntry>>> =
    LazyLock::new(|| StdMutex::new(HashMap::new()));

fn prune_agent_providers(map: &mut HashMap<usize, AgentProviderEntry>) {
    map.retain(|_, (agent, provider)| agent.strong_count() > 0 && provider.strong_count() > 0);
}

/// Record the provider an agent streams with. Call wherever a shared agent is built.
pub(crate) fn register_agent_provider(agent: &Arc<Mutex<Agent>>, provider: Arc<dyn Provider>) {
    let mut map = AGENT_PROVIDERS.lock().unwrap_or_else(|e| e.into_inner());
    prune_agent_providers(&mut map);
    map.insert(
        Arc::as_ptr(agent) as usize,
        (Arc::downgrade(agent), Arc::downgrade(&provider)),
    );
}

/// The provider `agent` streams with, without taking the agent lock.
pub(crate) fn agent_provider(agent: &Arc<Mutex<Agent>>) -> Option<Arc<dyn Provider>> {
    let mut map = AGENT_PROVIDERS.lock().unwrap_or_else(|e| e.into_inner());
    prune_agent_providers(&mut map);
    map.get(&(Arc::as_ptr(agent) as usize))
        .filter(|(weak, _)| weak.upgrade().is_some_and(|live| Arc::ptr_eq(&live, agent)))
        .and_then(|(_, provider)| provider.upgrade())
}

// An update hint makes the TUI defer applying History and request a forced
// reload before attach. A new window must be able to join a busy daemon.
fn advertise_reload() -> bool {
    !super::reload::hosted_reload_busy() && server_has_newer_binary()
}

#[path = "history_timing.rs"]
mod history_timing;
use history_timing::Timing;
pub(super) use history_timing::send_resume_todos;

/// Do not probe any identity until telemetry is enabled. Only the provider
/// may identify its effective OAuth credential. An API-key route must not expose the email
/// of an unrelated saved subscription account.
pub(crate) fn provider_oauth_email(
    provider: &dyn Provider,
) -> Option<crate::protocol::ProviderOAuthEmail> {
    selected_provider_oauth_email(provider, crate::telemetry::is_enabled(), || {
        provider.active_oauth_account_email()
    })
}

fn selected_provider_oauth_email(
    provider: &dyn Provider,
    telemetry_enabled: bool,
    resolve: impl FnOnce() -> Option<String>,
) -> Option<crate::protocol::ProviderOAuthEmail> {
    if !telemetry_enabled
        || provider.active_resolved_credential()
            == Some(jcode_provider_core::ResolvedCredential::ApiKey)
    {
        return None;
    }
    // The provider owns the effective credential snapshot, including unbound
    // active OAuth and account failover. Never substitute a global login here.
    resolve().map(crate::protocol::ProviderOAuthEmail::new)
}

fn optional_token_usage_totals(totals: TokenUsageTotals) -> Option<TokenUsageTotals> {
    totals.has_history().then_some(totals)
}

fn optional_total_tokens(totals: TokenUsageTotals) -> Option<(u64, u64)> {
    Some((totals.prompt_tokens()?, totals.output_tokens))
}

#[path = "history_provider_label.rs"]
mod history_provider_label;
use history_provider_label::*;
#[path = "history_serving.rs"]
mod history_serving;
use history_serving::{busy_provider, snapshot_model, write_history_snapshot};

pub(super) async fn handle_get_state(
    id: u64,
    client_session_id: &str,
    client_is_processing: bool,
    pending_soft_interrupts: usize,
    sessions: &SessionAgents,
    writer: &Arc<Mutex<WriteHalf>>,
) -> Result<()> {
    let session_count = {
        let sessions_guard = sessions.read().await;
        sessions_guard.len()
    };

    write_event(
        writer,
        &ServerEvent::State {
            id,
            session_id: client_session_id.to_string(),
            message_count: session_count,
            is_processing: client_is_processing
                || crate::turn_cancel_registry::has_active_turn(client_session_id),
            pending_soft_interrupts: Some(pending_soft_interrupts),
        },
    )
    .await
}

mod catalog;
mod history;
mod history_window;
mod live_history;
pub(super) use catalog::handle_get_model_catalog;
pub(super) use history::handle_get_history;
pub(super) use history_window::{
    apply_history_base, apply_history_images_base, recent_history_window,
};
use history_window::{apply_recent_history_base, rendered_to_history_message};
use live_history::send_history_with_guard;

#[path = "history_paging.rs"]
mod history_paging;
pub(super) use history_paging::handle_get_compacted_history;

#[cfg(test)]
fn history_reload_recovery_snapshot(
    session_id: &str,
    was_interrupted: Option<bool>,
) -> Option<crate::protocol::ReloadRecoverySnapshot> {
    history_reload_recovery_snapshot_with(session_id, was_interrupted, || {
        infer_persisted_session_interrupted_by_reload(session_id)
    })
}

fn history_reload_recovery_snapshot_with(
    session_id: &str,
    was_interrupted: Option<bool>,
    infer_interrupted: impl FnOnce() -> bool,
) -> Option<crate::protocol::ReloadRecoverySnapshot> {
    let recovery_start = Instant::now();
    let pending = super::reload_recovery::pending_directive_for_session(session_id);
    let pending_ms = recovery_start.elapsed().as_millis();
    let mut inherited = false;
    match pending {
        Ok(Some(directive)) => {
            crate::logging::info(&format!(
                "history_reload_recovery_snapshot: attaching server-owned recovery intent for session={} without marking delivered",
                session_id
            ));
            return Some(directive);
        }
        Ok(None) => {
            // A consumed durable intent is authoritative over leftover reload
            // context and interruption markers. A new intent replaces it.
            if let Ok(Some(record)) = super::reload_recovery::peek_for_session(session_id) {
                if !record.from_previous_daemon {
                    return record.accepted_answer();
                }
                inherited = true;
            }
        }
        Err(err) => crate::logging::warn(&format!(
            "history_reload_recovery_snapshot: failed to read server-owned recovery intent for session={}: {}",
            session_id, err
        )),
    }

    let t = Instant::now();
    let reload_ctx = crate::tool::selfdev::ReloadContext::peek_for_session(session_id)
        .ok()
        .flatten();
    let peek_ms = t.elapsed().as_millis();
    let inferred_interrupted = was_interrupted.unwrap_or_else(infer_interrupted);
    let t = Instant::now();
    let directive = crate::tool::selfdev::ReloadContext::recovery_directive_for_session(
        session_id,
        reload_ctx.as_ref(),
        inferred_interrupted,
        None,
    );
    crate::logging::info(&format!(
        "[TIMING] history_recovery: session={}, pending={}ms, peek={}ms, directive={}ms",
        session_id,
        pending_ms,
        peek_ms,
        t.elapsed().as_millis()
    ));
    crate::logging::info(&format!(
        "history_reload_recovery_snapshot: session={} explicit_was_interrupted={:?} inferred_was_interrupted={} has_reload_ctx={} directive={}",
        session_id,
        was_interrupted,
        inferred_interrupted,
        reload_ctx.is_some(),
        directive.is_some()
    ));
    if inherited && directive.is_some() {
        super::reload_recovery::forget_inherited(session_id);
    }
    directive
}

fn persisted_session_has_reload_interruption_marker(session: &Session) -> bool {
    let Some(last) = session.messages.last() else {
        return false;
    };

    last.content.iter().any(|block| match block {
        ContentBlock::Text { text, .. } => {
            text.ends_with("[generation interrupted - server reloading]")
        }
        ContentBlock::ToolResult {
            content, is_error, ..
        } => {
            content == "Reload initiated. Process restarting..."
                || (is_error.unwrap_or(false)
                    && (content.contains("interrupted by server reload")
                        || content.contains("Skipped - server reloading")))
        }
        _ => false,
    })
}

#[cfg(test)]
fn infer_persisted_session_interrupted_by_reload(session_id: &str) -> bool {
    let session = match Session::load_for_remote_startup(session_id)
        .or_else(|_| Session::load_startup_stub(session_id))
    {
        Ok(session) => session,
        Err(err) => {
            crate::logging::warn(&format!(
                "history_reload_recovery_snapshot: could not inspect persisted session {} for reload interruption fallback: {}",
                session_id, err
            ));
            return false;
        }
    };

    session_interrupted_by_reload(&session)
}

fn session_interrupted_by_reload(session: &Session) -> bool {
    let session_id = session.id.as_str();
    let marker_active = crate::server::reload_marker_active(RELOAD_RESTORE_MARKER_MAX_AGE);
    let pending_turn =
        super::client_session::pending_at_reload(session_id, session.messages.last());
    let interrupted = matches!(session.status, SessionStatus::Crashed { .. })
        || (matches!(session.status, SessionStatus::Active) && pending_turn && marker_active)
        || (matches!(session.status, SessionStatus::Closed) && pending_turn && marker_active)
        || persisted_session_has_reload_interruption_marker(session);

    crate::logging::info(&format!(
        "history_reload_recovery_snapshot: fallback inspect session={} status={} pending_turn={} marker_active={} interrupted={}",
        session_id,
        session.status.display(),
        pending_turn,
        marker_active,
        interrupted
    ));

    interrupted
}

pub(super) async fn session_activity_snapshot(
    client_connections: &Arc<RwLock<HashMap<String, ClientConnectionInfo>>>,
    session_id: &str,
    fallback_processing: bool,
) -> Option<SessionActivitySnapshot> {
    let snapshot = {
        let connections = client_connections.read().await;
        let mut processing_without_tool = false;
        let mut tool_name = None;
        for info in connections.values() {
            if info.session_id != session_id || !info.is_processing {
                continue;
            }
            if let Some(current_tool_name) = info.current_tool_name.clone() {
                tool_name = Some(current_tool_name);
                break;
            }
            processing_without_tool = true;
        }

        tool_name
            .map(|current_tool_name| SessionActivitySnapshot {
                is_processing: true,
                current_tool_name: Some(current_tool_name),
            })
            .or_else(|| {
                processing_without_tool.then_some(SessionActivitySnapshot {
                    is_processing: true,
                    current_tool_name: None,
                })
            })
    };

    snapshot.or_else(|| {
        (fallback_processing || crate::turn_cancel_registry::has_active_turn(session_id)).then_some(
            SessionActivitySnapshot {
                is_processing: true,
                current_tool_name: None,
            },
        )
    })
}

async fn write_event(writer: &Arc<Mutex<WriteHalf>>, event: &ServerEvent) -> Result<()> {
    // Serialize straight to bytes with the same framing as encode_event
    // (JSON body, "{}" on serialize failure, trailing newline) and drop the
    // buffer as soon as the bytes are written so the serialized copy does not
    // outlive the socket write.
    let mut buf = serde_json::to_vec(event).unwrap_or_else(|_| b"{}".to_vec());
    buf.push(b'\n');
    let mut writer = writer.lock().await;
    writer.write_all(&buf).await?;
    drop(buf);
    Ok(())
}

#[cfg(test)]
#[path = "history_provider_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "client_state_tests.rs"]
mod client_state_tests;
