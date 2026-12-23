// Purpose: Forward human input during a hosted turn and reconcile gateway confirmations.
// Invariants: Preserve queue order and never consume human input using a machine notice.
// Outbound module/file tree:
// crates/jcode-app-core/src/serverless_client/interleaves.rs
// ├── crates/jcode-agent-runtime/src/lib.rs
// ├── crates/jcode-app-core/src/agent.rs
// ├── crates/jcode-app-core/src/serverless_client.rs
// ├── crates/jcode-app-core/src/wait_registry.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/session.rs
// ├── crates/jcode-serverless/src/gateway.rs
// ├── external: reqwest [runtime]
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-app-core/src/serverless_client/interleaves.rs
// ├── crates/jcode-app-core/src/serverless_client.rs
// ├── crates/jcode-app-core/src/serverless_client/completion.rs
// ├── crates/jcode-app-core/src/serverless_client/handoff.rs
// └── crates/jcode-app-core/src/serverless_client/handoff_tests.rs
use super::*;

impl InterleaveForwarder {
    pub(super) fn restore_unconfirmed(&self) {
        let pending = std::mem::take(&mut *self.sent.lock().unwrap_or_else(|e| e.into_inner()));
        self.requeue(pending);
    }
    pub(super) fn new(queue: jcode_agent_runtime::SoftInterruptQueue) -> Self {
        Self {
            queue,
            sent: Default::default(),
        }
    }

    pub(super) fn take_user_message(&self) -> Option<jcode_agent_runtime::SoftInterruptMessage> {
        use jcode_agent_runtime::SoftInterruptSource as S;
        let mut queue = self.queue.lock().unwrap_or_else(|e| e.into_inner());
        let index = queue
            .iter()
            .position(|m| matches!(m.source, S::User | S::JarvisUser))?;
        Some(queue.remove(index))
    }

    fn requeue(&self, messages: Vec<jcode_agent_runtime::SoftInterruptMessage>) {
        if messages.is_empty() {
            return;
        }
        let mut queue = self.queue.lock().unwrap_or_else(|e| e.into_inner());
        let rest = std::mem::take(&mut *queue);
        queue.extend(messages);
        queue.extend(rest);
    }

    /// Mark a forwarded message as injected by the remote loop.
    pub(super) fn confirm(&self, content: &str, display_role: Option<&str>, client_ids: &[String]) {
        use jcode_agent_runtime::SoftInterruptSource as S;
        let source =
            match crate::agent::Agent::relayed_display_role(content, display_role, client_ids) {
                None => S::User,
                Some(crate::session::StoredDisplayRole::JarvisUser) => S::JarvisUser,
                Some(_) => return,
            };
        let mut sent = self.sent.lock().unwrap_or_else(|e| e.into_inner());
        // The remote agent can merge adjacent messages with a blank line.
        // Consume each part only once, including id-less and image-only input.
        let mut remaining = Some(content);
        sent.retain(|m| {
            if display_role.is_some() && m.source != source {
                return true;
            }
            let identified = m.client_id.as_ref().map(|id| client_ids.contains(id));
            if identified == Some(false) && (display_role.is_some() || !client_ids.is_empty()) {
                return true;
            }
            if let Some(suffix) = remaining.and_then(|s| s.strip_prefix(&m.content)) {
                if suffix.is_empty() {
                    remaining = None;
                    return false;
                }
                if let Some(rest) = suffix.strip_prefix("\n\n") {
                    remaining = Some(rest);
                    return false;
                }
            }
            identified != Some(true)
        });
    }

    /// Forward queued messages until the gateway refuses one (turn finished
    /// or a gateway without interleave support), then return.
    pub(super) async fn run(
        &self,
        client: &reqwest::Client,
        gateway_url: &str,
        session_id: &str,
        grant: &str,
        turn_id: &str,
    ) {
        let url = format!(
            "{}/v1/sessions/{session_id}/turns/{turn_id}/interleave",
            gateway_url.trim_end_matches('/')
        );
        loop {
            // Subscribe before inspecting the queue. This also drains input
            // queued before the turn started or while it was handing off.
            let arrived = crate::wait_registry::user_input_arrived(session_id);
            while let Some(message) = self.take_user_message() {
                let request = client
                    .post(&url)
                    .header(GRANT_HEADER, grant)
                    .timeout(Duration::from_secs(10))
                    .json(&jcode_serverless::gateway::InterleaveRequest {
                        content: message.content.clone(),
                        display_role: Some(
                            if message.source
                                == jcode_agent_runtime::SoftInterruptSource::JarvisUser
                            {
                                "jarvis_user".into()
                            } else {
                                "user".into()
                            },
                        ),
                        images: message.images.clone(),
                        client_id: message.client_id.clone(),
                    });
                // A handoff may drop this future during send. Track the message
                // before awaiting, leaving later messages in the local queue.
                let content_bytes = message.content.len();
                self.sent
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .push(message);
                let response = request.send().await;
                let accepted = matches!(&response, Ok(r) if r.status().is_success());
                if !accepted {
                    crate::logging::info(&format!(
                        "SERVERLESS_INTERLEAVE_REJECTED status={:?}; falling back to next turn",
                        response.as_ref().map(|r| r.status())
                    ));
                    return;
                }
                crate::logging::info(&format!(
                    "SERVERLESS_INTERLEAVE_FORWARDED content_bytes={content_bytes}"
                ));
            }
            arrived.await;
        }
    }
}
