// Purpose: Queue mobile push sends on the runtime, post them to the Jcode API with one network retry, and append every attempt to a bounded JSONL history.
// Invariants: Never block or fail a turn, delay error pushes through a cancellable grace period, and record skipped, rejected and failed sends with their reason.
// Outbound module/file tree:
// crates/jcode-app-core/src/mobile_push/delivery.rs
// ├── crates/jcode-app-core/src/mobile_push.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/provider/mod.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-base/src/util.rs
// ├── external: anyhow [runtime]
// ├── external: chrono [runtime]
// ├── external: serde [runtime]
// ├── external: serde_json [runtime]
// ├── external: std [runtime]
// └── external: tokio [runtime]
use super::*;

/// Timing labels are deliberately static, never payloads, URLs or errors.
struct PushTiming {
    stage: &'static str,
    outcome: &'static str,
    start: Instant,
}

impl PushTiming {
    fn new(stage: &'static str) -> Self {
        Self {
            stage,
            outcome: "cancelled",
            start: Instant::now(),
        }
    }

    fn finish(mut self, outcome: &'static str) {
        self.outcome = outcome;
    }
}

impl Drop for PushTiming {
    fn drop(&mut self) {
        crate::logging::info(&format!(
            "[CLOUD_TIMING] operation=mobile_push stage={} outcome={} duration_ms={}",
            self.stage,
            self.outcome,
            self.start.elapsed().as_millis()
        ));
    }
}

/// Queue a push. Returns immediately; never errors.
pub fn notify(
    kind: PushKind,
    session_id: &str,
    session_title: Option<&str>,
    body: &str,
    turn_id: Option<u64>,
) {
    notify_turn(kind, session_id, session_title, body, turn_id, None, None);
}

/// Captured at the end of the turn, before another message can be admitted.
pub(crate) struct TurnDetails {
    pub elapsed: Duration,
    pub prompt: Option<String>,
}

/// Work only from the messages in this turn. A delivered follow-up wins over
/// the initial prompt, but a queued message or a tool result never does.
pub(crate) fn turn_prompt(
    messages: &[crate::session::StoredMessage],
    submitted: &str,
) -> Option<String> {
    let text = match crate::session::last_user_prompt(messages) {
        Some(prompt) => prompt,
        // A turn can fail before persisting the user's message. Do not fall
        // back past a later attachment-only prompt or synthetic continuation.
        None if messages.is_empty() => submitted.trim(),
        None => return None,
    };
    if crate::todo::is_auto_poke_message(text)
        || crate::message::is_background_task_notification_content(text)
        || text.starts_with("[Scheduled task]")
    {
        return None;
    }
    if text.contains("<system-reminder>") {
        // The existing title cleaner removes complete model-only envelopes.
        let visible = crate::session::prompt_title(text)?;
        return (!visible.contains("<system-reminder>")).then_some(visible);
    }
    let (text, _) = jcode_session_types::strip_transcription(text);
    notification::subtitle(None, &text)
}

pub(crate) fn notify_turn(
    kind: PushKind,
    session_id: &str,
    session_title: Option<&str>,
    body: &str,
    turn_id: Option<u64>,
    working_dir: Option<&str>,
    turn: Option<TurnDetails>,
) {
    if cfg!(test) {
        return;
    }
    let requested = kind;
    if !enabled() {
        record(
            requested,
            None,
            body,
            "skipped",
            Some("disabled by config or JCODE_MOBILE_PUSH"),
            None,
        );
        return;
    }
    if SUPPRESSION
        .lock()
        .map(|s| s.is_suppressed(Instant::now()))
        .unwrap_or(false)
    {
        crate::logging::debug("mobile push suppressed: no registered devices");
        record(
            requested,
            None,
            body,
            "skipped",
            Some("no registered devices (10 min back-off)"),
            None,
        );
        return;
    }
    let Ok(handle) = tokio::runtime::Handle::try_current() else {
        record(
            requested,
            None,
            body,
            "skipped",
            Some("no tokio runtime"),
            None,
        );
        return;
    };
    let mut labels =
        PushLabels::for_session(session_id, working_dir, turn.as_ref().map(|t| t.elapsed));
    labels.prompt = turn.and_then(|t| t.prompt);
    let payload = build_payload_with(kind, session_id, session_title, body, turn_id, &labels);
    let source = body.to_string();
    let pending_error = if payload.kind == PushKind::TurnError {
        Some(queue_pending_error(session_id))
    } else {
        cancel_pending_error(session_id);
        None
    };
    handle.spawn(async move {
        if let Some(token) = pending_error {
            tokio::time::sleep(ERROR_PUSH_GRACE).await;
            if !finish_pending_error(&payload.session_id, &token) {
                record(
                    requested,
                    Some(&payload),
                    &source,
                    "skipped",
                    Some("session resumed or cancelled during error grace period"),
                    None,
                );
                return;
            }
        }
        if let Ok(mut guard) = REPEAT_ERRORS.lock() {
            if payload.kind != PushKind::TurnError {
                guard.clear(&payload.session_id);
            } else if guard.is_repeat(&payload.session_id, &payload.body, Instant::now()) {
                record(
                    requested,
                    Some(&payload),
                    &source,
                    "skipped",
                    Some("same error already pushed for this session (10 min quiet window)"),
                    None,
                );
                return;
            }
        }
        let Some((key, base)) = credentials() else {
            record(
                requested,
                Some(&payload),
                &source,
                "skipped",
                Some("not signed in (no JCODE_API_KEY)"),
                None,
            );
            return;
        };
        let mut attempt = send(&key, &base, &payload).await;
        // Transient network failures (DNS, reset, timeout) get one retry.
        if attempt.0 == "error" && attempt.2.is_none() {
            tokio::time::sleep(Duration::from_secs(3)).await;
            attempt = send(&key, &base, &payload).await;
            if let Some(detail) = attempt.1.as_mut() {
                detail.push_str(" (after retry)");
            }
        }
        let (outcome, detail, status) = attempt;
        record(
            requested,
            Some(&payload),
            &source,
            outcome,
            detail.as_deref(),
            status,
        );
    });
}

/// Record a turn that deliberately did not push, so the history explains
/// missing notifications too.
pub fn note_skipped(kind: PushKind, reason: &str) {
    if !cfg!(test) {
        record(kind, None, "", "skipped", Some(reason), None);
    }
}

/// Append one line per push attempt to `~/.jcode/logs/mobile-push.jsonl`:
/// what was requested, the payload without user input, a source excerpt, and the
/// outcome. This is the push history used to debug notification quality.
fn record(
    requested: PushKind,
    payload: Option<&PushPayload>,
    source: &str,
    outcome: &str,
    detail: Option<&str>,
    http_status: Option<u16>,
) {
    use std::io::Write;
    let line = serde_json::json!({
        "ts": chrono::Utc::now().to_rfc3339(),
        "requested_kind": requested,
        "outcome": outcome,
        "detail": detail,
        "http_status": http_status,
        "payload": payload.map(|p| PushPayload { subtitle: None, ..p.clone() }),
        "source_chars": source.chars().count(),
        "source_excerpt": truncate_chars(source, 1500),
    });
    crate::logging::info(&format!(
        "mobile push {:?} {outcome}{}",
        payload.map(|p| p.kind).unwrap_or(requested),
        // No detail is a normal outcome, not a failed operation.
        match detail {
            Some(detail) => format!(": {detail}"),
            None => String::new(),
        }
    ));
    let Ok(dir) = crate::storage::logs_dir() else {
        return;
    };
    if let Err(error) = std::fs::create_dir_all(&dir) {
        crate::logging::warn(&format!(
            "cannot create mobile push history directory: {error}"
        ));
        return;
    }
    let path = dir.join("mobile-push.jsonl");
    // Keep the history bounded: rotate once past 5 MB.
    if std::fs::metadata(&path).is_ok_and(|m| m.len() > 5 * 1024 * 1024)
        && let Err(error) = std::fs::rename(&path, dir.join("mobile-push.1.jsonl"))
    {
        crate::logging::warn(&format!("cannot rotate mobile push history: {error}"));
        return;
    }
    match std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&path)
    {
        Ok(mut file) => {
            if let Err(error) = writeln!(file, "{line}") {
                crate::logging::warn(&format!("cannot write mobile push history: {error}"));
            }
        }
        Err(error) => crate::logging::warn(&format!("cannot open mobile push history: {error}")),
    }
}

#[derive(serde::Deserialize)]
pub(super) struct SendReply {
    #[serde(default)]
    pub(super) sent: Option<u64>,
    #[serde(default)]
    pub(super) devices: Option<u64>,
}

/// Explicit user-requested handoff. Unlike automatic turn notifications this
/// bypasses duration thresholds, opt-outs, and the no-devices suppression cache.
pub async fn request_mobile_resume(
    session_id: &str,
    title: Option<&str>,
) -> anyhow::Result<String> {
    let (key, base) = credentials().ok_or_else(|| {
        anyhow::anyhow!(
            "Sign in first with `jcode account login` (or `/login jcode`), then retry /mobile."
        )
    })?;
    let payload = build_payload(
        PushKind::Wake,
        session_id,
        title,
        "Tap to resume this session on Jcode Cloud.",
        None,
    );
    send_mobile_resume(&key, &base, &payload).await
}

pub(super) async fn send_mobile_resume(
    key: &str,
    base: &str,
    payload: &PushPayload,
) -> anyhow::Result<String> {
    let total = PushTiming::new("total");
    let result = send_mobile_resume_inner(key, base, payload).await;
    total.finish(if result.is_ok() { "delivered" } else { "error" });
    result
}

async fn send_mobile_resume_inner(
    key: &str,
    base: &str,
    payload: &PushPayload,
) -> anyhow::Result<String> {
    let http = PushTiming::new("http_send");
    let result = crate::provider::shared_http_client()
        .post(format!("{base}/push/send"))
        .bearer_auth(key)
        .json(&payload)
        .timeout(SEND_TIMEOUT)
        .send()
        .await;
    http.finish(if result.is_ok() { "response" } else { "error" });
    let response = result?.error_for_status()?;
    let body = PushTiming::new("body");
    let result = response.json::<SendReply>().await;
    body.finish(if result.is_ok() { "decoded" } else { "error" });
    let reply = result?;
    match (reply.devices, reply.sent) {
        (Some(0), _) => anyhow::bail!(
            "No mobile devices registered. Open the Jcode app, sign in to the same account, and enable notifications, then retry /mobile."
        ),
        (_, Some(sent)) if sent > 0 => Ok(format!(
            "Mobile notification sent to {sent} device(s). Tap it to open this session."
        )),
        _ => anyhow::bail!(
            "No mobile notification was delivered. Check notification permissions in the Jcode app, then retry /mobile."
        ),
    }
}

pub(super) async fn send(
    key: &str,
    base: &str,
    payload: &PushPayload,
) -> (&'static str, Option<String>, Option<u16>) {
    let total = PushTiming::new("total");
    let result = send_inner(key, base, payload).await;
    total.finish(result.0);
    result
}

async fn send_inner(
    key: &str,
    base: &str,
    payload: &PushPayload,
) -> (&'static str, Option<String>, Option<u16>) {
    let http = PushTiming::new("http_send");
    let result = crate::provider::shared_http_client()
        .post(format!("{base}/push/send"))
        .bearer_auth(key)
        .json(payload)
        .timeout(SEND_TIMEOUT)
        .send()
        .await;
    http.finish(if result.is_ok() { "response" } else { "error" });
    match result {
        Ok(resp) if resp.status().is_success() => {
            let status = resp.status().as_u16();
            let body = PushTiming::new("body");
            let result = resp.json::<SendReply>().await;
            body.finish(if result.is_ok() { "decoded" } else { "error" });
            let reply = match result {
                Ok(reply) => reply,
                Err(error) => {
                    return (
                        "error",
                        Some(format!("invalid reply: {error}")),
                        Some(status),
                    );
                }
            };
            let devices = reply.devices;
            if let Ok(mut s) = SUPPRESSION.lock() {
                s.record_reply(devices, Instant::now());
            }
            let detail = format!("sent={:?} devices={:?}", reply.sent, devices);
            let outcome = match (reply.sent, devices) {
                (_, Some(0)) => "no_devices",
                (Some(n), _) if n > 0 => "delivered",
                _ => "undelivered",
            };
            (outcome, Some(detail), Some(status))
        }
        Ok(resp) => {
            let status = resp.status().as_u16();
            // Keep the API's error body: it says exactly which field was rejected.
            let timing = PushTiming::new("body");
            let result = resp.text().await;
            timing.finish(if result.is_ok() { "read" } else { "error" });
            let body = match result {
                Ok(body) => body,
                Err(error) => format!("unable to read rejection body: {error}"),
            };
            crate::logging::warn(&format!(
                "mobile push {:?} rejected: HTTP {status}: {}",
                payload.kind,
                truncate_chars(&body, 300)
            ));
            ("rejected", Some(truncate_chars(&body, 500)), Some(status))
        }
        Err(error) => {
            let detail = crate::util::format_error_chain(&anyhow::Error::from(error));
            crate::logging::warn(&format!("mobile push failed: {detail}"));
            ("error", Some(detail), None)
        }
    }
}
