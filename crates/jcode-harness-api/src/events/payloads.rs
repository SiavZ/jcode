// Purpose: Model session metadata, edit counts, route usage, search hits, history tools and anchored images.
// Invariants: Preserve optional response statistics, image anchors and session fields when decoding old snapshots.
// Outbound module/file tree:
// crates/jcode-harness-api/src/events/payloads.rs
// ├── crates/jcode-usage-types/src/lib.rs
// ├── external: serde [runtime]
// ├── external: serde_json [runtime]
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-harness-api/src/events/payloads.rs
// ├── crates/jcode-harness-api/examples/harness_repl.rs
// ├── crates/jcode-harness-api/src/edit_stats.rs
// ├── crates/jcode-harness-api/src/edit_stats/tests.rs
// ├── crates/jcode-harness-api/src/events.rs
// ├── crates/jcode-harness-api/src/harness_api_tests/swarm_metadata.rs
// ├── crates/jcode-harness-api/src/lib.rs
// └── crates/jcode-harness-api/src/swarm_metadata.rs
use serde::{Deserialize, Serialize};

/// Cumulative changed lines, not the net diff. A replacement adds and removes
/// a line. Covers built-in write/edit/multiedit/patch/apply_patch only, not shell,
/// MCP or external changes. Repeated edits count again. Forks do not inherit
/// exact counters. Legacy transcript estimates may be incomplete or truncated.
#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct SessionEditStats {
    pub added: u64,
    pub removed: u64,
    #[serde(default)]
    pub approximate: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct SessionInfo {
    /// A non-headless user client is connected in the source daemon right now.
    /// Independent of lifecycle `status`, processing, and this API connection.
    /// False when unavailable from an older daemon.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub user_connected: bool,
    /// Cumulative built-in file-tool changes. Absent when unavailable.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub edit_stats: Option<crate::SessionEditStats>,
    pub session_id: String,
    /// Swarm owner this agent reports to, not the transcript's fork parent.
    /// Absent for ordinary sessions and user-created forks.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent_session_id: Option<String>,
    /// Stable task/role label assigned when spawning or assigning a swarm agent.
    /// Separate from `title`, which remains the user's canonical display title.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent_label: Option<String>,
    /// Last persisted swarm lifecycle status (for example `running`, `ready`,
    /// `completed`, or `failed`). Independent of this connection's `status`.
    /// Clients should tolerate new status strings and missing snapshots.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub swarm_status: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub working_dir: Option<String>,
    /// The effective persisted display title. A custom rename takes precedence
    /// over the generated or imported title.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    pub status: String,
    /// Size of the session's stored record, in bytes.
    ///
    /// A cheap, monotonic proxy for "how much conversation is in here": a
    /// client can size or sort by it without fetching every transcript, which
    /// is the difference between an instant overview and one that stalls on a
    /// dozen history requests. Approximate by design; `None` when the server
    /// could not determine it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub transcript_bytes: Option<u64>,
    /// Whether the user pinned/saved this session. Saved sessions sort before
    /// ordinary sessions in every first-party session picker.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub saved: bool,
    /// Optional label given with `/save <label>`. Pickers display and search it
    /// alongside the title.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub save_label: Option<String>,
    /// Persisted transcript update time, used for newest-first ordering.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub updated_at_ms: Option<i64>,
    /// Most recent active-process timestamp when available.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_active_at_ms: Option<i64>,
    /// Archived sessions are hidden from the default list but never deleted.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub archived: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub archived_at_ms: Option<u64>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ModelRouteInfo {
    pub model: String,
    pub provider: String,
    pub api_method: String,
    pub available: bool,
    pub detail: String,
    /// Tracked turns and prior picker selections, when supplied by the runtime.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub usage: Option<crate::ModelUsage>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct TextMatch {
    pub path: String,
    pub line: u32,
    pub column: u32,
    pub preview: String,
}

/// Provider-reported portions of the cache write total, not additional tokens.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
pub struct CacheWriteTtls {
    pub five_minutes: u64,
    pub one_hour: u64,
}

/// Price coverage of one provider response, never a turn total or a bill.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum UsagePricingStatus {
    /// API-equivalent estimate in billionths of a US dollar. Zero is explicit.
    Metered {
        /// Decimal string on the public wire to preserve all 64 bits in JavaScript.
        #[serde(with = "decimal_nanos")]
        nanos: u64,
    },
    /// Counters are complete but the daemon could not price the response.
    Unpriced,
    /// Incomplete or ambiguous coverage. A zero counter may be a placeholder.
    #[serde(other)]
    Partial,
}

mod decimal_nanos {
    use serde::{Deserialize, Deserializer, Serializer};

    pub fn serialize<S: Serializer>(nanos: &u64, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_str(nanos)
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(deserializer: D) -> Result<u64, D::Error> {
        String::deserialize(deserializer)?
            .parse()
            .map_err(serde::de::Error::custom)
    }

    pub mod optional {
        use serde::{Deserialize, Deserializer, Serialize, Serializer};

        #[derive(Serialize, Deserialize)]
        struct Nanos(#[serde(with = "super")] u64);

        pub fn serialize<S: Serializer>(
            value: &Option<u64>,
            serializer: S,
        ) -> Result<S::Ok, S::Error> {
            value.map(Nanos).serialize(serializer)
        }

        pub fn deserialize<'de, D: Deserializer<'de>>(
            deserializer: D,
        ) -> Result<Option<u64>, D::Error> {
            Ok(Option::<Nanos>::deserialize(deserializer)?.map(|nanos| nanos.0))
        }
    }
}

/// Durable usage for one user turn, summed across its assistant/tool rounds.
/// Input is the raw provider-reported count, not normalized across providers.
/// Cache reads may be included in input (OpenAI) or separate (Anthropic).
/// Missing telemetry is unknown, not zero. Counts are absent if any assistant
/// round lacks that metric. This is not a session total or a bill.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct ResponseStats {
    /// Whole-turn wall-clock seconds, including tools. Currently not persisted,
    /// so restored history leaves this absent. Never inferred from tool timings.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub duration_secs: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub input_tokens: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub output_tokens: Option<u64>,
    /// Complete sum of normalized prompts, already including cache reads and writes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub prompt_tokens: Option<u64>,
    /// Complete sum of stored API-equivalent estimates in billionths of a US
    /// dollar. A decimal string on the public wire. Missing is not zero.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        with = "decimal_nanos::optional"
    )]
    pub metered_cost_nanos: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cache_read_tokens: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cache_creation_tokens: Option<u64>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct HistoryMessage {
    /// Present only on the final visible assistant row of a completed stored
    /// user turn. Tool-only intermediate rounds contribute to these totals.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub response_stats: Option<ResponseStats>,
    /// Daemon display role (not provider role). Use `transcript::history_role` for older servers.
    pub role: String,
    pub content: String,
    /// On "tool" rows: the call this result answers, so clients can rebuild
    /// tool cards after a reload. `content` is the tool output. Absent from
    /// older servers.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool: Option<HistoryTool>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct HistoryTool {
    pub id: String,
    pub name: String,
    #[serde(default, skip_serializing_if = "serde_json::Value::is_null")]
    pub input: serde_json::Value,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum RenderedImageSource {
    UserInput,
    ToolResult { tool_name: String },
    Other { role: String },
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum RenderedImageAnchor {
    ToolCall { id: String },
    UserPrompt { ordinal: usize },
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct RenderedImage {
    pub media_type: String,
    pub data: String,
    pub label: Option<String>,
    pub source: RenderedImageSource,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub anchor: Option<RenderedImageAnchor>,
    /// Insert before this zero-based entry in the accompanying History.messages
    /// array (including hidden/system/tool rows). Its length means append.
    /// Set for restored tool images, whose tool-call row may not be exposed by
    /// a client. Absent on live events and older servers. Preserve vector order
    /// for multiple images at the same boundary.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub history_message_index: Option<usize>,
}

#[cfg(test)]
mod image_history_tests {
    use super::*;

    #[test]
    fn image_history_boundary_is_optional_and_round_trips() {
        let legacy = serde_json::json!({"media_type": "image/png", "data": "bytes", "label": null,
            "source": {"kind": "tool_result", "tool_name": "read"}, "anchor": {"kind": "tool_call", "id": "read-1"}});
        let mut image: RenderedImage = serde_json::from_value(legacy.clone()).unwrap();
        assert_eq!(image.history_message_index, None);
        assert_eq!(serde_json::to_value(&image).unwrap(), legacy);
        for boundary in [0, 3] {
            image.history_message_index = Some(boundary);
            let encoded = serde_json::to_value(&image).unwrap();
            assert_eq!(encoded["history_message_index"], boundary);
            assert_eq!(
                serde_json::from_value::<RenderedImage>(encoded).unwrap(),
                image
            );
        }
    }
}

#[cfg(test)]
mod response_stats_tests {
    use super::*;

    #[test]
    fn history_response_stats_are_backward_compatible_and_optional() {
        let old = serde_json::json!({"role":"assistant","content":"answer"});
        let message: HistoryMessage = serde_json::from_value(old.clone()).unwrap();
        assert!(message.response_stats.is_none());
        assert_eq!(serde_json::to_value(message).unwrap(), old);
        let new = serde_json::json!({"role":"assistant","content":"answer",
            "response_stats":{"input_tokens":0,"output_tokens":12,"cache_read_tokens":0}});
        let message: HistoryMessage = serde_json::from_value(new.clone()).unwrap();
        let stats = message.response_stats.as_ref().unwrap();
        assert_eq!(stats.duration_secs, None);
        assert_eq!(stats.prompt_tokens, None);
        assert_eq!(stats.metered_cost_nanos, None);
        assert_eq!(serde_json::to_value(message).unwrap(), new);
    }

    #[test]
    fn history_response_stats_roundtrip_prompt_and_decimal_estimates() {
        for nanos in [0, u64::MAX] {
            let wire = serde_json::json!({"input_tokens":0,"output_tokens":0,
                "prompt_tokens":0,"metered_cost_nanos":nanos.to_string()});
            let stats: ResponseStats = serde_json::from_value(wire.clone()).unwrap();
            assert_eq!(stats.prompt_tokens, Some(0));
            assert_eq!(stats.metered_cost_nanos, Some(nanos));
            assert_eq!(serde_json::to_value(stats).unwrap(), wire);
        }
    }
}
