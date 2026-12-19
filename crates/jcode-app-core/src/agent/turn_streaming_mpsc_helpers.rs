use super::*;
/// Split off the remote tool round that has finished: the assistant text and
/// tool_use blocks whose results arrived, plus the matching tool_result
/// message. Tools still running stay in `tool_calls`.
pub(in crate::agent) fn take_relayed_round(
    text: &mut String,
    tool_calls: &mut Vec<ToolCall>,
    results: &mut std::collections::HashMap<String, (String, bool)>,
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
        user.push(ContentBlock::ToolResult {
            tool_use_id: tc.id.clone(),
            content,
            is_error: is_error.then_some(true),
        });
    }
    Some((assistant, user))
}

impl Agent {
    pub(super) fn publish_starting_account_notices(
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
        self.return_account_home_at_turn_start(Some(event_tx));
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

impl Agent {
    pub(super) fn record_relayed_rounds(
        &mut self,
        text_content: &mut String,
        tool_calls: &mut Vec<ToolCall>,
        sdk_tool_results: &mut std::collections::HashMap<String, (String, bool)>,
        relayed_rounds: &mut Vec<(Vec<ContentBlock>, Vec<ContentBlock>)>,
    ) {
        if let Some(round) = take_relayed_round(text_content, tool_calls, sdk_tool_results) {
            relayed_rounds.push(round);
        }
        for (assistant, results) in relayed_rounds.drain(..) {
            self.add_message(Role::Assistant, assistant);
            self.add_message(Role::User, results);
        }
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
}
