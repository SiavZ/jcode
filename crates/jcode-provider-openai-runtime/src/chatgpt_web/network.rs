// Purpose: Arm prompt substitution and monitor stream progress for an owned ChatGPT turn.
// Invariants: Verify the prompt fingerprint and any reported route. Unknown delivery cannot trigger a resend.
// Outbound module/file tree:
// crates/jcode-provider-openai-runtime/src/chatgpt_web/network.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/provider/chatgpt_web.rs
// ├── crates/jcode-env/src/lib.rs
// ├── crates/jcode-message-types/src/lib.rs
// ├── crates/jcode-provider-openai-runtime/src/chatgpt_web.rs
// ├── crates/jcode-provider-openai-runtime/src/chatgpt_web/markup.rs
// ├── crates/jcode-provider-openai-runtime/src/chatgpt_web/page.rs
// ├── crates/jcode-provider-openai-runtime/src/chatgpt_web/sandbox.rs
// ├── crates/jcode-provider-openai-runtime/src/lib.rs
// ├── external: anyhow [runtime]
// ├── external: serde_json [runtime]
// ├── external: std [runtime]
// └── external: tokio [runtime]
// Inbound consuming file tree:
// crates/jcode-provider-openai-runtime/src/chatgpt_web/network.rs
// ├── crates/jcode-provider-openai-runtime/src/chatgpt_web.rs
// ├── crates/jcode-provider-openai-runtime/src/chatgpt_web/tests.rs
// └── crates/jcode-provider-openai-runtime/src/chatgpt_web/turn.rs

use super::page::{empty_answer_detail, read_transcript};
use super::*;

const NETWORK_POLL_INTERVAL: Duration = Duration::from_millis(250);
const PREVIEW_INTERVAL: Duration = Duration::from_millis(1000);
/// Pro turns finish in the background; their transcript is polled this often.
const BACKGROUND_POLL_INTERVAL: Duration = Duration::from_secs(3);
/// A turn POST normally starts streaming within a few seconds. A sent request
/// gets this long before jcode gives up; ChatGPT can queue busy accounts.
const START_TIMEOUT: Duration = Duration::from_secs(120);
/// If the page has not even sent the turn POST by then, Send is clicked once more.
const UNSENT_RETRY_AFTER: Duration = Duration::from_secs(10);

/// One-line live preview of a streaming web answer: its size and the tail
/// of the latest text, whitespace collapsed.
pub(super) fn stream_preview(label: &str, texts: &[&str], chars: usize) -> String {
    let latest = texts.last().copied().unwrap_or("");
    let flat = latest.split_whitespace().collect::<Vec<_>>().join(" ");
    let tail: String = {
        let count = flat.chars().count();
        flat.chars().skip(count.saturating_sub(60)).collect()
    };
    if tail.is_empty() {
        format!("{label} is writing ({chars} chars)")
    } else {
        format!("{label} is writing ({chars} chars): …{tail}")
    }
}

/// How long a turn whose stream dropped may take to appear in the conversation.
const INTERRUPTED_RECOVERY: Duration = Duration::from_secs(180);

/// The network path is on by default. `JCODE_CHATGPT_WEB_NETWORK=0` forces
/// the composer-only path.
pub(super) fn network_path_enabled() -> bool {
    !matches!(
        jcode_env::var("JCODE_CHATGPT_WEB_NETWORK").as_deref(),
        Ok("0" | "false" | "off")
    )
}

/// Placeholder typed into the composer when the network hook carries the
/// real prompt. Unique per turn, so the hook can match it exactly.
pub(super) fn placeholder_for(stream_key: &str) -> String {
    format!("jcode turn {stream_key}")
}

pub(super) async fn arm_network_send(
    browser: &Tab<'_>,
    stream_key: &str,
    prompt: &str,
) -> Result<()> {
    arm_network_send_route(browser, stream_key, prompt, None).await
}

pub(super) async fn arm_network_send_route(
    browser: &Tab<'_>,
    stream_key: &str,
    prompt: &str,
    route: Option<&Value>,
) -> Result<()> {
    let armed = browser
        .ui(json!({"op":"arm_send", "key": stream_key, "text": prompt, "placeholder": placeholder_for(stream_key), "route": route}))
        .await?;
    anyhow::ensure!(
        armed.get("armed").and_then(Value::as_bool) == Some(true),
        "ChatGPT network hook did not arm"
    );
    Ok(())
}

/// ChatGPT reports the model and thinking level that actually ran. A
/// different model means the request was silently rerouted, so the answer is
/// not from the route the user picked.
pub(super) fn verify_served(answer: &WebAnswer, slug: &str, thinking: Option<&str>) -> Result<()> {
    if let Some(served) = answer.served.as_deref() {
        anyhow::ensure!(
            served == slug,
            "ChatGPT answered with '{served}' instead of the requested '{slug}'"
        );
    }
    if let (Some(served), Some(thinking)) = (answer.served_effort.as_deref(), thinking) {
        anyhow::ensure!(
            served == thinking,
            "ChatGPT used thinking level '{served}' instead of the requested '{thinking}'"
        );
    }
    Ok(())
}

/// Streams the page's own response for this turn. Emits text as it arrives
/// and verifies the request carried exactly jcode's prompt.
pub(super) async fn poll_network_stream(
    browser: &Tab<'_>,
    selected: &ChatGptWebModel,
    effort: Option<&str>,
    stream_key: &str,
    prompt: &str,
    redirect_sandbox: bool,
    tx: &mpsc::Sender<Result<StreamEvent>>,
) -> Result<WebAnswer> {
    let timeout_secs = response_timeout_secs();
    let started = Instant::now();
    let deadline = started + Duration::from_secs(timeout_secs);
    let (expected_length, expected_hash) = utf16_fingerprint(prompt);
    let mut verified = false;
    let mut resent = false;
    let mut streaming_emitted = false;
    let mut last_status_second = 0u64;
    let mut last_preview_chars = 0usize;
    let mut last_preview = Instant::now() - PREVIEW_INTERVAL;
    loop {
        if tx.is_closed() {
            anyhow::bail!("ChatGPT web response consumer was closed");
        }
        if Instant::now() >= deadline {
            anyhow::bail!(
                "{} web response timed out after {timeout_secs} seconds (override with JCODE_CHATGPT_WEB_TIMEOUT_SECS)",
                selected.label
            );
        }
        let state = browser
            .ui(json!({"op":"stream", "key": stream_key}))
            .await
            .context("Failed to read the owned ChatGPT web stream")?;
        if let Some(error) = state.get("sendError").and_then(Value::as_str) {
            anyhow::bail!("ChatGPT web send was refused before reaching the network: {error}");
        }
        // A rejected fetch may follow server acceptance. Without proof of
        // non-delivery, resending could duplicate an at-most-once request.
        if let Some(error) = state.get("fetchError").and_then(Value::as_str) {
            anyhow::bail!(
                "ChatGPT web request transport failed; delivery is unknown and the turn was not resent: {error}"
            );
        }
        if state.get("started").and_then(Value::as_bool) == Some(true) {
            if !verified {
                let substituted = state.get("substituted");
                let length = substituted
                    .and_then(|s| s.get("length"))
                    .and_then(Value::as_u64);
                let hash = substituted
                    .and_then(|s| s.get("hash"))
                    .and_then(Value::as_u64);
                anyhow::ensure!(
                    length == Some(expected_length as u64)
                        && hash == Some(u64::from(expected_hash)),
                    "ChatGPT web request did not carry the exact jcode prompt"
                );
                verified = true;
            }
            if let Some(error) = state.get("error").and_then(Value::as_str) {
                anyhow::bail!("ChatGPT web rejected the request: {error}");
            }
            let served = state
                .get("served")
                .and_then(Value::as_str)
                .map(str::to_string);
            let served_effort = state
                .get("servedEffort")
                .and_then(Value::as_str)
                .map(str::to_string);
            // Its own sandbox call will be run locally, so the rest of this
            // answer would build on the wrong machine. Stop here.
            if let Some(call) = SandboxCall::from_state(&state)
                .filter(|call| redirect_sandbox && sandbox::sandbox_command(&call.code).is_some())
            {
                if let Err(error) = browser.ui(json!({"op":"stop"})).await {
                    jcode_base::logging::warn(&format!(
                        "ChatGPT web could not stop the sandboxed answer: {error:#}"
                    ));
                }
                return Ok(WebAnswer {
                    text: String::new(),
                    builtin: vec!["container.exec".to_string()],
                    sandbox_call: Some(call),
                    served,
                    served_effort,
                });
            }
            let texts: Vec<&str> = state
                .get("texts")
                .and_then(Value::as_array)
                .map_or_else(Vec::new, |texts| {
                    texts.iter().filter_map(Value::as_str).collect()
                });
            if !streaming_emitted && texts.iter().any(|text| !text.trim().is_empty()) {
                send_phase(tx, jcode_message_types::ConnectionPhase::Streaming).await?;
                streaming_emitted = true;
            }
            // Live progress only. Committed text is emitted once the answer is
            // complete, because it may turn out to be a tool envelope or be
            // discarded by the sandbox retry, and emitted text cannot be
            // taken back.
            let streamed: usize = texts.iter().map(|text| text.chars().count()).sum();
            if streamed > last_preview_chars && last_preview.elapsed() >= PREVIEW_INTERVAL {
                last_preview_chars = streamed;
                last_preview = Instant::now();
                send_best_effort(
                    tx,
                    Ok(StreamEvent::StatusDetail {
                        detail: stream_preview(&selected.label, &texts, streamed),
                    }),
                )
                .await;
            }
            if state.get("complete").and_then(Value::as_bool) == Some(true) {
                let text = transcript_answer(&texts);
                let builtin: Vec<String> = state
                    .get("builtin")
                    .and_then(Value::as_array)
                    .map_or_else(Vec::new, |tools| {
                        tools
                            .iter()
                            .filter_map(Value::as_str)
                            .map(str::to_string)
                            .collect()
                    });
                if text.is_empty() {
                    anyhow::bail!(
                        "ChatGPT completed the turn without an assistant response{}",
                        empty_answer_detail(&builtin, &state)
                    );
                }
                // Picker turns re-check the picker; route turns are checked
                // against the model the server reports instead.
                if let Some(effort) = effort {
                    browser.ui(json!({"op":"verify", "label":selected.label, "effort":effort, "requireTemporary":false})).await
                        .context("The requested ChatGPT model or thinking effort changed during the response")?;
                }
                return Ok(WebAnswer {
                    text,
                    builtin,
                    sandbox_call: SandboxCall::from_state(&state),
                    served,
                    served_effort,
                });
            }
            if state.get("done").and_then(Value::as_bool) == Some(true) {
                // The stream ended without a finished assistant message. Pro
                // models run as a background job: the stream closes early
                // and the answer lands in the conversation later. Aborted
                // turns end up here too; the transcript decides which.
                let mut last_reason = String::from("the stream ended before the answer finished");
                if let Some(interrupted) = state.get("interrupted").and_then(Value::as_str) {
                    // The connection dropped ("BodyStreamBuffer was aborted"),
                    // but ChatGPT keeps generating server-side.
                    jcode_base::logging::warn(&format!(
                        "ChatGPT web stream was interrupted ({interrupted}); reading the answer from the conversation"
                    ));
                    last_reason = format!("the stream was interrupted: {interrupted}");
                }
                // An interrupted turn usually lands in the conversation within
                // seconds. If ChatGPT never records it, fail with the reason
                // instead of waiting out the whole response timeout.
                let interrupted = state.get("interrupted").and_then(Value::as_str).is_some();
                let recovery_deadline = if interrupted {
                    deadline.min(Instant::now() + INTERRUPTED_RECOVERY)
                } else {
                    deadline
                };
                while Instant::now() < recovery_deadline {
                    if tx.is_closed() {
                        anyhow::bail!("ChatGPT web response consumer was closed");
                    }
                    match read_transcript(browser, Some(stream_key)).await? {
                        Transcript::Final {
                            text,
                            builtin,
                            sandbox_call,
                        } => {
                            return Ok(WebAnswer {
                                text,
                                builtin,
                                sandbox_call,
                                served,
                                served_effort,
                            });
                        }
                        Transcript::Pending => {}
                        Transcript::Unavailable(reason) => last_reason = reason,
                    }
                    let elapsed = started.elapsed().as_secs();
                    if elapsed >= last_status_second + 10 {
                        last_status_second = elapsed;
                        send_best_effort(
                            tx,
                            Ok(StreamEvent::StatusDetail {
                                detail: format!(
                                    "{} is working in ChatGPT web ({elapsed}s)",
                                    selected.label
                                ),
                            }),
                        )
                        .await;
                    }
                    tokio::time::sleep(BACKGROUND_POLL_INTERVAL).await;
                }
                if interrupted {
                    anyhow::bail!(
                        "{} web stream dropped and ChatGPT did not record the answer within {} seconds ({last_reason})",
                        selected.label,
                        INTERRUPTED_RECOVERY.as_secs()
                    );
                }
                anyhow::bail!(
                    "{} web response timed out after {timeout_secs} seconds while ChatGPT finished it in the background ({last_reason})",
                    selected.label
                );
            }
        } else {
            // No response yet. Either the page never sent the turn POST (the
            // deferred Send click did not take), or ChatGPT accepted it and is
            // slow to answer (queueing, large prompt, heavy load).
            let unsent = state.get("pending").and_then(Value::as_bool) == Some(true);
            let waited = started.elapsed();
            if unsent && !resent && waited > UNSENT_RETRY_AFTER {
                // Nothing reached ChatGPT, so clicking Send again cannot
                // duplicate the turn. The hook is still armed for this key.
                resent = true;
                let outcome = browser
                    .ui(json!({"op":"click_send", "armedKey": stream_key}))
                    .await;
                jcode_base::logging::warn(&format!(
                    "ChatGPT web Send did not reach the page; clicked Send again: {outcome:?}"
                ));
            } else if waited > START_TIMEOUT {
                let cause = if unsent {
                    "the page never sent the request"
                } else {
                    "the request was sent but ChatGPT did not answer"
                };
                match state.get("alert").and_then(Value::as_str) {
                    Some(alert) => anyhow::bail!(
                        "ChatGPT web did not start a response stream within {} seconds ({cause}; page says: {alert})",
                        START_TIMEOUT.as_secs()
                    ),
                    None => anyhow::bail!(
                        "ChatGPT web did not start a response stream within {} seconds ({cause})",
                        START_TIMEOUT.as_secs()
                    ),
                }
            }
        }
        let elapsed = started.elapsed().as_secs();
        if elapsed >= last_status_second + 10 {
            last_status_second = elapsed;
            send_best_effort(
                tx,
                Ok(StreamEvent::StatusDetail {
                    detail: format!("{} is working in ChatGPT web ({elapsed}s)", selected.label),
                }),
            )
            .await;
        }
        tokio::time::sleep(NETWORK_POLL_INTERVAL).await;
    }
}
