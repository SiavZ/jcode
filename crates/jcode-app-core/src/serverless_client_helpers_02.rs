// Purpose: Keep serverless client helpers in bounded source units.


/// Like [`send_turn_with_context`], also returning the gateway's display-only
/// serving account and model, when available.
async fn send_turn_detailed(
    gateway_url: &str,
    session_id: &str,
    grant: &str,
    provider: &str,
    prompt: &str,
    context: Option<jcode_serverless::gateway::TurnContext>,
    native: Option<&NativeTurn<'_>>,
) -> Result<handoff::FinishedTurn> {
    let request = jcode_serverless::gateway::TurnRequest {
        prompt: prompt.to_string(),
        plan_title: turn_plan_title(session_id),
        provider: provider.to_string(),
        context,
    };
    handoff::submit(gateway_url, session_id, grant, request, native).await
}


/// Read a streaming turn response: forward live progress, then return the
/// terminal event's status and body, identical to a non-streaming reply.
async fn read_turn_events(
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
fn turn_outcome(status: reqwest::StatusCode, body: String) -> Result<TurnOutcome> {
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
impl InterleaveForwarder {
    fn new(queue: jcode_agent_runtime::SoftInterruptQueue) -> Self {
        Self {
            queue,
            sent: Default::default(),
        }
    }
}
impl InterleaveForwarder {

    fn take_user_message(&self) -> Option<jcode_agent_runtime::SoftInterruptMessage> {
        use jcode_agent_runtime::SoftInterruptSource as S;
        let mut queue = self.queue.lock().unwrap_or_else(|e| e.into_inner());
        let index = queue
            .iter()
            .position(|m| matches!(m.source, S::User | S::JarvisUser))?;
        Some(queue.remove(index))
    }
}
impl InterleaveForwarder {

    fn requeue(&self, messages: Vec<jcode_agent_runtime::SoftInterruptMessage>) {
        if messages.is_empty() {
            return;
        }
        let mut queue = self.queue.lock().unwrap_or_else(|e| e.into_inner());
        let rest = std::mem::take(&mut *queue);
        queue.extend(messages);
        queue.extend(rest);
    }
}
impl InterleaveForwarder {

    /// Mark a forwarded message as injected by the remote loop.
    fn confirm(&self, content: &str, display_role: Option<&str>, client_ids: &[String]) {
        use jcode_agent_runtime::SoftInterruptSource as S;
        let source =
            match crate::agent::Agent::relayed_display_role(content, display_role, client_ids) {
                None => S::User,
                Some(crate::session::StoredDisplayRole::JarvisUser) => S::JarvisUser,
                Some(_) => return,
            };
        let mut sent = self.sent.lock().unwrap_or_else(|e| e.into_inner());
        // The remote agent can merge adjacent messages with a blank line.
        // Consume each part only once, including id-less and image-only input.
        let mut remaining = Some(content);
        sent.retain(|m| {
            if display_role.is_some() && m.source != source {
                return true;
            }
            let identified = m.client_id.as_ref().map(|id| client_ids.contains(id));
            if identified == Some(false) && (display_role.is_some() || !client_ids.is_empty()) {
                return true;
            }
            if let Some(suffix) = remaining.and_then(|s| s.strip_prefix(&m.content)) {
                if suffix.is_empty() {
                    remaining = None;
                    return false;
                }
                if let Some(rest) = suffix.strip_prefix("\n\n") {
                    remaining = Some(rest);
                    return false;
                }
            }
            identified != Some(true)
        });
    }
}
impl InterleaveForwarder {

    /// Forward queued messages until the gateway refuses one (turn finished
    /// or a gateway without interleave support), then return.
    async fn run(
        &self,
        client: &reqwest::Client,
        gateway_url: &str,
        session_id: &str,
        grant: &str,
        turn_id: &str,
    ) {
        let url = format!(
            "{}/v1/sessions/{session_id}/turns/{turn_id}/interleave",
            gateway_url.trim_end_matches('/')
        );
        loop {
            // Subscribe before inspecting the queue. This also drains input
            // queued before the turn started or while it was handing off.
            let arrived = crate::wait_registry::user_input_arrived(session_id);
            while let Some(message) = self.take_user_message() {
                let request = client
                    .post(&url)
                    .header(GRANT_HEADER, grant)
                    .timeout(Duration::from_secs(10))
                    .json(&jcode_serverless::gateway::InterleaveRequest {
                        content: message.content.clone(),
                        display_role: Some(
                            if message.source
                                == jcode_agent_runtime::SoftInterruptSource::JarvisUser
                            {
                                "jarvis_user".into()
                            } else {
                                "user".into()
                            },
                        ),
                        images: message.images.clone(),
                        client_id: message.client_id.clone(),
                    });
                // A handoff may drop this future during send. Track the message
                // before awaiting, leaving later messages in the local queue.
                let content_bytes = message.content.len();
                self.sent
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .push(message);
                let response = request.send().await;
                let accepted = matches!(&response, Ok(r) if r.status().is_success());
                if !accepted {
                    crate::logging::info(&format!(
                        "SERVERLESS_INTERLEAVE_REJECTED status={:?}; falling back to next turn",
                        response.as_ref().map(|r| r.status())
                    ));
                    return;
                }
                crate::logging::info(&format!(
                    "SERVERLESS_INTERLEAVE_FORWARDED content_bytes={content_bytes}"
                ));
            }
            arrived.await;
        }
    }
}


/// Compatibility for gateways that do not advertise streaming responses.
async fn poll_turn_progress(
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
                .map_or_else(|error| { crate::logging::warn(&format!("Gateway live progress malformed: {error}")); None }, Some),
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
fn effective_turn_failure_status(status: reqwest::StatusCode, body: &str) -> reqwest::StatusCode {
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

/// Version header with build provenance and the auto-update flag, computed once.
pub(crate) fn client_version_header() -> &'static str {
    static VALUE: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    VALUE.get_or_init(|| {
        jcode_build_meta::semver_with_provenance_flags(crate::update::should_auto_update())
    })
}
