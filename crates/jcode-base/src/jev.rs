// Purpose: Define decision purposes, provider capabilities, model overrides and client identity.
// Invariants: Keep browser, voice and memory selectors independent and report the model attached to the client.
// Outbound module/file tree:
// crates/jcode-base/src/jev.rs
// ├── crates/jcode-base/src/config.rs
// ├── crates/jcode-base/src/jev/laya.rs
// ├── crates/jcode-base/src/jev/route_resolution.rs
// ├── crates/jcode-base/src/jev/route_tests.rs
// ├── crates/jcode-base/src/jev/tests.rs
// ├── crates/jcode-base/src/jev/transport.rs
// ├── crates/jcode-base/src/jev/transport_tests.rs
// ├── crates/jcode-base/src/jev/voice_tests.rs
// ├── crates/jcode-base/src/subscription_catalog.rs
// ├── crates/jcode-env/src/lib.rs
// ├── external: anyhow [runtime]
// ├── external: reqwest [runtime]
// ├── external: serde_json [runtime]
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-base/src/jev.rs
// ├── crates/jcode-app-core/src/tool/browser/dispatch.rs
// ├── crates/jcode-app-core/src/tool/browser_jev.rs
// ├── crates/jcode-base/examples/voice_intent_latency.rs
// ├── crates/jcode-base/src/jev/laya.rs
// ├── crates/jcode-base/src/jev/route_resolution.rs
// ├── crates/jcode-base/src/jev/route_tests.rs
// ├── crates/jcode-base/src/jev/tests.rs
// ├── crates/jcode-base/src/jev/transport.rs
// ├── crates/jcode-base/src/jev/transport_tests.rs
// ├── crates/jcode-base/src/jev/voice_tests.rs
// ├── crates/jcode-base/src/lib.rs
// ├── crates/jcode-base/src/memory.rs
// ├── crates/jcode-base/src/memory/retrieval.rs
// ├── crates/jcode-base/src/memory_jev.rs
// ├── crates/jcode-base/src/memory_jev_tests.rs
// ├── crates/jcode-base/src/voice_intent.rs
// ├── crates/jcode-base/src/voice_intent/tests/live.rs
// ├── crates/jcode-tui/src/tui/app/jarvis_listen.rs
// ├── crates/jcode-voice/src/continuous/gate.rs
// ├── crates/jcode-voice/src/continuous/gate_eval.rs
// ├── crates/jcode-voice/src/continuous/recording.rs
// ├── crates/jcode-voice/src/continuous/tests/live.rs
// ├── crates/jcode-voice/src/continuous_capture_loop.rs
// └── crates/jcode-voice/src/continuous_tests.rs
//! Shared Jev typed Decisions transport, separate from chat completions.
//!
//! BYOK credentials are bound to fixed provider endpoints. The Jcode route uses
//! the configured trusted account gateway, and checks its live purpose-specific
//! capability before each evaluation. Credential presence is not entitlement.

use anyhow::{Context, Result, anyhow, bail, ensure};
use reqwest::{Client, Response, Url};
use serde_json::{Map, Value, json};
use std::time::Duration;

mod laya;
use laya::{configured_laya_base, laya_endpoint, resolve_laya_with, should_bypass_proxy};

/// Privacy-safe classification for continuous listeners, independent of diagnostic text.
#[derive(Clone, Copy, Debug)]
pub enum DecisionTransportFailure {
    Network,
    Http(u16),
}

impl std::fmt::Display for DecisionTransportFailure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Network => f.write_str("Jev network request failed"),
            Self::Http(status) => write!(f, "Jev returned HTTP {status}"),
        }
    }
}
impl std::error::Error for DecisionTransportFailure {}

const PROVIDER_ENV: &str = "JCODE_MEMORY_JEV_PROVIDER";
const BROWSER_PROVIDER_ENV: &str = "JCODE_BROWSER_JEV_PROVIDER";
const VOICE_PROVIDER_ENV: &str = "JCODE_VOICE_JEV_PROVIDER";
const LAYA_BASE_URL_ENV: &str = "JCODE_LAYA_BASE_URL";
const LAYA_DEFAULT_BASE: &str = "http://127.0.0.1:8080";
pub const DEFAULT_MEMORY_JEV_MODEL: &str = "typesafe/jev-1.13";
const MAX_REQUEST_BYTES: usize = 80 * 1024;
const MAX_RESPONSE_BYTES: usize = 256 * 1024;
const MAX_ME_BYTES: usize = 16 * 1024;
pub(crate) const MAX_QUESTIONS: usize = 24;
/// Typesafe direct accepts far more (256 verified live on 2026-09-23). A voice
/// request has at most 26 questions, so it always fits in one round trip.
const TYPESAFE_MAX_QUESTIONS: usize = 64;

/// Typesafe latency is bimodal and sticky per connection: a connection is
/// served in ~150ms or 2-12s (measured live 2026-09-23). Voice waits on this
/// before inserting or sending, so duplicates on fresh connections race the
/// primary. Decisions are side-effect-free and cost fractions of a cent.
#[cfg(not(test))]
const VOICE_HEDGE_DELAYS: [Duration; 3] = [
    Duration::from_millis(300),
    Duration::from_millis(700),
    Duration::from_millis(1500),
];
#[cfg(test)]
const VOICE_HEDGE_DELAYS: [Duration; 3] = [
    Duration::from_millis(50),
    Duration::from_millis(100),
    Duration::from_millis(150),
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum JevPurpose {
    Memory,
    Browser,
    Voice,
}

impl JevPurpose {
    fn name(self) -> &'static str {
        match self {
            Self::Memory => "memory",
            Self::Browser => "browser",
            Self::Voice => "voice",
        }
    }

    fn capability(self) -> &'static str {
        match self {
            Self::Memory => "memory_jev",
            Self::Browser => "browser_jev",
            // Voice uses the gateway's existing typed noul contract.
            Self::Voice => "memory_jev",
        }
    }

    fn selector_with(
        self,
        env: impl FnOnce(&str) -> Result<String, std::env::VarError>,
        memory_default: impl FnOnce() -> String,
    ) -> Result<String> {
        let key = match self {
            Self::Memory => PROVIDER_ENV,
            Self::Browser => BROWSER_PROVIDER_ENV,
            Self::Voice => VOICE_PROVIDER_ENV,
        };
        match env(key) {
            Ok(value) => Ok(value),
            Err(std::env::VarError::NotPresent) => Ok(match self {
                Self::Memory => memory_default(),
                Self::Browser => "auto".into(),
                Self::Voice => "auto".into(),
            }),
            Err(_) => bail!("{key} must contain a valid provider name"),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum JevProvider {
    OpenRouter,
    TypeSafe,
    Laya,
    Aimlapi,
    Jcode,
}

impl JevProvider {
    fn name(self) -> &'static str {
        match self {
            Self::OpenRouter => "openrouter",
            Self::TypeSafe => "typesafe",
            Self::Laya => "laya",
            Self::Aimlapi => "aimlapi",
            Self::Jcode => "jcode",
        }
    }

    fn credentials(self) -> (&'static str, &'static str) {
        match self {
            Self::OpenRouter => ("OPENROUTER_API_KEY", "openrouter.env"),
            Self::TypeSafe => ("TYPESAFE_API_KEY", "typesafe.env"),
            Self::Laya => ("LAYA_API_KEY", "laya.env"),
            Self::Aimlapi => ("AIMLAPI_API_KEY", "aimlapi.env"),
            Self::Jcode => (
                crate::subscription_catalog::JCODE_API_KEY_ENV,
                crate::subscription_catalog::JCODE_ENV_FILE,
            ),
        }
    }

    fn max_questions(self) -> usize {
        match self {
            Self::TypeSafe | Self::Laya => TYPESAFE_MAX_QUESTIONS,
            _ => MAX_QUESTIONS,
        }
    }

    fn model(self) -> &'static str {
        match self {
            Self::OpenRouter | Self::Jcode => DEFAULT_MEMORY_JEV_MODEL,
            Self::TypeSafe => "jev-latest",
            Self::Laya => "laya-latest",
            Self::Aimlapi => "typesafe/jev",
        }
    }
}

fn configured_model_override(purpose: JevPurpose) -> Option<String> {
    let (env, configured) = match purpose {
        JevPurpose::Memory => (
            "JCODE_MEMORY_JEV_MODEL",
            crate::config::config().agents.memory_jev_model.clone(),
        ),
        JevPurpose::Browser => (
            "JCODE_BROWSER_JEV_MODEL",
            crate::config::config().agents.browser_jev_model.clone(),
        ),
        JevPurpose::Voice => (
            "JCODE_VOICE_JEV_MODEL",
            crate::config::config().agents.voice_jev_model.clone(),
        ),
    };
    resolve_model_override(jcode_env::var(env).ok(), configured)
}

fn resolve_model_override(
    environment: Option<String>,
    configured: Option<String>,
) -> Option<String> {
    environment
        .or(configured)
        .map(|model| model.trim().to_string())
        .filter(|model| !model.is_empty())
}

fn resolve_jev_model(purpose: JevPurpose, provider: JevProvider) -> String {
    configured_model_override(purpose).unwrap_or_else(|| provider.model().to_string())
}

/// The browser fallback label is shown when no decision request can be created.
pub fn browser_jev_model_label() -> String {
    resolve_jev_model(JevPurpose::Browser, JevProvider::OpenRouter)
}

/// Do not derive Debug: this contains a provider secret.
#[derive(Clone)]
pub struct JevClient {
    client: Client,
    /// Voice only. Typesafe speed is sticky per connection (a slow connection
    /// stays slow), so each hedge needs its own client and connection.
    hedge_clients: Vec<Client>,
    purpose: JevPurpose,
    provider: JevProvider,
    model_id: String,
    api_key: String,
    endpoint: String,
    me_endpoint: Option<String>,
}

impl JevClient {
    pub fn provider_name(&self) -> &str {
        self.provider.name()
    }

    pub fn model_id(&self) -> &str {
        &self.model_id
    }

    /// Largest question batch this route accepts in one request.
    pub(crate) fn max_questions(&self) -> usize {
        self.provider.max_questions()
    }
}

#[cfg(not(test))]
const TRANSIENT_RETRY_DELAYS: [Duration; 2] =
    [Duration::from_millis(600), Duration::from_millis(1800)];
#[cfg(test)]
const TRANSIENT_RETRY_DELAYS: [Duration; 2] = [Duration::from_millis(1), Duration::from_millis(1)];
const MAX_RETRY_AFTER: Duration = Duration::from_secs(5);

#[path = "jev/route_resolution.rs"]
mod route_resolution;

mod transport;

#[cfg(test)]
use route_resolution::{client_builder, resolve_voice_with, resolve_with, trusted_gateway_base};
#[cfg(test)]
use transport::{request_body, request_body_for, request_body_with_model, validate_answers};

#[cfg(test)]
mod route_tests;
#[cfg(test)]
mod tests;
#[cfg(test)]
mod transport_tests;
#[cfg(test)]
mod voice_tests;
