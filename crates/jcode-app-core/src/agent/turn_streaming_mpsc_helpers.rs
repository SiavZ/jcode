// Purpose: Partition completed remote tool rounds and publish request and serving route identity.
// Invariants: Retain pending calls and associate each result with its originating tool ID.
// Outbound module/file tree:
// crates/jcode-app-core/src/agent/turn_streaming_mpsc_helpers.rs
// ├── crates/jcode-app-core/src/agent.rs
// ├── crates/jcode-app-core/src/agent/provider/accounts.rs
// ├── crates/jcode-app-core/src/agent/provider/selection.rs
// ├── crates/jcode-app-core/src/agent/tools.rs
// ├── crates/jcode-app-core/src/server.rs
// ├── crates/jcode-app-core/src/stream_batching.rs
// ├── crates/jcode-app-core/src/tool/mod.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/message.rs
// ├── crates/jcode-base/src/protocol.rs
// ├── crates/jcode-base/src/provider/mod.rs
// ├── crates/jcode-provider-core/src/lib.rs
// ├── external: std [runtime]
// └── external: tokio [runtime]
// Inbound consuming file tree:
// crates/jcode-app-core/src/agent/turn_streaming_mpsc_helpers.rs
// ├── crates/jcode-app-core/src/agent/relayed_round_tests.rs
// ├── crates/jcode-app-core/src/agent/streaming.rs
// ├── crates/jcode-app-core/src/agent/turn_streaming_mpsc.rs
// └── crates/jcode-app-core/src/agent/turn_streaming_mpsc/driver.rs
use crate::agent::{Agent, cap_sdk_tool_content_for_history, tool_output_to_content_blocks};
use crate::logging;
use crate::message::{ContentBlock, ToolCall};
use crate::protocol::ServerEvent;
use tokio::sync::mpsc;

/// Split off the remote tool round that has finished: the assistant text and
/// tool_use blocks whose results arrived, plus the matching tool_result
/// message. Tools still running stay in `tool_calls`.
pub fn take_relayed_round(
    text: &mut String,
    tool_calls: &mut Vec<ToolCall>,
    results: &mut std::collections::HashMap<String, (String, bool)>,
    mut attach: impl FnMut(&ToolCall, &mut crate::tool::ToolOutput),
) -> Option<(Vec<ContentBlock>, Vec<ContentBlock>)> {
    if results.is_empty() || !tool_calls.iter().any(|tc| results.contains_key(&tc.id)) {
        return None;
    }
    let (done, pending): (Vec<ToolCall>, Vec<ToolCall>) = std::mem::take(tool_calls)
        .into_iter()
        .partition(|tc| results.contains_key(&tc.id));
    *tool_calls = pending;
    let mut assistant = Vec::new();
    if !text.trim().is_empty() {
        assistant.push(ContentBlock::Text {
            text: std::mem::take(text),
            cache_control: None,
        });
    }
    text.clear();
    let mut user = Vec::new();
    for tc in &done {
        assistant.push(tc.to_tool_use_block());
        let (content, is_error) = results.remove(&tc.id)?;
        let content = cap_sdk_tool_content_for_history(&tc.name, content);
        if is_error {
            user.push(ContentBlock::ToolResult {
                tool_use_id: tc.id.clone(),
                content,
                is_error: Some(true),
            });
        } else {
            let mut output = crate::tool::ToolOutput::new(content);
            attach(tc, &mut output);
            user.extend(tool_output_to_content_blocks(tc.id.clone(), output));
        }
    }
    Some((assistant, user))
}

impl Agent {
    pub(super) async fn publish_starting_account_notices(
        &mut self,
        event_tx: &mpsc::UnboundedSender<ServerEvent>,
    ) {
        // Pins restore dropped (account removed or relabeled) not yet announced.
        for notice in self.take_account_notices() {
            if event_tx.send(notice).is_err() {
                logging::debug("Account notice receiver disconnected");
            }
        }
        // Return to the preferred account after its reset, at turn start only.
        self.return_account_home_at_turn_start(Some(event_tx)).await;
    }
}

// Hash the whole system prompt, not only the static block.
// Providers place the dynamic block ahead of the transcript (in
// the system param or right after the latest user prompt), so a
// change there is a harness-caused miss and must be attributed.
// These vectors are only needed to build the cache telemetry event.
// Explicitly release their deeply cloned transcript strings before
// waiting for the provider stream.
pub(super) fn cache_system_signature<'a>(
    static_part: &'a str,
    dynamic_part: &str,
) -> std::borrow::Cow<'a, str> {
    if dynamic_part.is_empty() {
        std::borrow::Cow::Borrowed(static_part)
    } else {
        std::borrow::Cow::Owned(format!("{static_part}\n\n{dynamic_part}"))
    }
}

pub(super) struct RequestRoute {
    pub(super) model_at_request_start: String,
    pub(super) provider_at_request_start: String,
    pub(super) credential_at_request_start: Option<jcode_provider_core::ResolvedCredential>,
    pub(super) oauth_email_at_request_start: Option<crate::protocol::ProviderOAuthEmail>,
    pub(super) oauth_account_label_at_request_start: Option<String>,
}

impl Agent {
    pub(super) fn sync_request_route(
        &mut self,
        event_tx: &crate::stream_batching::BatchingSender,
        route: &RequestRoute,
    ) {
        self.sync_route_change_after_stream(
            event_tx.raw(),
            &route.model_at_request_start,
            &route.provider_at_request_start,
            &route.credential_at_request_start,
            &route.oauth_email_at_request_start,
            &route.oauth_account_label_at_request_start,
        );
    }

    /// Announce the serving account during a stream: a hosted turn can span
    /// many inferences. Record what clients were told, so the end-of-stream
    /// sync only repeats a later change.
    pub(super) fn publish_serving_identity(
        &self,
        event_tx: &crate::stream_batching::BatchingSender,
        route: &mut RequestRoute,
        only_if_changed: bool,
    ) {
        let credential = self.provider.active_resolved_credential();
        let label = self.provider.serving_oauth_account_label();
        let email = crate::server::provider_oauth_email(self.provider.as_ref());
        if only_if_changed
            && credential == route.credential_at_request_start
            && label == route.oauth_account_label_at_request_start
            && email == route.oauth_email_at_request_start
        {
            return;
        }
        route.credential_at_request_start = credential;
        route.oauth_account_label_at_request_start = label.clone();
        route.oauth_email_at_request_start = email.clone();
        if event_tx
            .send(ServerEvent::ModelChanged {
                route_selection: None,
                id: 0,
                model: self.provider.model(),
                provider_name: Some(self.provider.display_name()),
                context_window: Some(self.provider.context_window() as u64),
                error: None,
                resolved_credential: credential,
                provider_oauth_email: email,
                provider_oauth_account_label: label,
                reasoning_effort: self.provider.reasoning_effort(),
            })
            .is_err()
        {
            logging::debug("Client disconnected before the serving identity update");
        }
    }
}
