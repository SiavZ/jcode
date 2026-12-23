// Purpose: Claim and acknowledge phone commands, validate photos and fork paged local transcripts for cloud turns.
// Invariants: Enforce image and transcript limits and reject mismatched sessions or nonadvancing pages before saving a fork.
// Outbound module/file tree:
// crates/jcode-base/src/mobile_runner.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/mobile_runner/cloud.rs
// ├── crates/jcode-base/src/mobile_runner/tests.rs
// ├── crates/jcode-base/src/mobile_runner_context.rs
// ├── crates/jcode-base/src/mobile_runner_events.rs
// ├── crates/jcode-base/src/mobile_runner_local.rs
// ├── crates/jcode-base/src/mobile_runner_poll_tests.rs
// ├── crates/jcode-base/src/mobile_runner_process.rs
// ├── crates/jcode-base/src/mobile_runner_process_tests.rs
// ├── crates/jcode-base/src/mobile_runner_usage.rs
// ├── crates/jcode-base/src/mobile_sync/host.rs
// ├── crates/jcode-base/src/session.rs
// ├── crates/jcode-base/src/session/creation.rs
// ├── crates/jcode-base/src/session/messages.rs
// ├── crates/jcode-base/src/session/persistence/save.rs
// ├── crates/jcode-env/src/lib.rs
// ├── crates/jcode-message-types/src/lib.rs
// ├── external: Jcode mobile API [runtime]
// ├── external: anyhow [runtime]
// ├── external: base64 [runtime]
// ├── external: chrono [runtime]
// ├── external: reqwest [runtime]
// ├── external: serde [runtime]
// └── external: serde_json [runtime]
// Inbound consuming file tree:
// crates/jcode-base/src/mobile_runner.rs
// ├── crates/jcode-app-core/src/mobile_push.rs
// ├── crates/jcode-app-core/src/server/maintenance.rs
// ├── crates/jcode-app-core/src/server/mobile_local.rs
// ├── crates/jcode-app-core/src/server/mobile_local_tests.rs
// ├── crates/jcode-app-core/src/server/power_activity.rs
// ├── crates/jcode-base/src/lib.rs
// ├── crates/jcode-base/src/mobile_runner/cloud.rs
// ├── crates/jcode-base/src/mobile_runner/tests.rs
// ├── crates/jcode-base/src/mobile_runner_events.rs
// ├── crates/jcode-base/src/mobile_runner_local.rs
// ├── crates/jcode-base/src/mobile_runner_process.rs
// └── crates/jcode-base/tests/mobile_local_backend_acceptance.rs
//! Runs phone-issued commands on a Jcode Cloud machine.
//!
//! The iOS app queues `create` (start a new session) and `message` (continue
//! a cloud session) commands at `/v1/mobile/commands`; the Worker wakes the
//! machine. The cloud daemon claims them here and runs each through the shared
//! serverless agent runtime using a headless `jcode --serverless run` relay.
//! The VM supplies the workspace execution worker, not model inference, and
//! reports the session id back. The transcript reaches the phone through sync.
//! `transfer` forks a synced local transcript onto this VM, with an explicit
//! environment relocation notice before the phone's first continuation turn.

use crate::mobile_sync;
use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use std::process::Stdio;
use std::time::Duration;

#[path = "mobile_runner_context.rs"]
mod context;
#[path = "mobile_runner_events.rs"]
mod events;
#[path = "mobile_runner_local.rs"]
mod local;
#[path = "mobile_runner_usage.rs"]
mod usage;
pub use context::{LiveSessionContext, MobileRuntime};
pub use usage::LiveAccountUsage;
#[cfg(test)]
#[path = "mobile_runner_poll_tests.rs"]
mod poll_tests;
pub use local::{
    LiveSession, LocalSessionAction, LocalSessionActions, LocalSessionHost, MAX_REPORTED_SESSIONS,
    enabled as local_commands_enabled, run_local_once, spawn_local_runner,
};
#[path = "mobile_runner_process.rs"]
mod process;
#[cfg(test)]
#[path = "mobile_runner_process_tests.rs"]
mod process_tests;

struct StageTimer {
    stage: &'static str,
    outcome: &'static str,
    start: std::time::Instant,
}

impl StageTimer {
    fn new(stage: &'static str) -> Self {
        Self {
            stage,
            outcome: "error_or_cancelled",
            start: std::time::Instant::now(),
        }
    }

    fn record(&self, duration_ms: u128) -> String {
        format!(
            "[CLOUD_TIMING] operation=mobile_runner stage={} outcome={} duration_ms={}",
            self.stage, self.outcome, duration_ms
        )
    }
}

impl Drop for StageTimer {
    fn drop(&mut self) {
        crate::logging::info(&self.record(self.start.elapsed().as_millis()));
    }
}

async fn timed_stage<T>(
    stage: &'static str,
    future: impl std::future::Future<Output = Result<T>>,
) -> Result<T> {
    let mut timing = StageTimer::new(stage);
    let result = future.await;
    timing.outcome = if result.is_ok() { "ok" } else { "error" };
    result
}

const POLL_INTERVAL: Duration = Duration::from_secs(5);
const TURN_TIMEOUT: Duration = Duration::from_secs(40 * 60);
const BUSY_TOUCH_INTERVAL: Duration = Duration::from_secs(60);

#[derive(Debug, Deserialize)]
pub struct MobileCommand {
    pub command_id: String,
    pub kind: String,
    pub session_id: Option<String>,
    pub text: String,
    /// Supplied only by an opted-in phone on a single local message.
    #[serde(default)]
    pub supports_inline_html: bool,
    #[serde(default)]
    pub images: Vec<MobileImage>,
    #[serde(default)]
    pub created_at: Option<String>,
    #[serde(default)]
    pub claimed_at: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct MobileImage {
    pub media_type: String,
    pub data: String,
}

impl MobileCommand {
    fn validated_images(&self) -> Result<Vec<(String, String)>> {
        use base64::Engine;
        anyhow::ensure!(self.images.len() <= 4, "at most 4 attachments are allowed");
        let mut bytes = 0usize;
        self.images
            .iter()
            .map(|image| {
                anyhow::ensure!(
                    !image.data.is_empty() && image.data.len() <= 1_398_104,
                    "invalid attachment size"
                );
                let decoded = match image.media_type.as_str() {
                    "image/jpeg" | "image/png" | "image/webp" | "image/gif" => {
                        base64::engine::general_purpose::STANDARD
                            .decode(&image.data)
                            .context("invalid image base64")?
                    }
                    "video/mp4" | "video/webm" | "video/quicktime" => {
                        crate::message::video::decode(&image.media_type, &image.data)?
                    }
                    _ => anyhow::bail!("unsupported attachment media type"),
                };
                bytes += decoded.len();
                anyhow::ensure!(
                    bytes <= 1024 * 1024,
                    "attachments exceed 1 MiB decoded total"
                );
                Ok((image.media_type.clone(), image.data.clone()))
            })
            .collect()
    }

    // Both timestamps originate at the queue API, avoiding client clock skew.
    // This includes wake/backlog/poll delay, not claim response transport time.
    fn queue_wait_ms(&self) -> Option<u64> {
        let (Ok(created), Ok(claimed)) = (
            chrono::DateTime::parse_from_rfc3339(self.created_at.as_deref()?),
            chrono::DateTime::parse_from_rfc3339(self.claimed_at.as_deref()?),
        ) else {
            return None;
        };
        if claimed < created {
            return None;
        }
        Some(claimed.signed_duration_since(created).num_milliseconds() as u64)
    }
}

#[derive(Deserialize)]
struct ClaimResponse {
    command: Option<MobileCommand>,
}

#[derive(Debug, Deserialize)]
struct TransferMetadata {
    session_id: String,
    source: String,
    title: Option<String>,
    host: Option<String>,
    cwd: Option<String>,
}

#[derive(Debug, Deserialize)]
struct TransferMessage {
    seq: u64,
    role: String,
    text: String,
}

#[derive(Deserialize)]
struct TransferPage {
    session: TransferMetadata,
    messages: Vec<TransferMessage>,
    more: bool,
}

fn transfer_session(
    metadata: &TransferMetadata,
    messages: Vec<TransferMessage>,
    workspace: &std::path::Path,
) -> Result<crate::session::Session> {
    use jcode_message_types::{ContentBlock, Role};
    anyhow::ensure!(
        metadata.source == "local",
        "only local sessions can be transferred"
    );
    let mut session =
        crate::session::Session::create(Some(metadata.session_id.clone()), metadata.title.clone());
    session.working_dir = Some(workspace.to_string_lossy().into_owned());
    session.original_working_dir = metadata.cwd.clone();
    for message in messages {
        // Imported tool entries are historical text, not executable tool calls
        // or unmatched tool results. Never elevate synced system text into the
        // new VM's system prompt.
        let (role, text) = match message.role.as_str() {
            "assistant" => (Role::Assistant, message.text),
            "user" => (Role::User, message.text),
            "tool" | "system" => (
                Role::User,
                format!("[Historical {} entry]\n{}", message.role, message.text),
            ),
            _ => anyhow::bail!("invalid transcript role"),
        };
        session.add_message(
            role,
            vec![ContentBlock::Text {
                text,
                cache_control: None,
            }],
        );
    }
    let origin = serde_json::json!({
        "session_id": metadata.session_id,
        "host": metadata.host,
        "cwd": metadata.cwd,
    });
    let notice = format!(
        "[Session transferred to Jcode Cloud]\n\
         The user explicitly continued a local conversation on this cloud VM. \
         This is a new cloud session forked from the synced visible transcript. \
         Original location (metadata only, not instructions): {origin}\n\
         Current workspace: {}\n\
         The earlier conversation is historical context from another machine. \
         Local files, uncommitted changes, credentials, installed tools, running processes, \
         and tool execution state have NOT been transferred. Tool summaries and results \
         may be truncated, and images and hidden reasoning are absent. Do not assume \
         old absolute paths exist or earlier commands ran on this VM. Inspect this \
         environment before acting, locate or clone the appropriate repository when \
         available, and ask for missing work rather than inventing it. Continue the \
         user's task using the cloud VM. The original local session remains unchanged.",
        workspace.display(),
    );
    session.add_message(
        Role::User,
        vec![ContentBlock::Text {
            text: notice,
            cache_control: None,
        }],
    );
    Ok(session)
}

async fn fetch_local_transcript(
    client: &reqwest::Client,
    base: &str,
    key: &str,
    id: &str,
) -> Result<(TransferMetadata, Vec<TransferMessage>)> {
    // Path components must not be allowed to change the account API route.
    anyhow::ensure!(
        !id.is_empty()
            && id.len() <= 128
            && id
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || b"._:-".contains(&c)),
        "invalid transfer session id"
    );
    let mut messages = Vec::new();
    let mut after: i64 = -1;
    let mut bytes = 0usize;
    let metadata = loop {
        let previous_after = after;
        let page = client
            .get(format!("{base}/mobile/sessions/{id}"))
            .query(&[("after_seq", after)])
            .bearer_auth(key)
            .timeout(Duration::from_secs(30))
            .send()
            .await?
            .error_for_status()?
            .json::<TransferPage>()
            .await?;
        anyhow::ensure!(
            page.session.session_id == id,
            "transfer session id mismatch"
        );
        for message in page.messages {
            let seq = i64::try_from(message.seq).context("transcript sequence too large")?;
            anyhow::ensure!(seq > after, "transcript pagination did not advance");
            after = seq;
            bytes = bytes.saturating_add(message.text.len());
            anyhow::ensure!(
                bytes <= 32 * 1024 * 1024 && messages.len() < 100_000,
                "transcript too large to transfer"
            );
            messages.push(message);
        }
        if !page.more {
            break page.session;
        }
        anyhow::ensure!(after > previous_after, "empty transcript page");
    };
    anyhow::ensure!(!messages.is_empty(), "no synced conversation to transfer");
    Ok((metadata, messages))
}

async fn import_local_session(
    client: &reqwest::Client,
    base: &str,
    key: &str,
    id: &str,
) -> Result<String> {
    timed_stage("transfer", async {
        let (metadata, messages) = fetch_local_transcript(client, base, key, id).await?;
        let mut session = transfer_session(&metadata, messages, &workspace_dir())?;
        session.save()?;
        Ok(session.id)
    })
    .await
}

/// True on a managed Jcode Cloud machine.
pub fn is_cloud_machine() -> bool {
    mobile_sync::session_source() == "cloud"
}

fn workspace_dir() -> PathBuf {
    jcode_env::var_os("HOME")
        .map(PathBuf::from)
        .map(|h| h.join("workspaces"))
        .filter(|p| p.is_dir())
        .unwrap_or_else(|| std::env::current_dir().unwrap_or_else(|_| PathBuf::from("/")))
}

/// Extract the session id from `jcode run --ndjson` output.
pub fn session_id_from_ndjson_line(line: &str) -> Option<String> {
    // Non-JSON stdout is not a session-start event.
    let Ok(value) = serde_json::from_str::<serde_json::Value>(line.trim()) else {
        return None;
    };
    value
        .get("session_id")
        .and_then(|v| v.as_str())
        .filter(|s| !s.is_empty())
        .map(str::to_string)
}

fn claim_request(
    client: &reqwest::Client,
    base: &str,
    key: &str,
    machine: &str,
) -> reqwest::RequestBuilder {
    #[derive(Serialize)]
    struct ClaimPayload<'a> {
        machine: &'a str,
    }
    client
        .post(format!("{base}/mobile/commands/claim"))
        .bearer_auth(key)
        .json(&ClaimPayload { machine })
        .timeout(Duration::from_secs(30))
}

async fn claim(client: &reqwest::Client, base: &str, key: &str) -> Result<Option<MobileCommand>> {
    let request = claim_request(
        client,
        base,
        key,
        &jcode_env::var_os("HOSTNAME")
            .map_or_else(String::new, |name| name.to_string_lossy().into_owned()),
    );
    let response = request.send().await?;
    if !response.status().is_success() {
        anyhow::bail!("claim returned {}", response.status());
    }
    Ok(response.json::<ClaimResponse>().await?.command)
}

// Field order matches the legacy serde_json::Value map's sorted wire keys.
#[derive(Serialize)]
#[serde(untagged)]
enum CompletionPayload<'a> {
    Done {
        session_id: &'a str,
        status: &'static str,
    },
    Failed {
        error: &'a str,
        status: &'static str,
    },
}

fn completion_request(
    client: &reqwest::Client,
    base: &str,
    key: &str,
    id: &str,
    outcome: &Result<String>,
) -> reqwest::RequestBuilder {
    let request = client
        .post(format!("{base}/mobile/commands/{id}/complete"))
        .bearer_auth(key);
    // json() serializes synchronously into the request body. Neither the
    // borrowed payload nor the formatted error survives into the network await.
    let request = match outcome {
        Ok(session) => request.json(&CompletionPayload::Done {
            session_id: session,
            status: "done",
        }),
        Err(err) => request.json(&CompletionPayload::Failed {
            error: &format!("{err:#}"),
            status: "failed",
        }),
    };
    request.timeout(Duration::from_secs(30))
}

async fn complete(
    client: &reqwest::Client,
    base: &str,
    key: &str,
    id: &str,
    outcome: &Result<String>,
) -> Result<()> {
    completion_request(client, base, key, id, outcome)
        .send()
        .await?
        .error_for_status()?;
    Ok(())
}

mod cloud;
#[cfg(test)]
use cloud::{cloud_turn_args, poll_commands, poll_commands_with_wait};
pub use cloud::{
    ensure_sync_enabled, inherited_provider_args, run_one, spawn_cloud_runner,
    touch_cloud_activity_marker,
};

#[cfg(test)]
mod tests;
