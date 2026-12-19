// Purpose: Verify composer input, poll the rendered answer and read the raw Temporary Chat transcript.
// Invariants: Silent text alone cannot end a turn. Require terminal evidence before using a rendered fallback and keep failure dumps opt-in.
// Outbound module/file tree:
// crates/jcode-provider-openai-runtime/src/chatgpt_web/page.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/provider/chatgpt_web.rs
// ├── crates/jcode-base/src/provider/chatgpt_web_instance.rs
// ├── crates/jcode-env/src/lib.rs
// ├── crates/jcode-message-types/src/lib.rs
// ├── crates/jcode-provider-openai-runtime/src/chatgpt_web.rs
// ├── crates/jcode-provider-openai-runtime/src/chatgpt_web/markup.rs
// ├── crates/jcode-provider-openai-runtime/src/chatgpt_web/sandbox.rs
// ├── crates/jcode-provider-openai-runtime/src/lib.rs
// ├── external: anyhow [runtime]
// ├── external: serde_json [runtime]
// ├── external: std [runtime]
// └── external: tokio [runtime]
// Inbound consuming file tree:
// crates/jcode-provider-openai-runtime/src/chatgpt_web/page.rs
// ├── crates/jcode-provider-openai-runtime/src/chatgpt_web.rs
// ├── crates/jcode-provider-openai-runtime/src/chatgpt_web/network.rs
// ├── crates/jcode-provider-openai-runtime/src/chatgpt_web/tests.rs
// └── crates/jcode-provider-openai-runtime/src/chatgpt_web/turn.rs

use super::*;

const POLL_INTERVAL: Duration = Duration::from_millis(750);
/// How long a finished-looking page may wait for the backend transcript to
/// record the final answer before falling back to the rendered text.
const TRANSCRIPT_GRACE: Duration = Duration::from_secs(20);

/// Opt-in failure diagnostics. With `JCODE_CHATGPT_WEB_DEBUG_DIR` set, a failed
/// turn writes its prompt, error and owned page DOM there (owner-only). The
/// files contain conversation data, so this is never on by default.
pub(super) async fn debug_dump(browser: &Tab<'_>, prompt: &str, error: &anyhow::Error) {
    let Some(dir) = jcode_env::var_os("JCODE_CHATGPT_WEB_DEBUG_DIR") else {
        return;
    };
    let dir = std::path::PathBuf::from(dir).join(next_owned_tab_name());
    if std::fs::create_dir_all(&dir).is_err() {
        return;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700)).is_err() {
            return;
        }
    }
    let write = |name: &str, data: &str| {
        if let Err(error) = std::fs::write(dir.join(name), data) {
            jcode_base::logging::warn(&format!(
                "Could not write ChatGPT web diagnostic {name}: {error}"
            ));
        }
    };
    write("prompt.txt", prompt);
    write("error.txt", &format!("{error:#}"));
    if page_unresponsive(error) {
        return;
    }
    let dom = browser
        .instance
        .evaluate(
            browser.page,
            "(document.querySelector('main') || document.body)?.outerHTML || ''",
        )
        .await;
    if let Ok(Value::String(dom)) = dom {
        write("page.html", &dom);
    }
    if let Ok(state) = browser.ui(json!({"op":"response"})).await {
        write("response.json", &state.to_string());
    }
}

pub(super) fn next_owned_tab_name() -> String {
    let sequence = TOOL_CALL_SEQUENCE.fetch_add(1, Ordering::Relaxed);
    let millis = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or(Duration::ZERO)
        .as_millis();
    format!("jcode-chatgpt-web-{millis}-{sequence}")
}

/// The page stopped answering DevTools (a frozen renderer), so no further
/// in-page step can run.
pub(super) fn page_unresponsive(error: &anyhow::Error) -> bool {
    format!("{error:#}").contains("DevTools Runtime.evaluate timed out")
}

/// Above this many prompt bytes, an empty answer is taken as ChatGPT's silent
/// input limit: it finished turns with no reply once a session's prompt passed
/// ~900K characters, instead of returning HTTP 413.
/// shortcut: a size guess, not ChatGPT's real limit; replace it if ChatGPT starts reporting the limit.
const SILENT_LIMIT_PROMPT_BYTES: usize = 500_000;

/// Why a finished turn has no answer: ChatGPT's own tools, or the reply's shape.
pub(super) fn empty_answer_detail(builtin: &[String], state: &Value) -> String {
    if !builtin.is_empty() {
        return format!(" (it used its own tools instead: {})", builtin.join(", "));
    }
    match state.get("shape").and_then(Value::as_str) {
        Some(shape) if !shape.is_empty() => format!(" (reply: {shape})"),
        _ => " (reply: no assistant message)".to_string(),
    }
}

/// Rewrites ChatGPT web failures into errors jcode can act on.
pub(super) fn explain_turn_error(error: anyhow::Error, prompt_bytes: usize) -> anyhow::Error {
    let text = format!("{error:#}");
    if prompt_bytes > SILENT_LIMIT_PROMPT_BYTES
        && text.contains("completed the turn without an assistant response")
        && !text.contains("its own tools")
    {
        // Worded as a context-limit error so jcode compacts and retries.
        return error.context(format!(
            "ChatGPT web returned no answer for a {prompt_bytes}-byte prompt: the conversation likely exceeds the context length limit of a single ChatGPT message. Compact the conversation to continue"
        ));
    }
    if text.contains("message_length_exceeds_limit") || text.contains("HTTP 413") {
        // Worded as a context-limit error so jcode compacts and retries.
        return error.context(
            "ChatGPT web rejected the prompt: the conversation exceeds the context length limit of a single ChatGPT message. Compact the conversation to continue",
        );
    }
    if page_unresponsive(&error) {
        // The user-facing message hides which in-page step hung.
        jcode_base::logging::warn(&format!("ChatGPT web page stopped responding: {error:#}"));
        return error.context(
            "The ChatGPT web page stopped responding during the turn, so its tab was closed. Retry the message",
        );
    }
    error
}

pub(super) async fn cancel_submission(browser: &Tab<'_>, cancel_key: &str) -> Result<()> {
    let state = browser
        .ui(json!({"op":"cancel","cancelKey":cancel_key}))
        .await?;
    anyhow::ensure!(
        state.get("cancelled").and_then(Value::as_bool) == Some(true)
            && state.get("quiescent").and_then(Value::as_bool) == Some(true),
        "ChatGPT did not acknowledge a cancelled, quiescent submission"
    );
    Ok(())
}

pub(super) fn page_verification_ready(verification: &Value, label: &str, effort: &str) -> bool {
    verification.get("model").and_then(Value::as_str) == Some(label)
        && verification.get("effort").and_then(Value::as_str) == Some(effort)
        && verification.get("temporary").and_then(Value::as_bool) == Some(true)
}

pub(super) async fn insert_prompt(browser: &Tab<'_>, prompt: &str) -> Result<()> {
    anyhow::ensure!(
        !prompt.is_empty(),
        "Refusing to submit an empty ChatGPT web prompt"
    );
    // Literal paste keeps the prompt byte-exact. Typed text is re-serialized
    // as escaped Markdown once ChatGPT autolinks a URL in it.
    browser
        .ui(json!({"op":"insert", "text": prompt}))
        .await
        .context("Failed to paste the prompt into the ChatGPT composer")?;
    let verification = browser.ui(json!({"op":"prompt"})).await?;
    let actual_len = verification
        .get("length")
        .and_then(Value::as_u64)
        .unwrap_or(0);
    let actual_hash = verification
        .get("hash")
        .and_then(Value::as_u64)
        .unwrap_or(0) as u32;
    let (expected_len, expected_hash) = utf16_fingerprint(prompt);
    if actual_len != expected_len as u64 || actual_hash != expected_hash {
        anyhow::bail!(
            "ChatGPT composer received an incomplete prompt (expected UTF-16 length/hash {expected_len}/{expected_hash}, got {actual_len}/{actual_hash})"
        );
    }
    if verification.get("submitDisabled").and_then(Value::as_bool) == Some(true) {
        anyhow::bail!("ChatGPT composer accepted the prompt but did not enable submission");
    }
    Ok(())
}

pub(super) async fn poll_for_response(
    browser: &Tab<'_>,
    selected: &ChatGptWebModel,
    effort: &str,
    tx: &mpsc::Sender<Result<StreamEvent>>,
) -> Result<WebAnswer> {
    let timeout_secs = response_timeout_secs();
    let started = Instant::now();
    let deadline = started + Duration::from_secs(timeout_secs);
    let mut last_status_second = 0u64;
    let mut streaming_emitted = false;
    let mut terminal_since: Option<Instant> = None;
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
            .ui(json!({"op":"response"}))
            .await
            .context("Failed to read the owned ChatGPT web response")?;
        let text = state
            .get("text")
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim_end()
            .to_string();
        let busy = state.get("busy").and_then(Value::as_bool) == Some(true);
        let terminal = state.get("terminal").and_then(Value::as_bool) == Some(true);
        let alert = state.get("alert").and_then(Value::as_str).unwrap_or("");
        if !busy && !alert.is_empty() && started.elapsed() > Duration::from_secs(3) {
            anyhow::bail!("ChatGPT web rejected the request: {alert}");
        }
        if !text.is_empty() && !streaming_emitted {
            send_phase(tx, jcode_message_types::ConnectionPhase::Streaming).await?;
            streaming_emitted = true;
        }
        // Quiet text alone is not completion. Thinking pauses must not truncate answers.
        if terminal {
            // The rendered message is lossy (Markdown, hidden wrapper tags,
            // dropped backslashes). The raw transcript is the source of truth.
            let since = *terminal_since.get_or_insert_with(Instant::now);
            let (text, builtin, sandbox_call) = match read_transcript(browser, None).await? {
                Transcript::Final {
                    text,
                    builtin,
                    sandbox_call,
                } => (text, builtin, sandbox_call),
                Transcript::Pending if since.elapsed() < TRANSCRIPT_GRACE => {
                    tokio::time::sleep(POLL_INTERVAL).await;
                    continue;
                }
                Transcript::Pending | Transcript::Unavailable(_) if !text.is_empty() => {
                    jcode_base::logging::warn(
                        "ChatGPT web transcript was not usable, falling back to the rendered answer",
                    );
                    (text, Vec::new(), None)
                }
                Transcript::Unavailable(reason) => anyhow::bail!(
                    "ChatGPT completed the turn without an assistant response (transcript unavailable: {reason})"
                ),
                Transcript::Pending => {
                    anyhow::bail!("ChatGPT completed the turn without an assistant response")
                }
            };
            let upstream_model = state.get("model").and_then(Value::as_str).unwrap_or("");
            if !upstream_model.is_empty()
                && !selected
                    .expected_upstream_models
                    .iter()
                    .any(|model| model == upstream_model)
            {
                anyhow::bail!(
                    "ChatGPT reported unverified upstream model '{upstream_model}' for {}",
                    selected.label
                );
            }
            // Current ChatGPT markup exposes no upstream slug. Require independent
            // checked-radio and power-slider evidence again instead of inventing one.
            browser.ui(json!({"op":"verify", "label":selected.label, "effort":effort, "requireTemporary":false})).await
                .context("The requested ChatGPT model or thinking effort changed during the response")?;
            return Ok(WebAnswer {
                text,
                builtin,
                sandbox_call,
                served: None,
                served_effort: None,
            });
        } else {
            terminal_since = None;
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
        tokio::time::sleep(POLL_INTERVAL).await;
    }
}

/// Reads the owned conversation's raw assistant text. `stream_key` names the
/// network-path turn, whose stream carries the conversation id.
pub(super) async fn read_transcript(
    browser: &Tab<'_>,
    stream_key: Option<&str>,
) -> Result<Transcript> {
    let state = match browser
        .ui(json!({"op":"transcript", "key": stream_key}))
        .await
    {
        Ok(state) => state,
        Err(error) => return Ok(Transcript::Unavailable(format!("{error:#}"))),
    };
    if state.get("available").and_then(Value::as_bool) != Some(true) {
        return Ok(Transcript::Unavailable(
            state
                .get("reason")
                .and_then(Value::as_str)
                .unwrap_or("unknown")
                .to_string(),
        ));
    }
    anyhow::ensure!(
        state.get("temporary").and_then(Value::as_bool) == Some(true),
        "The owned ChatGPT conversation is not a Temporary Chat"
    );
    if state.get("complete").and_then(Value::as_bool) != Some(true) {
        return Ok(Transcript::Pending);
    }
    let texts: Vec<&str> = state
        .get("texts")
        .and_then(Value::as_array)
        .map_or_else(Vec::new, |texts| {
            texts.iter().filter_map(Value::as_str).collect()
        });
    let text = transcript_answer(&texts);
    let builtin: Vec<String> =
        state
            .get("builtin")
            .and_then(Value::as_array)
            .map_or_else(Vec::new, |tools| {
                tools
                    .iter()
                    .filter_map(Value::as_str)
                    .map(str::to_string)
                    .collect()
            });
    let sandbox_call = SandboxCall::from_state(&state);
    // A turn that only ran a sandbox call has no text, but jcode can still
    // run that call locally.
    if text.is_empty() && sandbox_call.is_none() {
        anyhow::bail!(
            "ChatGPT completed the turn without an assistant response{}",
            empty_answer_detail(&builtin, &state)
        );
    }
    Ok(Transcript::Final {
        text,
        builtin,
        sandbox_call,
    })
}
