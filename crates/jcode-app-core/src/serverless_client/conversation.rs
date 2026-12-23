// Purpose: Serialize native message history and check negotiated gateway capabilities.
// Invariants: Preserve roles, attachments and tool boundaries and reject unsupported context before inference.
// Outbound module/file tree:
// crates/jcode-app-core/src/serverless_client/conversation.rs
// ├── crates/jcode-app-core/src/serverless_client.rs
// ├── crates/jcode-app-core/src/serverless_client/conversation/tests.rs
// ├── crates/jcode-base/src/message.rs
// ├── crates/jcode-serverless/src/gateway.rs
// ├── external: anyhow [runtime]
// ├── external: serde_json [runtime]
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-app-core/src/serverless_client/conversation.rs
// ├── crates/jcode-app-core/src/serverless_client.rs
// ├── crates/jcode-app-core/src/serverless_client/bootstrap.rs
// ├── crates/jcode-app-core/src/serverless_client/completion.rs
// ├── crates/jcode-app-core/src/serverless_client/conversation/tests.rs
// ├── crates/jcode-app-core/src/serverless_client/handoff.rs
// ├── crates/jcode-app-core/src/serverless_client/handoff/resume_tests.rs
// ├── crates/jcode-app-core/src/serverless_client/handoff/vault_tests.rs
// ├── crates/jcode-app-core/src/serverless_client/handoff_tests.rs
// ├── crates/jcode-app-core/src/serverless_runtime/conversation/native_history_tests.rs
// └── crates/jcode-app-core/src/serverless_runtime/conversation_part_01.rs
//! Lossless native-message transport, without synthetic role delimiters.

use crate::message::{ContentBlock, Message, Role};
use anyhow::{Result, ensure};
use jcode_serverless::gateway::TurnContext;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum ProgressMode {
    Stream,
    LegacyPoll,
}

/// Old gateways accept unknown JSON fields and would silently drop history.
/// Check on every native turn, including after a runtime downgrade/reconnect.
pub(super) async fn require_context_support(
    gateway_url: &str,
    context: Option<&TurnContext>,
    worker_inference: bool,
) -> Result<ProgressMode> {
    let url = format!("{}/health", gateway_url.trim_end_matches('/'));
    let response = super::build_http_client(gateway_url)?
        .get(&url)
        .timeout(std::time::Duration::from_secs(10))
        .send()
        .await?
        .error_for_status()?;
    let health: serde_json::Value = response.json().await?;
    check_context_support(&health, context, worker_inference)?;
    Ok(
        if health["capabilities"].as_array().is_some_and(|caps| {
            caps.iter()
                .any(|cap| cap == jcode_serverless::gateway::CAP_TURN_STREAM_V1)
        }) {
            ProgressMode::Stream
        } else {
            ProgressMode::LegacyPoll
        },
    )
}

fn check_context_support(
    health: &serde_json::Value,
    context: Option<&TurnContext>,
    worker_inference: bool,
) -> Result<()> {
    let mut required = vec![
        jcode_serverless::gateway::CAP_TURN_CONTEXT_V1,
        jcode_serverless::gateway::CAP_TURN_CANCEL_V1,
    ];
    if worker_inference {
        required.push(jcode_serverless::gateway::CAP_WORKER_INFERENCE_V1);
    }
    if context.is_some_and(|c| c.jarvis.is_some()) {
        required.push(jcode_serverless::gateway::CAP_JARVIS_V1);
    }
    if context.is_some_and(|c| c.worker_handles_tools && !c.worker_owns_loop) {
        required.push(jcode_serverless::gateway::CAP_WORKER_CALLBACKS_V1);
    }
    if context.is_some_and(|c| c.route.is_some()) {
        required.push(jcode_serverless::gateway::CAP_EXACT_ROUTE_V1);
    }
    if context.is_some_and(|c| c.allow_account_failover || c.reasoning_effort.is_some()) {
        required.push(jcode_serverless::gateway::CAP_TURN_CONTROLS_V1);
    }
    if let Some(c) = context
        && c.current_message.iter().chain(&c.history).any(|message| {
            message["content"]
                .as_array()
                .is_some_and(|parts| parts.iter().any(|part| part["type"] == "video"))
        })
    {
        required.push(jcode_serverless::gateway::CAP_VIDEO_INPUT_V1);
    }
    for required in required {
        ensure!(
            health["capabilities"]
                .as_array()
                .is_some_and(|capabilities| {
                    capabilities
                        .iter()
                        .any(|capability| capability.as_str() == Some(required))
                }),
            "Serverless gateway does not support required capability ({required}). Upgrade the runtime before retrying. No inference request was sent."
        );
    }
    Ok(())
}

pub fn prepare_turn(messages: &[Message], system: &str) -> Result<(String, TurnContext)> {
    let (current, history) = messages
        .split_last()
        .ok_or_else(|| anyhow::anyhow!("serverless turn requires a user message"))?;
    ensure!(
        current.role == Role::User,
        "serverless turn must end with a user message"
    );
    // `prompt` remains useful for legacy transcript readers. The executor uses
    // current_message as the authoritative input, including non-text blocks.
    let prompt = current
        .content
        .iter()
        .filter_map(|block| match block {
            ContentBlock::Text { text, .. } => Some(text.as_str()),
            _ => None,
        })
        .collect::<Vec<_>>()
        .join("\n");
    Ok((
        prompt,
        TurnContext {
            jarvis: None,
            worker_owns_loop: false,
            worker_handles_tools: false,
            inference_binding: None,
            feedback_enabled: false,
            supports_inline_html: false,
            submitting_client_env: None,
            route: None,
            allow_account_failover: false,
            allow_model_fallback: None,
            retry_recoverable_rate_limits: false,
            reasoning_effort: None,
            history: history
                .iter()
                .map(serde_json::to_value)
                .collect::<Result<_, _>>()?,
            // Native-agent relay calls use an empty string for "no override".
            // Never accidentally erase the gateway's default system prompt.
            system: (!system.is_empty()).then(|| system.to_string()),
            current_message: Some(serde_json::to_value(current)?),
        },
    ))
}

#[cfg(test)]
mod tests;
