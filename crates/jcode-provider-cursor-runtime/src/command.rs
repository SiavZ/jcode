// Purpose: Resolve direct credentials and start a turn with the available model catalog.
// Invariants: Bound the cold catalog lookup and retry only a rejected login once with the same stream and tool receiver.
// Outbound module/file tree:
// crates/jcode-provider-cursor-runtime/src/command.rs
// ├── crates/jcode-base/src/auth/cursor.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-message-types/src/lib.rs
// ├── crates/jcode-provider-core/src/lib.rs
// ├── crates/jcode-provider-cursor-runtime/src/agent_transport.rs
// ├── crates/jcode-provider-cursor-runtime/src/catalog.rs
// ├── external: anyhow [runtime]
// ├── external: reqwest [runtime]
// └── external: tokio [runtime]
// Inbound consuming file tree:
// crates/jcode-provider-cursor-runtime/src/command.rs
// └── crates/jcode-provider-cursor-runtime/src/lib.rs
use crate::catalog::fetch_agent_models;
use anyhow::{Context, Result};
use jcode_base::auth::cursor as cursor_auth;
use jcode_message_types::{StreamEvent, ToolDefinition};
use jcode_provider_core::NativeToolResult;
use tokio::sync::mpsc;

#[allow(clippy::too_many_arguments)]
pub(super) async fn run_native_text_command(
    client: reqwest::Client,
    tx: mpsc::Sender<Result<StreamEvent>>,
    prompt: &str,
    model: &str,
    fast_override: Option<bool>,
    model_catalog: &[String],
    _account_label: Option<&str>,
    resume_session_id: Option<&str>,
    stream_uuid: &str,
    tools: &[ToolDefinition],
    system: &str,
    mut tool_result_rx: mpsc::Receiver<NativeToolResult>,
) -> Result<()> {
    let tokens = cursor_auth::resolve_direct_tokens(&client).await?;

    // Cursor rejects some bare base ids (`grok-4.6`, `claude-opus-5-5`) and only
    // serves the exact ids in its catalog, so model resolution needs it. The
    // catalog is normally prefetched in the background, but a first turn can
    // race that. Fetch it inline (bounded) when we have nothing yet.
    let fetched_catalog;
    let model_catalog = if model_catalog.is_empty() {
        fetched_catalog = match tokio::time::timeout(
            std::time::Duration::from_secs(5),
            fetch_agent_models(&client, &tokens.access_token),
        )
        .await
        {
            Ok(Ok(models)) => models,
            Ok(Err(_)) => {
                jcode_base::logging::warn(
                    "Cursor catalog lookup failed, continuing with fallback model IDs",
                );
                Vec::new()
            }
            Err(_) => {
                jcode_base::logging::warn(
                    "Cursor catalog lookup timed out, continuing with fallback model IDs",
                );
                Vec::new()
            }
        };
        fetched_catalog.as_slice()
    } else {
        model_catalog
    };

    // The current Cursor agent transport (`agent.v1.AgentService/Run`) is a
    // paced bidirectional Connect/HTTP2 stream. The old
    // `ChatService/StreamUnifiedChatWithTools` endpoint was decommissioned for
    // API-key / CLI tokens and now returns "Update Required"/payment errors.
    let first_result = crate::agent_transport::run_agent_turn(
        &tokens.access_token,
        prompt,
        model,
        fast_override,
        model_catalog,
        resume_session_id,
        stream_uuid,
        tools,
        system,
        &mut tool_result_rx,
        tx.clone(),
    )
    .await;

    match first_result {
        Ok(()) => Ok(()),
        Err(err) if !tx.is_closed() && err.is::<crate::agent_transport::PreAcceptanceAuth>() => {
            let refreshed = cursor_auth::refresh_resolved_tokens(&client, &tokens)
                .await
                .with_context(|| {
                    format!("Cursor token was rejected and refresh also failed after: {err:#}")
                })?;
            crate::agent_transport::run_agent_turn(
                &refreshed.access_token,
                prompt,
                model,
                fast_override,
                model_catalog,
                resume_session_id,
                stream_uuid,
                tools,
                system,
                &mut tool_result_rx,
                tx,
            )
            .await
        }
        Err(err) => Err(err),
    }
}
