// Purpose: Read live progress, interpret terminal outcomes and validate returned usage.
// Invariants: Require complete event frames and distinguish terminal errors from account repair requests.
// Outbound module/file tree:
// crates/jcode-app-core/src/serverless_client_helpers_02.rs
// ├── crates/jcode-app-core/src/network_retry.rs
// ├── crates/jcode-app-core/src/serverless_client.rs
// ├── crates/jcode-app-core/src/serverless_client/exact_route.rs
// ├── crates/jcode-app-core/src/serverless_client/live_relay.rs
// ├── crates/jcode-app-core/src/serverless_client/routing_consent.rs
// ├── crates/jcode-app-core/src/serverless_client/usage_notice.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/protocol.rs
// ├── crates/jcode-provider-core/src/lib.rs
// ├── crates/jcode-provider-core/src/transport.rs
// ├── crates/jcode-serverless/src/gateway.rs
// ├── external: anyhow [runtime]
// ├── external: futures [runtime]
// ├── external: reqwest [runtime]
// ├── external: serde [runtime]
// ├── external: serde_json [runtime]
// ├── external: serverless gateway [runtime]
// ├── external: std [runtime]
// ├── external: tokio [runtime]
// └── external: uuid [runtime]
// Inbound consuming file tree:
// crates/jcode-app-core/src/serverless_client_helpers_02.rs
// ├── crates/jcode-app-core/src/serverless_client.rs
// ├── crates/jcode-app-core/src/serverless_client/completion.rs
// ├── crates/jcode-app-core/src/serverless_client/exact_route/tests/receipts.rs
// ├── crates/jcode-app-core/src/serverless_client/handoff.rs
// ├── crates/jcode-app-core/src/serverless_client/handoff_tests.rs
// └── crates/jcode-app-core/src/serverless_client_tests.rs
use super::*;

use jcode_serverless::gateway::ResponseUsage;
use reqwest::StatusCode;

#[derive(serde::Deserialize)]
pub(super) struct FinishedTurn {
    pub response: String,
    pub served_account: Option<String>,
    pub served_model: Option<String>,
    pub response_usage: Option<ResponseUsage>,
}

impl FinishedTurn {
    /// Counter layout describes the native transport, never the model id. A
    /// delegated worker has its own local evidence and cannot use this path.
    pub(super) fn native_usage(&self, provider: &str) -> Option<ResponseUsage> {
        let mut usage = self.response_usage?;
        let model = self.served_model.as_deref()?;
        if !matches!(provider, "openai" | "anthropic")
            || !jcode_serverless::gateway::valid_served_model(model)
            || !exact_route::compatible(provider, None, model)
            || usage.is_empty()
        {
            return None;
        }
        let layout = jcode_provider_core::input_includes_cache(provider)?;
        if usage
            .input_includes_cache
            .is_some_and(|included| included != layout)
        {
            return None;
        }
        usage.input_includes_cache = Some(layout);
        Some(usage)
    }
}

pub(super) enum TurnOutcome {
    Finished(FinishedTurn),
    Handoff(String),
}

impl TurnOutcome {
    pub(super) fn parse(status: StatusCode, body: &str) -> Result<Self> {
        #[derive(serde::Deserialize)]
        #[serde(deny_unknown_fields)]
        struct Handoff {
            handoff: String,
        }
        anyhow::ensure!(
            status == StatusCode::OK,
            "hosted turn outcome unknown: unexpected turn response status"
        );
        // Deserialize the original bytes into the chosen shape to catch
        // duplicate fields, which a Value alone would silently overwrite.
        let value: serde_json::Value = serde_json::from_str(body)
            .context("hosted turn outcome unknown: unreadable turn response")?;
        anyhow::ensure!(
            value.is_object(),
            "hosted turn outcome unknown: malformed turn response"
        );
        if value.get("handoff").is_some() {
            let Handoff { handoff } = serde_json::from_str(body)
                .context("hosted turn outcome unknown: ambiguous handoff")?;
            anyhow::ensure!(
                uuid::Uuid::parse_str(&handoff).is_ok() && handoff.len() == 36,
                "hosted turn outcome unknown: invalid handoff token"
            );
            return Ok(Self::Handoff(handoff));
        }
        serde_json::from_str(body)
            .map(Self::Finished)
            .context("hosted turn outcome unknown: unreadable turn response")
    }
}

/// Read a streaming turn response: forward live progress, then return the
/// terminal event's status and body, identical to a non-streaming reply.
pub(super) async fn read_turn_events(
    body: impl futures::io::AsyncRead + Unpin,
    progress: Option<&ProgressSender>,
    observed: &mut bool,
    sync_vault: impl std::future::Future<Output = ()>,
    can_lookup: bool,
) -> Result<(reqwest::StatusCode, String)> {
    use futures::io::{AsyncBufReadExt, BufReader};

    #[derive(serde::Deserialize)]
    #[serde(tag = "type", rename_all = "snake_case")]
    enum Event {
        Progress {
            text: Option<String>,
            served_account: Option<String>,
            served_model: Option<String>,
            execution_machine: Option<String>,
            #[serde(default)]
            seq: u64,
            #[serde(default)]
            vault_sync_requested: bool,
            #[serde(default)]
            silent_video_preview: bool,
            #[serde(default)]
            committed: bool,
            #[serde(default)]
            events: Vec<serde_json::Value>,
            worker_live:
                Option<std::collections::BTreeMap<String, crate::protocol::SwarmLiveStatus>>,
            input_tokens: Option<u64>,
            output_tokens: Option<u64>,
        },
        End {
            status: String,
            body: String,
        },
        #[serde(other)]
        Unknown,
    }

    // One data line per gateway frame. Wait for a complete blank-line
    // delimiter (LF or CRLF) before trusting an end event or handoff token.
    let mut reader = BufReader::new(body);
    let mut buffer = String::new();
    let mut pending = None;
    let mut sync_vault = Some(sync_vault);
    let mut offset = ProgressOffset::default();
    loop {
        buffer.clear();
        // The gateway sends a heartbeat every 15s even during long tools.
        // A lost route can leave TCP open without delivering EOF or an error.
        let read = reader.read_line(&mut buffer);
        if can_lookup {
            tokio::time::timeout(Duration::from_secs(60), read)
                .await
                .unwrap_or_else(|_| Err(io::ErrorKind::TimedOut.into()))
        } else {
            read.await
        }
        .context("hosted turn outcome unknown: turn stream interrupted")?;
        // A close-delimited response can end mid-JSON without an I/O error.
        // Never parse a partial last line as an event or a terminal delimiter.
        let Some(line) = buffer.strip_suffix('\n') else {
            break;
        };
        let line = line.strip_suffix('\r').unwrap_or(line);
        if let Some(data) = line.strip_prefix("data:") {
            anyhow::ensure!(
                pending.is_none(),
                "hosted turn outcome unknown: ambiguous turn event"
            );
            pending = Some(
                serde_json::from_str::<Event>(data)
                    .context("hosted turn outcome unknown: malformed turn event")?,
            );
        }
        if !line.is_empty() {
            continue;
        }
        match pending.take() {
            Some(Event::Progress {
                text,
                served_account,
                served_model,
                execution_machine,
                seq,
                vault_sync_requested,
                silent_video_preview,
                committed,
                events,
                worker_live,
                input_tokens,
                output_tokens,
            }) => {
                // Keep counters for the work/replay fence, never settlement.
                // A sparse delta may already describe the next request.
                let mut frame = jcode_serverless::gateway::LiveTurnProgress {
                    served_account,
                    served_model,
                    execution_machine,
                    seq,
                    committed,
                    silent_video_preview,
                    input_tokens,
                    output_tokens,
                    ..Default::default()
                };
                let workers_changed = worker_live.is_some();
                if let Some(workers) = worker_live {
                    frame.worker_live = workers;
                }
                if let Some(text) = text {
                    frame.text = text;
                }
                // A new or malformed display event may represent work the
                // client cannot render. It is not permission to resubmit.
                for item in events {
                    match serde_json::from_value(item) {
                        Ok(event) => frame.events.push(event),
                        Err(_) => *observed = true,
                    }
                }
                *observed = *observed || frame.observed_work();
                if let Some(progress) = progress
                    && progress
                        .send(offset.delta(frame, workers_changed))
                        .await
                        .is_err()
                {
                    anyhow::bail!("hosted turn outcome unknown: progress receiver disconnected");
                }
                // Only the live, fully delimited SSE frame can request sync.
                // Receipts, polled progress, end events and tool text cannot.
                if vault_sync_requested
                    && *observed
                    && let Some(sync) = sync_vault.take()
                {
                    sync.await;
                }
            }
            Some(Event::End { status, body }) => {
                let code = status
                    .split_once(' ')
                    .map_or(status.as_str(), |(code, _)| code);
                let code = reqwest::StatusCode::from_bytes(code.as_bytes())
                    .context("hosted turn outcome unknown: malformed turn status")?;
                anyhow::ensure!(
                    (status == code.as_str() || status == code.to_string())
                        && !body.trim().is_empty(),
                    "hosted turn outcome unknown: malformed terminal event"
                );
                return Ok((code, body));
            }
            Some(Event::Unknown) => *observed = true,
            None => {}
        }
    }
    Err(io::Error::from(io::ErrorKind::UnexpectedEof))
        .context("hosted turn outcome unknown: turn stream ended without a result")
}

/// Interpret a finished turn's HTTP status and body.
pub(super) fn turn_outcome(status: reqwest::StatusCode, body: String) -> Result<TurnOutcome> {
    if !status.is_success() {
        // Do not let a nested usage notice, consent payload or legacy BYOK
        // status turn a terminal receipt into a retry or a vault mutation.
        if crate::network_retry::hosted_turn_stop(&body).is_some() {
            anyhow::bail!("turn failed ({status}): {}", body.trim());
        }
        if let Some(prompt) = routing_consent::from_response(&body) {
            anyhow::bail!("{}", prompt.to_error_message());
        }
        if body.trim() == "turn execution or persistence failed: exact route account unavailable" {
            anyhow::bail!(
                "The selected serverless account is unavailable. Check its quota and vault connection in /account, or select another uploaded account in /model."
            );
        }
        let status = effective_turn_failure_status(status, &body);
        let missing_account = status == reqwest::StatusCode::CONFLICT
            && body.trim()
                == "turn execution or persistence failed: selected serverless account is not in the uploaded vault";
        let notice = usage_notice::from_response(status, &body);
        if missing_account || notice.is_some() {
            // A valid grant does not guarantee the tenant still has the same
            // vault inventory. Force the next launch to exchange local routes.
            if let Some(path) = grant_cache_path()
                && let Err(error) = std::fs::remove_file(path)
                && error.kind() != std::io::ErrorKind::NotFound
            {
                crate::logging::warn(&format!(
                    "could not invalidate serverless grant cache: {error}"
                ));
            }
        }
        if missing_account {
            anyhow::bail!(
                "{MISSING_VAULT_ACCOUNT} Check /login or select an available account with /model before sending again."
            );
        }
        if let Some(notice) = notice {
            anyhow::bail!("{notice}");
        }
        // An intermediary 5xx or a failure to save a completed response is
        // not a pre-connect failure. Never start another whole turn for it.
        if status.is_server_error()
            && (status != reqwest::StatusCode::BAD_GATEWAY
                || !body
                    .trim()
                    .starts_with("turn execution or persistence failed: "))
        {
            anyhow::bail!(
                "hosted turn outcome unknown: turn failed ({status}): {}",
                body.trim()
            );
        }
        anyhow::bail!("turn failed ({status}): {}", body.trim());
    }
    TurnOutcome::parse(status, &body)
}
/// Compatibility for gateways that do not advertise streaming responses.
pub(super) async fn poll_turn_progress(
    client: &reqwest::Client,
    gateway_url: &str,
    session_id: &str,
    grant: &str,
    turn_id: &str,
    progress: &ProgressSender,
    observed: &mut bool,
) {
    let url = format!(
        "{}/v1/sessions/{session_id}/turns/{turn_id}/progress",
        gateway_url.trim_end_matches('/')
    );
    let mut last_seq = 0;
    let mut misses = 0u32;
    let mut interval = tokio::time::interval(Duration::from_millis(150));
    interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    loop {
        interval.tick().await;
        let response = client
            .get(&url)
            .header(GRANT_HEADER, grant)
            .header(jcode_serverless::gateway::SERVING_MODEL_HEADER, "1")
            .timeout(Duration::from_secs(5))
            .send()
            .await;
        let snapshot = match response {
            Ok(r) if r.status().is_success() => r
                .json::<jcode_serverless::gateway::LiveTurnProgress>()
                .await
                .map_or_else(
                    |error| {
                        crate::logging::warn(&format!("Gateway live progress malformed: {error}"));
                        None
                    },
                    Some,
                ),
            _ => None,
        };
        match snapshot {
            Some(snapshot) => {
                *observed = *observed || snapshot.observed_work();
                misses = 0;
                if snapshot.seq > last_seq {
                    last_seq = snapshot.seq;
                    if progress.send(Progress::Snapshot(snapshot)).await.is_err() {
                        return;
                    }
                }
            }
            // The turn may not be registered yet, or the gateway predates the
            // endpoint. Back off instead of hammering an old gateway.
            None => {
                misses += 1;
                if misses > 10 {
                    tokio::time::sleep(Duration::from_secs(3)).await;
                }
            }
        }
    }
}

/// Older gateways wrapped every execution failure in HTTP 502. Recover the
/// explicit upstream BYOK 4xx status so connection recovery does not mask a
/// rate limit or dead credential while a runtime rollout is still in progress.
/// Do not reinterpret unrelated gateway failures or numbers in provider prose.
pub(super) fn effective_turn_failure_status(
    status: reqwest::StatusCode,
    body: &str,
) -> reqwest::StatusCode {
    if status != reqwest::StatusCode::BAD_GATEWAY {
        return status;
    }
    let Some(detail) = body
        .trim()
        .strip_prefix("turn execution or persistence failed: ")
    else {
        return status;
    };
    if let Some(code) = jcode_provider_core::transport::native_http_status(detail)
        && let Ok(code) = reqwest::StatusCode::from_u16(code)
        && code.is_client_error()
    {
        return code;
    }
    let Some((_, upstream)) = detail.split_once(" BYOK error (") else {
        return status;
    };
    let Some((upstream, _)) = upstream.split_once(')') else {
        return status;
    };
    if let Some(raw) = upstream.split_whitespace().next()
        && let Ok(number) = raw.parse::<u16>()
        && let Ok(code) = reqwest::StatusCode::from_u16(number)
        && code.is_client_error()
    {
        code
    } else {
        status
    }
}
