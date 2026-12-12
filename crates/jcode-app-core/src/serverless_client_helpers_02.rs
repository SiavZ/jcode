// Purpose: Keep serverless client helpers in bounded source units.


/// Upload this machine's current signed-in accounts as the tenant's vault
/// snapshot, the same exchange `jcode --serverless` performs at launch.
async fn reupload_local_vault(gateway_url: &str, provider: &str) -> Result<()> {
    let account_token = crate::subscription_catalog::configured_api_key()
        .context("Local account sign-in required to re-upload credentials")?;
    refresh_local_oauth_accounts().await;
    let (creds, vault_keys, api_slots) = collect_local_byok_upload();
    anyhow::ensure!(!creds.is_empty(), "{NO_LOCAL_PROVIDER_ACCOUNT}");
    let routing = routing_manifest::collect(&creds, &vault_keys, &api_slots);
    exchange_grant_with_routing(gateway_url, &account_token, provider, creds, Some(routing))
        .await?;
    Ok(())
}


/// Like [`send_turn_with_context`], also returning the vault account key the
/// gateway reports as having served the turn.
async fn send_turn_detailed(
    gateway_url: &str,
    session_id: &str,
    grant: &str,
    provider: &str,
    prompt: &str,
    context: Option<jcode_serverless::gateway::TurnContext>,
    native: Option<&NativeTurn<'_>>,
) -> Result<(String, Option<String>)> {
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
    resp: reqwest::Response,
    progress: Option<&ProgressSender>,
) -> Result<(reqwest::StatusCode, String)> {
    use futures::StreamExt;
    let mut body = resp.bytes_stream();
    let mut buf: Vec<u8> = Vec::new();
    let mut live = jcode_serverless::gateway::LiveTurnProgress::default();
    while let Some(chunk) = body.next().await {
        let chunk = chunk.context("hosted turn outcome unknown: turn stream interrupted")?;
        buf.extend_from_slice(&chunk);
        while let Some(end) = buf.windows(2).position(|w| w == b"\n\n") {
            let frame: Vec<u8> = buf.drain(..end + 2).collect();
            let frame = String::from_utf8_lossy(&frame);
            for line in frame.lines() {
                let Some(data) = line.strip_prefix("data:") else {
                    continue;
                };
                let Ok(event) = serde_json::from_str::<serde_json::Value>(data.trim_start()) else {
                    continue;
                };
                match event["type"].as_str() {
                    Some("progress") => {
                        if let Some(text) = event["text"].as_str() {
                            live.text.push_str(text);
                        }
                        if let Some(events) = event.get("events") {
                            // Skip unknown kinds from newer gateways, keep the rest.
                            for item in events.as_array().into_iter().flatten() {
                                if let Ok(item) = serde_json::from_value(item.clone()) {
                                    live.events.push(item);
                                }
                            }
                        }
                        if let Some(n) = event["input_tokens"].as_u64() {
                            live.input_tokens = Some(n);
                        }
                        if let Some(n) = event["output_tokens"].as_u64() {
                            live.output_tokens = Some(n);
                        }
                        live.seq += 1;
                        if let Some(progress) = progress
                            && progress.send(Progress::Snapshot(live.clone())).is_err()
                        {
                            anyhow::bail!("hosted turn outcome unknown: progress receiver disconnected");
                        }
                    }
                    Some("end") => {
                        let status = event["status"].as_str().and_then(|s| s.split_whitespace().next())
                            .context("hosted turn outcome unknown: missing terminal status")?
                            .parse::<u16>().context("hosted turn outcome unknown: malformed terminal status")?;
                        let status = reqwest::StatusCode::from_u16(status)
                            .context("hosted turn outcome unknown: invalid terminal status")?;
                        let body = event["body"].as_str().unwrap_or("").to_string();
                        return Ok((status, body));
                    }
                    _ => {}
                }
            }
        }
    }
    anyhow::bail!("hosted turn outcome unknown: turn stream ended without a result")
}


/// Interpret a finished turn's HTTP status and body.
fn turn_outcome(status: reqwest::StatusCode, body: String) -> Result<TurnOutcome> {
    if !status.is_success() {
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
                "{MISSING_VAULT_ACCOUNT} Check that the intended account is signed in locally (`/login`). Jcode re-uploads local credentials automatically once per failed turn."
            );
        }
        if let Some(notice) = notice {
            anyhow::bail!("{notice}");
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
        let index = queue.iter().position(|m| m.source == S::User)?;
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
    fn confirm(&self, content: &str) {
        let mut sent = self.sent.lock().unwrap_or_else(|e| e.into_inner());
        // The remote agent may merge several queued messages into one
        // injection, so confirm every forwarded message it contains.
        sent.retain(|m| !content.contains(m.content.as_str()));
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
        let mut interval = tokio::time::interval(Duration::from_millis(150));
        interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        loop {
            interval.tick().await;
            while let Some(message) = self.take_user_message() {
                let request = client
                    .post(&url)
                    .header(GRANT_HEADER, grant)
                    .timeout(Duration::from_secs(10))
                    .json(&jcode_serverless::gateway::InterleaveRequest {
                        content: message.content.clone(),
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
        }
    }
}


/// Poll live token counters while the turn POST is open. Runs until the
/// caller drops it. Older gateways without the endpoint are polled quietly.
async fn poll_turn_progress(
    client: &reqwest::Client,
    gateway_url: &str,
    session_id: &str,
    grant: &str,
    turn_id: &str,
    progress: &ProgressSender,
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
                misses = 0;
                if snapshot.seq != last_seq {
                    last_seq = snapshot.seq;
                    if progress.send(Progress::Snapshot(snapshot)).is_err() {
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
