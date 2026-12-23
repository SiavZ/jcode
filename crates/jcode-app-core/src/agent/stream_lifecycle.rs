// Purpose: Log provider stream phases and completed attempt timing with token and route details.
// Invariants: Carry session and connection identity across phases and distinguish missing usage from zero.
// Outbound module/file tree:
// crates/jcode-app-core/src/agent/stream_lifecycle.rs
// ├── crates/jcode-app-core/src/agent.rs
// ├── crates/jcode-app-core/src/agent/messages/attempt_usage.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/provider/mod.rs
// ├── crates/jcode-base/src/session.rs
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-app-core/src/agent/stream_lifecycle.rs
// ├── crates/jcode-app-core/src/agent.rs
// ├── crates/jcode-app-core/src/agent/turn_loops/driver.rs
// └── crates/jcode-app-core/src/agent/turn_streaming_mpsc/driver.rs
use super::*;

impl messages::AttemptUsage {
    pub(super) fn log_complete(
        &self,
        agent: &Agent,
        start: Instant,
        mut fields: Vec<(&str, String)>,
    ) -> std::time::Duration {
        let elapsed = start.elapsed();
        let [input, output, read, write] = self.counter_labels();
        logging::info(&format!(
            "API call complete in {:.2}s (input={input} output={output} cache_read={read} cache_write={write})",
            elapsed.as_secs_f64(),
        ));
        fields.extend([
            ("input_tokens", input),
            ("output_tokens", output),
            ("cache_read", read),
            ("cache_write", write),
            ("response_only", self.mirror.to_string()),
        ]);
        log_agent_provider_stream_lifecycle(
            logging::LogLevel::Info,
            agent,
            "stream_complete",
            start,
            fields,
        );
        elapsed
    }
}

pub(super) fn log_agent_provider_stream_lifecycle(
    level: logging::LogLevel,
    agent: &Agent,
    phase: &str,
    api_start: Instant,
    fields: Vec<(&str, String)>,
) {
    let mut owned = vec![
        ("phase".to_string(), phase.to_string()),
        ("provider".to_string(), agent.provider.name().to_string()),
        ("model".to_string(), agent.provider.model()),
        ("session_id".to_string(), agent.session.id.clone()),
        (
            "provider_session_id".to_string(),
            agent
                .provider_session_id
                .clone()
                .unwrap_or_else(|| "none".to_string()),
        ),
        (
            "connection_type".to_string(),
            agent
                .last_connection_type
                .clone()
                .unwrap_or_else(|| "unknown".to_string()),
        ),
        (
            "elapsed_ms".to_string(),
            api_start.elapsed().as_millis().to_string(),
        ),
    ];
    owned.extend(
        fields
            .into_iter()
            .map(|(key, value)| (key.to_string(), value)),
    );
    logging::event(level, "AGENT_PROVIDER_STREAM_LIFECYCLE", owned);
}
