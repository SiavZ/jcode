//! Purpose: Bound swarm detail text and decode swarm task specifications.
/// One-line preview of user or agent text for swarm status, plan progress and
/// event history.
///
/// These previews are echoed to other agents (`swarm status`, `swarm list`),
/// persisted with swarm state and rendered in every attached client, so a
/// credential at the start of a user request must not be copied into them.
pub(in crate::server) fn truncate_detail(text: &str, max_len: usize) -> String {
    // Bound the redaction scan: only the head of the text can reach the
    // preview, and prompts with pasted content can be very large.
    let scan_chars = max_len.saturating_mul(4).saturating_add(64);
    let head = match text.char_indices().nth(scan_chars) {
        Some((end, _)) => &text[..end],
        None => text,
    };
    jcode_swarm_core::truncate_detail(&crate::message::redact_preview_secrets(head), max_len)
}

pub(super) fn parse_swarm_tasks(text: &str) -> Vec<SwarmTaskSpec> {
    if let Ok(tasks) = serde_json::from_str::<Vec<SwarmTaskSpec>>(text) {
        return tasks;
    }

    if let (Some(start), Some(end)) = (text.find('['), text.rfind(']'))
        && start < end
        && let Ok(tasks) = serde_json::from_str::<Vec<SwarmTaskSpec>>(&text[start..=end])
    {
        return tasks;
    }

    Vec::new()
}

use serde::Deserialize;
#[derive(Debug, Deserialize)]
pub(super) struct SwarmTaskSpec {
    pub(super) description: String,
    pub(super) prompt: String,
    #[serde(default)]
    pub(super) subagent_type: Option<String>,
}
