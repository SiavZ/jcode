// Purpose: Define serializable timeline entries and convert them to delayed server and replay events.
// Invariants: Clamp initial idle time and preserve tool identifiers, receipt data and swarm state across conversion.
// Outbound module/file tree:
// crates/jcode-app-core/src/replay.rs
// ├── crates/jcode-app-core/src/replay/export.rs
// ├── crates/jcode-app-core/src/replay/loading.rs
// ├── crates/jcode-app-core/src/replay/tests.rs
// ├── crates/jcode-base/src/message.rs
// ├── crates/jcode-base/src/plan.rs
// ├── crates/jcode-base/src/protocol.rs
// ├── crates/jcode-base/src/session.rs
// ├── external: anyhow [runtime]
// ├── external: chrono [runtime]
// ├── external: serde [runtime]
// ├── external: serde_json [runtime]
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-app-core/src/replay.rs
// ├── crates/jcode-app-core/src/lib.rs
// ├── crates/jcode-app-core/src/replay/export.rs
// ├── crates/jcode-app-core/src/replay/loading.rs
// ├── crates/jcode-app-core/src/replay/tests.rs
// ├── crates/jcode-app-core/src/replay/tests/receipts.rs
// ├── crates/jcode-tui/src/bin/replay_frames.rs
// ├── crates/jcode-tui/src/tui/app/replay.rs
// ├── crates/jcode-tui/src/tui/app/replay/events.rs
// ├── crates/jcode-tui/src/tui/app/replay/tests.rs
// ├── crates/jcode-tui/src/tui/app/replay_export.rs
// ├── crates/jcode-tui/src/tui/app/replay_export_tests.rs
// ├── crates/jcode-tui/src/tui/app/replay_live.rs
// ├── crates/jcode-tui/src/tui/app/replay_snapshot_tests.rs
// ├── crates/jcode-tui/src/tui/app/replay_snapshot_tests/dashboard_refresh.rs
// ├── crates/jcode-tui/src/tui/app/run_shell/execution.rs
// ├── crates/jcode-tui/src/video_export.rs
// ├── src/bin/tui_bench/bench_state.rs
// └── src/cli/tui_launch/replay_command.rs
use crate::message::{ContentBlock, Role};
use crate::protocol::{ServerEvent, UsagePricingStatus};
use crate::session::{Session, StoredReplayEventKind};
use anyhow::Result;
use chrono::Duration;
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

/// A single event in a replay timeline.
///
/// The `t` field is milliseconds from the start of the replay.
/// Edit this value to change pacing in post-production.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TimelineEvent {
    /// Milliseconds from replay start
    pub t: u64,
    /// The event payload
    #[serde(flatten)]
    pub kind: TimelineEventKind,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "event")]
pub enum TimelineEventKind {
    /// User message appears instantly
    #[serde(rename = "user_message")]
    UserMessage { text: String },

    /// Assistant starts streaming (sets processing state)
    #[serde(rename = "thinking")]
    Thinking {
        /// How long to show the thinking spinner (ms)
        #[serde(default = "default_thinking_duration")]
        duration: u64,
        /// This request left no recorded counters, possibly no message at all.
        /// Do not manufacture a zero-valued TokenUsage event to report the gap.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        usage_unavailable: bool,
    },

    /// Stream a chunk of assistant text
    #[serde(rename = "stream_text")]
    StreamText {
        text: String,
        /// Tokens per second for streaming speed (default 80)
        #[serde(default = "default_stream_speed")]
        speed: u64,
    },

    /// Tool call starts
    #[serde(rename = "tool_start")]
    ToolStart {
        name: String,
        #[serde(default)]
        input: serde_json::Value,
    },

    /// Tool execution completes
    #[serde(rename = "tool_done")]
    ToolDone {
        name: String,
        output: String,
        #[serde(default)]
        is_error: bool,
    },

    /// Token usage update (drives context bar)
    #[serde(rename = "token_usage")]
    TokenUsage {
        input: u64,
        output: u64,
        /// Full prompt resolved by the original provider before model switches.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        prompt_tokens: Option<u64>,
        #[serde(default)]
        cache_read: Option<u64>,
        #[serde(default)]
        cache_creation: Option<u64>,
        /// Incomplete accounting. A zero counter may be a placeholder.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        partial: bool,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        response_only: bool,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        unpriced: bool,
        /// Recorded for this request, never inferred from the replay model.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        metered_cost_nanos: Option<u64>,
    },

    /// Turn complete (commits streaming text, resets to idle)
    #[serde(rename = "done")]
    Done,

    /// Memory injection from auto-recall
    #[serde(rename = "memory_injection")]
    MemoryInjection {
        summary: String,
        content: String,
        count: u32,
    },
    /// A persisted non-provider display message.
    #[serde(rename = "display_message")]
    DisplayMessage {
        role: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        title: Option<String>,
        content: String,
    },
    /// Historical swarm status snapshot.
    #[serde(rename = "swarm_status")]
    SwarmStatus {
        members: Vec<crate::protocol::SwarmMemberStatus>,
    },
    /// Historical swarm plan snapshot.
    #[serde(rename = "swarm_plan")]
    SwarmPlan {
        swarm_id: String,
        version: u64,
        items: Vec<crate::plan::PlanItem>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        participants: Vec<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        reason: Option<String>,
    },
}

fn default_thinking_duration() -> u64 {
    1200
}
fn default_stream_speed() -> u64 {
    80
}

const MAX_INITIAL_REPLAY_IDLE_MS: u64 = 0;

fn cap_initial_replay_idle(events: &mut [TimelineEvent]) {
    let Some(first_t) = events.first().map(|event| event.t) else {
        return;
    };
    let shift = first_t.saturating_sub(MAX_INITIAL_REPLAY_IDLE_MS);
    if shift == 0 {
        return;
    }
    for event in events {
        event.t = event.t.saturating_sub(shift);
    }
}

/// Replay-specific server events that don't exist in the normal protocol.
/// These are handled specially in `run_replay`.
#[derive(Debug, Clone)]
#[expect(
    clippy::large_enum_variant,
    reason = "replay events mirror protocol events directly for simpler playback serialization and handling"
)]
pub enum ReplayEvent {
    /// A normal server event
    Server(ServerEvent),
    /// User message (displayed directly, not via server event)
    UserMessage { text: String },
    /// Start processing state (shows thinking spinner)
    StartProcessing { usage_unavailable: bool },
    /// Memory injection from auto-recall
    MemoryInjection {
        summary: String,
        content: String,
        count: u32,
    },
    /// Persisted non-provider display message.
    DisplayMessage {
        role: String,
        title: Option<String>,
        content: String,
    },
    /// Historical swarm status snapshot.
    SwarmStatus {
        members: Vec<crate::protocol::SwarmMemberStatus>,
    },
    /// Historical swarm plan snapshot.
    SwarmPlan {
        swarm_id: String,
        version: u64,
        items: Vec<crate::plan::PlanItem>,
    },
}

/// Convert a timeline into a sequence of (delay_ms, ReplayEvent) pairs for playback.
pub fn timeline_to_replay_events(timeline: &[TimelineEvent]) -> Vec<(u64, ReplayEvent)> {
    let mut out = Vec::new();
    let mut prev_t: u64 = 0;
    let mut turn_id: u64 = 1;
    let mut tool_id_counter: u64 = 0;
    let mut pending_tool_ids: Vec<String> = Vec::new();

    for event in timeline {
        let delay = event.t.saturating_sub(prev_t);
        let delay = if out.is_empty() {
            MAX_INITIAL_REPLAY_IDLE_MS
        } else {
            delay
        };
        prev_t = event.t;

        match &event.kind {
            TimelineEventKind::UserMessage { text } => {
                out.push((delay, ReplayEvent::UserMessage { text: text.clone() }));
            }
            TimelineEventKind::Thinking {
                usage_unavailable, ..
            } => {
                out.push((
                    delay,
                    ReplayEvent::StartProcessing {
                        usage_unavailable: *usage_unavailable,
                    },
                ));
            }
            TimelineEventKind::StreamText { text, speed } => {
                let chars_per_chunk = 4; // ~1 token
                let ms_per_chunk = if *speed > 0 { 1000 / speed } else { 12 };
                let chunks: Vec<String> = text
                    .chars()
                    .collect::<Vec<_>>()
                    .chunks(chars_per_chunk)
                    .map(|c| c.iter().collect::<String>())
                    .collect();

                for (i, chunk) in chunks.iter().enumerate() {
                    let chunk_delay = if i == 0 { delay } else { ms_per_chunk };
                    out.push((
                        chunk_delay,
                        ReplayEvent::Server(ServerEvent::TextDelta {
                            text: chunk.clone(),
                        }),
                    ));
                }
            }
            TimelineEventKind::ToolStart { name, input } => {
                tool_id_counter += 1;
                let id = format!("replay_tool_{}", tool_id_counter);
                pending_tool_ids.push(id.clone());

                out.push((
                    delay,
                    ReplayEvent::Server(ServerEvent::ToolStart {
                        id: id.clone(),
                        name: name.clone(),
                    }),
                ));

                let input_str = serde_json::to_string(input).unwrap_or_default();
                if !input_str.is_empty() && input_str != "null" {
                    out.push((
                        0,
                        ReplayEvent::Server(ServerEvent::ToolInput {
                            id: None,
                            delta: input_str,
                        }),
                    ));
                }

                out.push((
                    50,
                    ReplayEvent::Server(ServerEvent::ToolExec {
                        id: id.clone(),
                        name: name.clone(),
                    }),
                ));
            }
            TimelineEventKind::ToolDone {
                name,
                output,
                is_error,
            } => {
                let id = pending_tool_ids.pop().unwrap_or_else(|| {
                    tool_id_counter += 1;
                    format!("replay_tool_{}", tool_id_counter)
                });
                out.push((
                    delay,
                    ReplayEvent::Server(ServerEvent::ToolDone {
                        id,
                        name: name.clone(),
                        output: output.clone(),
                        error: if *is_error {
                            Some(output.clone())
                        } else {
                            None
                        },
                    }),
                ));
            }
            TimelineEventKind::TokenUsage {
                input,
                output,
                prompt_tokens,
                cache_read,
                cache_creation,
                partial,
                response_only,
                unpriced,
                metered_cost_nanos,
            } => {
                let pricing = if *partial {
                    Some(UsagePricingStatus::Partial)
                } else if *unpriced {
                    Some(UsagePricingStatus::Unpriced)
                } else {
                    metered_cost_nanos.map(|nanos| UsagePricingStatus::Metered { nanos })
                };
                out.push((
                    delay,
                    ReplayEvent::Server(ServerEvent::TokenUsage {
                        input: *input,
                        output: *output,
                        response_only: *response_only,
                        prompt_tokens: *prompt_tokens,
                        cache_read_input: *cache_read,
                        cache_creation_input: *cache_creation,
                        pricing,
                        cache_write_ttls: None,
                        effective_budget: None,
                    }),
                ));
            }
            TimelineEventKind::Done => {
                out.push((
                    delay,
                    ReplayEvent::Server(ServerEvent::Done { id: turn_id }),
                ));
                turn_id += 1;
            }
            TimelineEventKind::MemoryInjection {
                summary,
                content,
                count,
            } => {
                out.push((
                    delay,
                    ReplayEvent::MemoryInjection {
                        summary: summary.clone(),
                        content: content.clone(),
                        count: *count,
                    },
                ));
            }
            TimelineEventKind::DisplayMessage {
                role,
                title,
                content,
            } => {
                out.push((
                    delay,
                    ReplayEvent::DisplayMessage {
                        role: role.clone(),
                        title: title.clone(),
                        content: content.clone(),
                    },
                ));
            }
            TimelineEventKind::SwarmStatus { members } => {
                out.push((
                    delay,
                    ReplayEvent::SwarmStatus {
                        members: members.clone(),
                    },
                ));
            }
            TimelineEventKind::SwarmPlan {
                swarm_id,
                version,
                items,
                ..
            } => {
                out.push((
                    delay,
                    ReplayEvent::SwarmPlan {
                        swarm_id: swarm_id.clone(),
                        version: *version,
                        items: items.clone(),
                    },
                ));
            }
        }
    }

    out
}
mod export;
mod loading;
pub use export::export_timeline;
pub use loading::{
    AutoEditOpts, PaneReplayInput, SwarmReplaySession, auto_edit_timeline, load_session,
    load_swarm_sessions,
};
#[cfg(test)]
mod tests;
