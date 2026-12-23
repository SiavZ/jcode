// Purpose: Represent swarm members and build task labels, message previews, output tails and completion notifications.
// Invariants: Round-trip unknown role and lifecycle strings and preserve UTF-8 boundaries when shortening output.
// Outbound module/file tree:
// crates/jcode-swarm-core/src/lib.rs
// ├── crates/jcode-plan/src/lib.rs
// ├── crates/jcode-swarm-core/src/channels.rs
// ├── crates/jcode-swarm-core/src/tests.rs
// ├── external: serde [runtime]
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-swarm-core/src/lib.rs
// ├── crates/jcode-app-core/src/agent/status.rs
// ├── crates/jcode-app-core/src/agent/status/output_tail_tests.rs
// ├── crates/jcode-app-core/src/server.rs
// ├── crates/jcode-app-core/src/server/client_comm_channels.rs
// ├── crates/jcode-app-core/src/server/client_comm_message.rs
// ├── crates/jcode-app-core/src/server/client_lightweight_control.rs
// ├── crates/jcode-app-core/src/server/comm_plan.rs
// ├── crates/jcode-app-core/src/server/comm_plan/proposal.rs
// ├── crates/jcode-app-core/src/server/comm_session/coordination.rs
// ├── crates/jcode-app-core/src/server/comm_session_tests/admission.rs
// ├── crates/jcode-app-core/src/server/group_transfer_tests.rs
// ├── crates/jcode-app-core/src/server/idle_hibernation.rs
// ├── crates/jcode-app-core/src/server/lightweight_work.rs
// ├── crates/jcode-app-core/src/server/state/swarm.rs
// ├── crates/jcode-app-core/src/server/swarm.rs
// ├── crates/jcode-app-core/src/server/swarm_persistence.rs
// ├── crates/jcode-app-core/src/server/swarm_persistence/recovery.rs
// ├── crates/jcode-app-core/src/server/swarm_persistence_status_tests.rs
// ├── crates/jcode-app-core/src/server/swarm_status.rs
// ├── crates/jcode-app-core/src/server/swarm_tests.rs
// ├── crates/jcode-app-core/src/server/swarm_text.rs
// ├── crates/jcode-app-core/src/server/swarm_todo_link.rs
// ├── crates/jcode-app-core/src/server/usage_limit_resume_restore_tests.rs
// ├── crates/jcode-app-core/src/tool/communicate.rs
// ├── crates/jcode-app-core/src/tool/communicate/messaging.rs
// ├── crates/jcode-app-core/src/tool/communicate/status.rs
// ├── crates/jcode-app-core/src/tool/communicate/workers.rs
// └── crates/jcode-swarm-core/src/tests.rs
#![deny(unsafe_code)]
use jcode_plan::PlanItem;
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use std::borrow::Cow;
use std::path::PathBuf;

mod channels;
pub use channels::ChannelIndex;

pub const MAX_SWARM_COMPLETION_REPORT_CHARS: usize = 4000;
/// Approximate recent-output budget, using the shared four-bytes-per-token heuristic.
pub const SWARM_OUTPUT_TAIL_TOKENS: usize = 1000;

/// Message/report bodies longer than this get a derived preview when the sender
/// omits `tldr`, so receiving UIs can still collapse them with an expand control.
pub const SWARM_TLDR_REQUIRED_OVER_CHARS: usize = 240;

/// Recommended upper bound for a sender-provided `tldr`, not a hard limit.
/// Models should keep collapsed summaries short, but length must not block delivery.
pub const MAX_SWARM_TLDR_CHARS: usize = 200;

/// Validate a sender-provided `tldr` against the message body it summarizes.
///
/// Returns the normalized (trimmed, whitespace-collapsed) tldr when present,
/// `Ok(None)` when the body is short enough to not need one, and a derived
/// preview when a long body is missing a tldr. Missing or overlong summaries
/// must never block delivery. The result signature is retained for compatibility.
pub fn validate_swarm_tldr(
    tldr: Option<&str>,
    body: &str,
    _context: &str,
) -> Result<Option<String>, String> {
    let normalized = tldr
        .map(|t| t.split_whitespace().collect::<Vec<_>>().join(" "))
        .filter(|t| !t.is_empty());

    if normalized.is_some() {
        return Ok(normalized);
    }

    let body_chars = body.chars().count();
    if body_chars > SWARM_TLDR_REQUIRED_OVER_CHARS {
        let preview = truncate_detail(body, MAX_SWARM_TLDR_CHARS);
        return Ok((!preview.is_empty()).then_some(preview));
    }

    Ok(None)
}

/// Absolute maximum number of live members in a single swarm. Servers also apply
/// the lower configurable live-worker RAM budget before reaching this hard stop.
pub const MAX_SWARM_MEMBERS: usize = 1000;

/// Upper bound for a member's derived task label, sized for one-line UI chips.
pub const MAX_SWARM_TASK_LABEL_CHARS: usize = 48;

/// Derive a short, stable task label from a spawn prompt or task assignment.
///
/// Takes the first non-empty line, strips common markdown/list prefixes,
/// collapses whitespace, and truncates on a char boundary with an ellipsis.
/// Returns `None` when the text has no usable content.
pub fn derive_swarm_task_label(text: &str) -> Option<String> {
    let line = text.lines().map(str::trim).find(|line| !line.is_empty())?;
    let line = line
        .trim_start_matches(['#', '-', '*', '>', ' '])
        .trim_end_matches(':')
        .trim();
    let collapsed = line.split_whitespace().collect::<Vec<_>>().join(" ");
    if collapsed.is_empty() {
        return None;
    }
    if collapsed.chars().count() <= MAX_SWARM_TASK_LABEL_CHARS {
        return Some(collapsed);
    }
    let truncated: String = collapsed
        .chars()
        .take(MAX_SWARM_TASK_LABEL_CHARS.saturating_sub(1))
        .collect();
    Some(format!("{}…", truncated.trim_end()))
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum SwarmRole {
    Agent,
    Coordinator,
    Other(String),
}

impl SwarmRole {
    pub fn as_str(&self) -> Cow<'_, str> {
        match self {
            Self::Agent => Cow::Borrowed("agent"),
            Self::Coordinator => Cow::Borrowed("coordinator"),
            Self::Other(value) => Cow::Borrowed(value.as_str()),
        }
    }
}

impl From<String> for SwarmRole {
    fn from(value: String) -> Self {
        match value.as_str() {
            "agent" => Self::Agent,
            "coordinator" => Self::Coordinator,
            _ => Self::Other(value),
        }
    }
}

impl Serialize for SwarmRole {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        serializer.serialize_str(self.as_str().as_ref())
    }
}

impl<'de> Deserialize<'de> for SwarmRole {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        Ok(Self::from(String::deserialize(deserializer)?))
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum SwarmLifecycleStatus {
    Spawned,
    Ready,
    Running,
    RunningStale,
    Completed,
    Done,
    Failed,
    Stopped,
    Crashed,
    Queued,
    Blocked,
    Pending,
    Todo,
    Other(String),
}

impl SwarmLifecycleStatus {
    pub fn as_str(&self) -> Cow<'_, str> {
        match self {
            Self::Spawned => Cow::Borrowed("spawned"),
            Self::Ready => Cow::Borrowed("ready"),
            Self::Running => Cow::Borrowed("running"),
            Self::RunningStale => Cow::Borrowed("running_stale"),
            Self::Completed => Cow::Borrowed("completed"),
            Self::Done => Cow::Borrowed("done"),
            Self::Failed => Cow::Borrowed("failed"),
            Self::Stopped => Cow::Borrowed("stopped"),
            Self::Crashed => Cow::Borrowed("crashed"),
            Self::Queued => Cow::Borrowed("queued"),
            Self::Blocked => Cow::Borrowed("blocked"),
            Self::Pending => Cow::Borrowed("pending"),
            Self::Todo => Cow::Borrowed("todo"),
            Self::Other(value) => Cow::Borrowed(value.as_str()),
        }
    }
}

impl From<String> for SwarmLifecycleStatus {
    fn from(value: String) -> Self {
        match value.as_str() {
            "spawned" => Self::Spawned,
            "ready" => Self::Ready,
            "running" => Self::Running,
            "running_stale" => Self::RunningStale,
            "completed" => Self::Completed,
            "done" => Self::Done,
            "failed" => Self::Failed,
            "stopped" => Self::Stopped,
            "crashed" => Self::Crashed,
            "queued" => Self::Queued,
            "blocked" => Self::Blocked,
            "pending" => Self::Pending,
            "todo" => Self::Todo,
            _ => Self::Other(value),
        }
    }
}

impl Serialize for SwarmLifecycleStatus {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        serializer.serialize_str(self.as_str().as_ref())
    }
}

impl<'de> Deserialize<'de> for SwarmLifecycleStatus {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        Ok(Self::from(String::deserialize(deserializer)?))
    }
}

/// Durable, persistable portion of a swarm member.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct SwarmMemberRecord {
    pub session_id: String,
    pub working_dir: Option<PathBuf>,
    pub swarm_id: Option<String>,
    pub swarm_enabled: bool,
    pub status: SwarmLifecycleStatus,
    pub detail: Option<String>,
    /// Stable label of the task/role this member was spawned or assigned for.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub task_label: Option<String>,
    pub friendly_name: Option<String>,
    pub report_back_to_session_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub latest_completion_report: Option<String>,
    pub role: SwarmRole,
    pub is_headless: bool,
}

/// Keep the newest output, not the beginning, within an approximate token budget.
/// Chunks are assistant-visible output in chronological order, excluding reasoning
/// and tool results. UTF-8 boundaries are preserved even with a one-token budget.
pub fn recent_output_tail<'a>(
    chunks: impl DoubleEndedIterator<Item = &'a str>,
    max_tokens: usize,
) -> Option<String> {
    let mut remaining = max_tokens.saturating_mul(4);
    let mut parts = Vec::new();
    for chunk in chunks
        .rev()
        .map(str::trim)
        .filter(|chunk| !chunk.is_empty())
    {
        if remaining == 0 {
            break;
        }
        if !parts.is_empty() {
            if remaining <= 2 {
                break;
            }
            remaining -= 2;
        }
        let mut start = chunk.len().saturating_sub(remaining);
        while !chunk.is_char_boundary(start) {
            start += 1;
        }
        let tail = &chunk[start..];
        if tail.is_empty() {
            break;
        }
        remaining = remaining.saturating_sub(tail.len());
        parts.push(tail);
        if start > 0 {
            break;
        }
    }
    parts.reverse();
    let output = parts.join("\n\n");
    let output = output.trim();
    (!output.is_empty()).then(|| output.to_string())
}

pub fn format_structured_completion_report(
    message: &str,
    validation: Option<&str>,
    follow_up: Option<&str>,
) -> String {
    let mut report = message.trim().to_string();
    if let Some(validation) = validation.map(str::trim).filter(|value| !value.is_empty()) {
        if !report.is_empty() {
            report.push_str("\n\n");
        }
        report.push_str("Validation:\n");
        report.push_str(validation);
    }
    if let Some(follow_up) = follow_up.map(str::trim).filter(|value| !value.is_empty()) {
        if !report.is_empty() {
            report.push_str("\n\n");
        }
        report.push_str("Follow-ups/blockers:\n");
        report.push_str(follow_up);
    }
    report
}

pub fn normalize_completion_report(report: Option<String>) -> Option<String> {
    let report = report?.trim().to_string();
    if report.is_empty() {
        return None;
    }

    let char_count = report.chars().count();
    if char_count <= MAX_SWARM_COMPLETION_REPORT_CHARS {
        return Some(report);
    }

    let prefix = "[Earlier response text truncated by jcode.]\n\n";
    let keep_chars = MAX_SWARM_COMPLETION_REPORT_CHARS.saturating_sub(prefix.chars().count());
    let tail: String = report.chars().skip(char_count - keep_chars).collect();
    Some(format!("{prefix}{tail}"))
}

fn completion_status_intro(name: &str, status: &str) -> String {
    match status {
        "ready" => format!("Agent {} finished their work and is ready for more.", name),
        "failed" => format!("Agent {} finished with status failed.", name),
        "stopped" => format!("Agent {} stopped.", name),
        "crashed" => format!("Agent {} crashed while working.", name),
        _ => format!("Agent {} completed their work.", name),
    }
}

pub fn completion_notification_message(name: &str, status: &str, report: Option<&str>) -> String {
    completion_notification_with_lane_plan(name, status, report, None)
}

/// Completion handoff: authoritative lane progress first, final public response
/// second. Runtime readiness does not imply that the lane's tasks are complete.
pub fn completion_notification_with_lane_plan(
    name: &str,
    status: &str,
    report: Option<&str>,
    lane_plan: Option<&str>,
) -> String {
    let intro = completion_status_intro(name, status);
    let plan = lane_plan.map(str::trim).filter(|plan| !plan.is_empty());
    let response = normalize_completion_report(report.map(str::to_string));
    let mut message = intro;
    if let Some(plan) = plan {
        message.push_str("\n\nLane plan:\n");
        // The lane counts already convey completed work. Keep task names only
        // when there is no result report, and always retain unfinished tasks.
        let compact = plan
            .lines()
            .filter(|line| response.is_none() || !line.trim_start().starts_with("- [completed] "))
            .collect::<Vec<_>>()
            .join("\n");
        message.push_str(&compact);
    }
    message.push_str("\n\nFinal response:\n");
    message.push_str(response.as_deref().unwrap_or("No report captured."));
    message
}

pub fn truncate_detail(text: &str, max_len: usize) -> String {
    let collapsed = text.split_whitespace().collect::<Vec<_>>().join(" ");
    let trimmed = collapsed.trim();
    let max_len = max_len.max(1);
    if trimmed.chars().count() <= max_len {
        return trimmed.to_string();
    }
    if max_len <= 3 {
        return trimmed.chars().take(max_len).collect();
    }
    let mut out: String = trimmed.chars().take(max_len - 3).collect();
    out.push_str("...");
    out
}

pub fn summarize_plan_items(items: &[PlanItem], max_items: usize) -> String {
    if items.is_empty() {
        return "no items".to_string();
    }
    let mut parts: Vec<String> = Vec::new();
    for item in items.iter().take(max_items.max(1)) {
        parts.push(item.content.clone());
    }
    let mut summary = parts.join("; ");
    if items.len() > max_items.max(1) {
        summary.push_str(&format!(" (+{} more)", items.len() - max_items.max(1)));
    }
    summary
}

#[cfg(test)]
mod tests;
