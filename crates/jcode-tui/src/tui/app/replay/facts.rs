// Purpose: Define the replay facts that App stores and the replay header shows.
// Invariants: Missing fields deserialize to None.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/replay/facts.rs
// ├── crates/jcode-serverless/src/gateway/cancellation.rs
// └── external: serde [runtime]
use crate::serverless::gateway::client_view::ClientView;

/// Anonymous route evidence from the selected dashboard row. Neither the
/// operator's local logins nor arbitrary text from a transcript belong here.
#[derive(Debug, Clone, Default, serde::Deserialize)]
#[serde(default)]
pub struct ReplayStartup {
    pub host: Option<String>,
    pub runtime_version: Option<String>,
    pub client_version: Option<String>,
    pub monthly_used_pct: Option<u8>,
    pub source: String,
    pub accounts: Vec<ReplayAccount>,
}

#[derive(Debug, Clone, serde::Deserialize)]
pub struct ReplayAccount {
    pub provider: String,
    pub method: Option<String>,
    #[serde(default)]
    pub active: bool,
}

/// Facts about a saved session that its transcript does not carry, recorded by
/// whoever exported it (e.g. the serverless dashboard). Optional and display only.
#[derive(Debug, Clone, Default, serde::Deserialize)]
pub struct ReplayFacts {
    /// A dashboard opens a scrollable transcript, not a timed animation.
    #[serde(default)]
    pub snapshot: bool,
    /// Client-reported display facts, never the viewer's local startup state.
    #[serde(default, deserialize_with = "read_client_view")]
    pub client_view: Option<ClientView>,
    #[serde(default, deserialize_with = "read_startup")]
    pub startup: Option<ReplayStartup>,
    /// Reconstructed background work, not a direct chat with the user.
    #[serde(default)]
    pub background: bool,
    /// A viewer CLI override must survive refresh, but cannot come from the file.
    #[serde(skip)]
    pub centered_override: Option<bool>,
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

fn read_startup<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> Result<Option<ReplayStartup>, D::Error> {
    let value = <serde_json::Value as serde::Deserialize>::deserialize(deserializer)?;
    Ok(serde_json::from_value::<ReplayStartup>(value)
        .ok()
        .filter(|s| s.accounts.len() <= 16))
}

// A newer dashboard can know surfaces or commands this viewer doesn't. Treat
// unsupported evidence as unavailable without losing the snapshot or its updates.
fn read_client_view<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> Result<Option<ClientView>, D::Error> {
    let value = <serde_json::Value as serde::Deserialize>::deserialize(deserializer)?;
    Ok(match serde_json::from_value::<ClientView>(value) {
        Ok(view) if view.frame.cols > 0 && view.frame.rows > 0 => Some(view),
        _ => None,
    })
}
