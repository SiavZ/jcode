// Purpose: Long-poll Jade prompts and cancellations and post session replies and heartbeats.
// Invariants: Honor the existing-prompt setting, advance by sequence and bound posted text.
// Outbound module/file tree:
// crates/jcode-app-core/src/server/jade_relay/listener.rs
// ├── crates/jcode-agent-runtime/src/lib.rs
// ├── crates/jcode-app-core/src/server/jade_relay.rs
// ├── crates/jcode-app-core/src/server/jade_relay/delivery.rs
// ├── crates/jcode-app-core/src/server/jade_relay_text.rs
// ├── crates/jcode-app-core/src/server/session_manager.rs
// ├── crates/jcode-app-core/src/server/state.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-provider-core/src/lib_http_client.rs
// ├── external: Jade relay API [runtime]
// ├── external: anyhow [runtime]
// ├── external: reqwest [runtime]
// ├── external: serde_json [runtime]
// └── external: tokio [runtime]
// Inbound consuming file tree:
// crates/jcode-app-core/src/server/jade_relay/listener.rs
// ├── crates/jcode-app-core/src/server/jade_relay.rs
// ├── crates/jcode-app-core/src/server/jade_relay/launcher.rs
// └── crates/jcode-app-core/src/server/jade_relay/startup.rs
use super::*;

pub(super) struct RelayClient {
    config: RelayListenerConfig,
    http: reqwest::Client,
}

impl RelayClient {
    pub(super) fn new(config: RelayListenerConfig) -> Self {
        Self {
            config,
            http: crate::provider::shared_http_client(),
        }
    }

    fn url(&self, path: &str) -> String {
        self.config.api.url(path)
    }

    fn auth(&self, req: reqwest::RequestBuilder) -> reqwest::RequestBuilder {
        self.config.api.auth(req)
    }

    pub(super) async fn run(
        &self,
        sessions: SessionAgents,
        soft_interrupt_queues: SessionInterruptQueues,
        shutdown_signals: SessionCancelSignals,
        swarm_members: Arc<RwLock<HashMap<String, SwarmMember>>>,
    ) {
        let after = if self.config.process_existing_prompts {
            0
        } else {
            match self.poll_commands(0, 0).await {
                Ok(response) => response.next_after,
                Err(error) => {
                    crate::logging::warn(&format!("Jade relay initial poll failed: {error:#}"));
                    0
                }
            }
        };
        self.run_from_after(
            after,
            sessions,
            soft_interrupt_queues,
            shutdown_signals,
            swarm_members,
        )
        .await;
    }

    pub(super) async fn run_from_after(
        &self,
        mut after: i64,
        sessions: SessionAgents,
        soft_interrupt_queues: SessionInterruptQueues,
        shutdown_signals: SessionCancelSignals,
        swarm_members: Arc<RwLock<HashMap<String, SwarmMember>>>,
    ) {
        let mut last_heartbeat = Instant::now()
            .checked_sub(HEARTBEAT_INTERVAL)
            .unwrap_or_else(Instant::now);

        loop {
            if last_heartbeat.elapsed() >= HEARTBEAT_INTERVAL {
                if let Err(error) = self.heartbeat().await {
                    crate::logging::debug(&format!("Jade relay heartbeat failed: {error:#}"));
                }
                last_heartbeat = Instant::now();
            }

            match self.poll_commands(after, RELAY_LONG_POLL_SECONDS).await {
                Ok(response) => {
                    after = response.next_after;
                    for event in response.events {
                        if event.seq > after {
                            after = event.seq;
                        }
                        let result = match event.event_type() {
                            "prompt" => {
                                self.handle_prompt(
                                    event,
                                    &sessions,
                                    &soft_interrupt_queues,
                                    Arc::clone(&swarm_members),
                                )
                                .await
                            }
                            "cancel" => {
                                self.handle_cancel(
                                    event,
                                    &sessions,
                                    &soft_interrupt_queues,
                                    &shutdown_signals,
                                )
                                .await
                            }
                            other => {
                                crate::logging::debug(&format!(
                                    "Jade relay ignoring unsupported session event type={other}"
                                ));
                                Ok(())
                            }
                        };
                        if let Err(error) = result {
                            crate::logging::warn(&format!(
                                "Jade relay event handling failed: {error:#}"
                            ));
                        }
                    }
                }
                Err(error) => {
                    crate::logging::warn(&format!("Jade relay poll failed: {error:#}"));
                    tokio::time::sleep(ERROR_BACKOFF).await;
                }
            }
        }
    }

    async fn heartbeat(&self) -> Result<()> {
        let mut body = serde_json::json!({
            "device_id": &self.config.api.device_id,
            "label": &self.config.api.device_id,
            "platform": std::env::consts::OS,
            "session_id": &self.config.session_id,
            "app": "jcode",
            "capabilities": ["session"],
        });
        add_user_id(&mut body, self.config.api.user_id.as_deref());
        let response = self
            .auth(self.http.post(self.url("v1/devices")).json(&body))
            .send()
            .await?;
        ensure_success(response, "heartbeat").await.map(|_| ())
    }

    async fn poll_commands(&self, after: i64, wait: u32) -> Result<RelayEventsResponse> {
        let session = urlencoding_encode(&self.config.session_id);
        let mut params = vec![
            format!("after={}", after.max(0)),
            session_command_event_types_param(),
            format!("wait={wait}"),
            "limit=100".to_string(),
        ];
        if let Some(user_id) = &self.config.api.user_id {
            params.push(format!("user_id={}", urlencoding_encode(user_id)));
        }
        let url = self.url(&format!(
            "v1/sessions/{}/events?{}",
            session,
            params.join("&")
        ));
        let response = self.auth(self.http.get(url)).send().await?;
        let response = ensure_success(response, "poll").await?;
        response
            .json::<RelayEventsResponse>()
            .await
            .context("decode relay poll response")
    }

    async fn post_relay_event(
        &self,
        event_type: &str,
        text: &str,
        request_seq: i64,
        data: Option<serde_json::Value>,
    ) -> Result<i64> {
        let session = urlencoding_encode(&self.config.session_id);
        let mut body = serde_json::json!({
            "type": event_type,
            "text": truncate_chars(text, MAX_RESPONSE_CHARS),
            "request_seq": request_seq,
            "origin": &self.config.api.device_id,
        });
        if let Some(data) = data
            && let Some(obj) = body.as_object_mut()
        {
            obj.insert("data".to_string(), data);
        }
        add_user_id(&mut body, self.config.api.user_id.as_deref());
        let response = self
            .auth(
                self.http
                    .post(self.url(&format!("v1/sessions/{}/events", session)))
                    .json(&body),
            )
            .send()
            .await?;
        let response = ensure_success(response, "post relay event").await?;
        let event = response
            .json::<RelayEvent>()
            .await
            .context("decode relay event append response")?;
        Ok(event.seq)
    }

    async fn handle_prompt(
        &self,
        event: RelayEvent,
        sessions: &SessionAgents,
        soft_interrupt_queues: &SessionInterruptQueues,
        swarm_members: Arc<RwLock<HashMap<String, SwarmMember>>>,
    ) -> Result<()> {
        let text = event.text.unwrap_or_default();
        let text = text.trim();
        if text.is_empty() {
            return Ok(());
        }
        crate::logging::info(&format!(
            "Jade relay delivering prompt seq={} session={} chars={}",
            event.seq,
            self.config.session_id,
            text.chars().count()
        ));

        let _ = self
            .post_relay_event(
                "status",
                "Jade relay prompt processing started",
                event.seq,
                Some(serde_json::json!({
                    "phase": "running",
                    "prompt_seq": event.seq,
                    "session_id": &self.config.session_id,
                })),
            )
            .await;

        match deliver_to_session(
            &self.config.session_id,
            text,
            sessions,
            soft_interrupt_queues,
            swarm_members,
        )
        .await
        {
            Ok(reply) => {
                let response_seq = self
                    .post_relay_event(
                        "response",
                        &reply,
                        event.seq,
                        Some(serde_json::json!({
                            "phase": "completed",
                            "prompt_seq": event.seq,
                            "session_id": &self.config.session_id,
                        })),
                    )
                    .await?;
                let _ = self
                    .post_relay_event(
                        "status",
                        "Jade relay prompt processing completed",
                        event.seq,
                        Some(serde_json::json!({
                            "phase": "completed",
                            "prompt_seq": event.seq,
                            "response_seq": response_seq,
                            "session_id": &self.config.session_id,
                        })),
                    )
                    .await;
                Ok(())
            }
            Err(error) => {
                let message = format!("delivery failed: {error:#}");
                let _ = self
                    .post_relay_event(
                        "error",
                        &message,
                        event.seq,
                        Some(serde_json::json!({
                            "phase": "failed",
                            "prompt_seq": event.seq,
                            "session_id": &self.config.session_id,
                        })),
                    )
                    .await;
                Err(error)
            }
        }
    }

    async fn handle_cancel(
        &self,
        event: RelayEvent,
        sessions: &SessionAgents,
        soft_interrupt_queues: &SessionInterruptQueues,
        shutdown_signals: &SessionCancelSignals,
    ) -> Result<()> {
        let reason = event
            .text
            .as_deref()
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .unwrap_or("Cancel requested via Jade relay");
        let interrupt = format!("[jade relay cancel] {reason}");
        crate::logging::info(&format!(
            "Jade relay cancel requested seq={} session={}",
            event.seq, self.config.session_id
        ));

        let live_agent = {
            let guard = sessions.read().await;
            guard.contains_key(&self.config.session_id)
        };
        let queue = {
            let guard = soft_interrupt_queues.read().await;
            guard.get(&self.config.session_id).cloned()
        };
        let stop_signal = {
            let guard = shutdown_signals.read().await;
            guard.get(&self.config.session_id).cloned()
        };

        let (mode, signal_reset_ms) = if let (Some(queue), Some(stop_signal)) = (queue, stop_signal)
        {
            let control = SessionControlHandle::cancel_only(
                self.config.session_id.clone(),
                queue,
                stop_signal,
            );
            if !control.queue_soft_interrupt(interrupt, Vec::new(), true, SoftInterruptSource::User)
            {
                anyhow::bail!(
                    "session '{}' could not accept cancel interrupt",
                    self.config.session_id
                );
            }
            let cancel_epoch = control.request_cancel();
            let reset_control = control.clone();
            tokio::spawn(async move {
                tokio::time::sleep(CANCEL_SIGNAL_RESET).await;
                // Epoch-guarded so a newer cancel (e.g. the user pressing Esc
                // in an attached TUI) fired during the window is not erased
                // before the running turn observes it (issue #428).
                reset_control.reset_cancel_if_epoch(cancel_epoch);
            });
            ("signalled", Some(CANCEL_SIGNAL_RESET.as_millis() as u64))
        } else if live_agent {
            if queue_soft_interrupt_for_session(
                &self.config.session_id,
                interrupt,
                true,
                SoftInterruptSource::User,
                soft_interrupt_queues,
                sessions,
            )
            .await
            {
                ("queued_no_signal", None)
            } else {
                anyhow::bail!(
                    "session '{}' could not accept cancel",
                    self.config.session_id
                )
            }
        } else if queue_soft_interrupt_for_session(
            &self.config.session_id,
            interrupt,
            true,
            SoftInterruptSource::User,
            soft_interrupt_queues,
            sessions,
        )
        .await
        {
            ("queued_offline", None)
        } else {
            anyhow::bail!(
                "session '{}' is not live and could not queue cancel",
                self.config.session_id
            )
        };

        self.post_relay_event(
            "status",
            "Jade relay cancel requested",
            event.seq,
            Some(serde_json::json!({
                "phase": "cancel_requested",
                "mode": mode,
                "signal_reset_ms": signal_reset_ms,
                "session_id": &self.config.session_id,
            })),
        )
        .await
        .map(|_| ())
    }
}
