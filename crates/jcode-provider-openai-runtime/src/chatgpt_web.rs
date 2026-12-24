// Purpose: Share temporary tab handles, response types and event delivery across browser turns.
// Invariants: Tab requests use the owning instance and page. Prompt fingerprints count UTF-16 code units.
// Outbound module/file tree:
// crates/jcode-provider-openai-runtime/src/chatgpt_web.rs
// ├── crates/jcode-base/src/provider/chatgpt_web.rs
// ├── crates/jcode-base/src/provider/chatgpt_web_instance.rs
// ├── crates/jcode-env/src/lib.rs
// ├── crates/jcode-message-types/src/lib.rs
// ├── crates/jcode-provider-openai-runtime/src/chatgpt_web/envelope_tests.rs
// ├── crates/jcode-provider-openai-runtime/src/chatgpt_web/markup.rs
// ├── crates/jcode-provider-openai-runtime/src/chatgpt_web/network.rs
// ├── crates/jcode-provider-openai-runtime/src/chatgpt_web/page.rs
// ├── crates/jcode-provider-openai-runtime/src/chatgpt_web/protocol.rs
// ├── crates/jcode-provider-openai-runtime/src/chatgpt_web/refusal.rs
// ├── crates/jcode-provider-openai-runtime/src/chatgpt_web/sandbox.rs
// ├── crates/jcode-provider-openai-runtime/src/chatgpt_web/tests.rs
// ├── crates/jcode-provider-openai-runtime/src/chatgpt_web/turn.rs
// ├── external: anyhow [runtime]
// ├── external: serde_json [runtime]
// ├── external: std [runtime]
// └── external: tokio [runtime]
// Inbound consuming file tree:
// crates/jcode-provider-openai-runtime/src/chatgpt_web.rs
// ├── crates/jcode-provider-openai-runtime/src/chatgpt_web/envelope_tests.rs
// ├── crates/jcode-provider-openai-runtime/src/chatgpt_web/network.rs
// ├── crates/jcode-provider-openai-runtime/src/chatgpt_web/page.rs
// ├── crates/jcode-provider-openai-runtime/src/chatgpt_web/protocol.rs
// ├── crates/jcode-provider-openai-runtime/src/chatgpt_web/tests.rs
// ├── crates/jcode-provider-openai-runtime/src/chatgpt_web/turn.rs
// ├── crates/jcode-provider-openai-runtime/src/lib.rs
// └── crates/jcode-provider-openai-runtime/src/provider_setup.rs

use super::send_best_effort;
use anyhow::{Context, Result};
use jcode_base::provider::chatgpt_web::ChatGptWebModel;
use jcode_base::provider::chatgpt_web_instance as web_instance;
use jcode_message_types::{ContentBlock, Message, Role, StreamEvent, ToolDefinition};
use sandbox::SandboxCall;
use serde_json::{Value, json};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use tokio::sync::{Mutex, mpsc};

mod markup;
mod network;
mod page;
mod protocol;
mod refusal;
mod sandbox;
mod turn;

use markup::{TOOL_CALL_END, TOOL_CALL_START, transcript_answer};

static TOOL_CALL_SEQUENCE: AtomicU64 = AtomicU64::new(1);

/// Per-provider browser state. A single provider instance serializes turns that
/// each run in an isolated, temporary browser fork. Provider forks get a fresh
/// state, so parallel jcode agents do not cross streams.
pub(crate) struct ChatGptWebState {
    turn_lock: Mutex<()>,
}

fn response_timeout_secs() -> u64 {
    match jcode_env::var("JCODE_CHATGPT_WEB_TIMEOUT_SECS") {
        Ok(value) => value.parse::<u64>().unwrap_or(900).max(30),
        Err(_) => 900,
    }
}

async fn send_phase(
    tx: &mpsc::Sender<Result<StreamEvent>>,
    phase: jcode_message_types::ConnectionPhase,
) -> Result<()> {
    tx.send(Ok(StreamEvent::ConnectionPhase { phase }))
        .await
        .map_err(|_| anyhow::anyhow!("ChatGPT web response consumer was closed"))
}

/// An owned page in jcode's private, invisible ChatGPT browser.
struct Tab<'a> {
    instance: &'a web_instance::Instance,
    page: &'a web_instance::Page,
    /// Set once any page state shows sandbox use.
    sandbox_ran: &'a AtomicBool,
}

impl Tab<'_> {
    async fn ui(&self, request: Value) -> Result<Value> {
        let state = web_instance::ui_request(self.instance, self.page, &request).await?;
        if sandbox::sandbox_ran(&state) {
            self.sandbox_ran.store(true, Ordering::Relaxed);
        }
        Ok(state)
    }
}

enum Transcript {
    /// The raw visible answer of the finished turn, the ChatGPT built-in
    /// tools (message recipients) the model used for it, and its first
    /// sandbox shell call, if any.
    Final {
        text: String,
        builtin: Vec<String>,
        sandbox_call: Option<SandboxCall>,
    },
    /// The backend has not recorded the end of the turn yet.
    Pending,
    /// The transcript cannot be read at all.
    Unavailable(String),
}

/// A finished web answer.
#[derive(Debug, Clone, PartialEq, Eq)]
struct WebAnswer {
    text: String,
    /// ChatGPT built-in tools used for this answer. Empty when unknown.
    builtin: Vec<String>,
    /// The first `container.exec` call, which jcode can run locally instead.
    sandbox_call: Option<SandboxCall>,
    /// Model slug and thinking level the server reports it used, when known.
    served: Option<String>,
    served_effort: Option<String>,
}

struct ParsedToolCall {
    name: String,
    /// Tool arguments. A malformed envelope keeps its tool name with a string
    /// here, so the agent returns a schema correction to the model instead
    /// of the whole turn failing.
    input: Value,
}

/// A web answer split into visible text and the jcode tool calls it requests.
struct ParsedResponse {
    text: String,
    calls: Vec<ParsedToolCall>,
}

fn utf16_fingerprint(value: &str) -> (usize, u32) {
    let mut hash = 2_166_136_261u32;
    let mut len = 0usize;
    for code_unit in value.encode_utf16() {
        hash = (hash ^ u32::from(code_unit)).wrapping_mul(16_777_619);
        len += 1;
    }
    (len, hash)
}

#[cfg(test)]
use protocol::parse_response;
#[cfg(test)]
mod envelope_tests;
#[cfg(test)]
mod tests;
