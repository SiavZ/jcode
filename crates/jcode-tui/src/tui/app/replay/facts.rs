// Purpose: Define the replay facts that App stores and the replay header shows.
// Invariants: Missing fields deserialize to None.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/replay/facts.rs
// ├── crates/jcode-serverless/src/gateway/cancellation.rs
// └── external: serde [runtime]
/// Facts about a saved session that its transcript does not carry, recorded by
/// whoever exported it (e.g. the serverless dashboard). Optional and display only.
#[derive(Debug, Clone, Default, serde::Deserialize)]
pub struct ReplayFacts {
    /// Where the session ran, shown as the machine badge (e.g. "serverless").
    #[serde(default)]
    pub machine: Option<String>,
    /// Cumulative API-equivalent cost of the session in USD.
    #[serde(default)]
    pub cost_usd: Option<f64>,
    #[serde(default)]
    pub input_tokens: Option<u64>,
    #[serde(default)]
    pub output_tokens: Option<u64>,
    pub live_progress: Option<crate::serverless::gateway::LiveTurnProgress>,
    pub turn_started_at: Option<u64>,
}
