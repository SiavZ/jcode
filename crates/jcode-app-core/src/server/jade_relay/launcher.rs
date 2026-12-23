// Purpose: Poll device commands, launch headed sessions and start a listener at the returned sequence.
// Invariants: Post launch outcomes with the device and session identifiers. Back off after failed polls.
// Outbound module/file tree:
// crates/jcode-app-core/src/server/jade_relay/launcher.rs
// ├── crates/jcode-app-core/src/server/jade_relay.rs
// ├── crates/jcode-app-core/src/server/jade_relay/delivery.rs
// ├── crates/jcode-app-core/src/server/jade_relay/listener.rs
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
// crates/jcode-app-core/src/server/jade_relay/launcher.rs
// ├── crates/jcode-app-core/src/server/jade_relay.rs
// └── crates/jcode-app-core/src/server/jade_relay/startup.rs
use super::*;

pub(super) struct RelayLauncherClient {
    config: RelayLaunchConfig,
    http: reqwest::Client,
}

impl RelayLauncherClient {
    pub(super) fn new(config: RelayLaunchConfig) -> Self {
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
        let mut after = match self.poll_launches(0, 0).await {
            Ok(response) => response.next_after,
            Err(error) => {
                crate::logging::warn(&format!("Jade relay launch initial poll failed: {error:#}"));
                0
            }
        };
        let mut last_heartbeat = Instant::now()
            .checked_sub(HEARTBEAT_INTERVAL)
            .unwrap_or_else(Instant::now);

        loop {
            if last_heartbeat.elapsed() >= HEARTBEAT_INTERVAL {
                if let Err(error) = self.heartbeat().await {
                    crate::logging::debug(&format!(
                        "Jade relay launch heartbeat failed: {error:#}"
                    ));
                }
                last_heartbeat = Instant::now();
            }

            match self.poll_launches(after, RELAY_LONG_POLL_SECONDS).await {
                Ok(response) => {
                    after = response.next_after;
                    for event in response.events {
                        if event.seq > after {
                            after = event.seq;
                        }
                        if let Err(error) = self
                            .handle_launch(
                                event,
                                &sessions,
                                &soft_interrupt_queues,
                                &shutdown_signals,
                                Arc::clone(&swarm_members),
                            )
                            .await
                        {
                            crate::logging::warn(&format!(
                                "Jade relay launch handling failed: {error:#}"
                            ));
                        }
                    }
                }
                Err(error) => {
                    crate::logging::warn(&format!("Jade relay launch poll failed: {error:#}"));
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
            "app": "jcode",
            "capabilities": ["launch"],
        });
        add_user_id(&mut body, self.config.api.user_id.as_deref());
        let response = self
            .auth(self.http.post(self.url("v1/devices")).json(&body))
            .send()
            .await?;
        ensure_success(response, "launch heartbeat")
            .await
            .map(|_| ())
    }

    async fn poll_launches(&self, after: i64, wait: u32) -> Result<RelayEventsResponse> {
        let device = urlencoding_encode(&self.config.api.device_id);
        let mut params = vec![
            format!("after={}", after.max(0)),
            "types=launch".to_string(),
            format!("wait={wait}"),
            "limit=100".to_string(),
        ];
        if let Some(user_id) = &self.config.api.user_id {
            params.push(format!("user_id={}", urlencoding_encode(user_id)));
        }
        let url = self.url(&format!(
            "v1/devices/{}/events?{}",
            device,
            params.join("&")
        ));
        let response = self.auth(self.http.get(url)).send().await?;
        let response = ensure_success(response, "poll launch commands").await?;
        response
            .json::<RelayEventsResponse>()
            .await
            .context("decode relay launch poll response")
    }

    async fn post_device_event(
        &self,
        event_type: &str,
        text: &str,
        request_seq: i64,
        data: Option<serde_json::Value>,
    ) -> Result<i64> {
        let device = urlencoding_encode(&self.config.api.device_id);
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
                    .post(self.url(&format!("v1/devices/{}/events", device)))
                    .json(&body),
            )
            .send()
            .await?;
        let response = ensure_success(response, "post device event").await?;
        let event = response
            .json::<RelayEvent>()
            .await
            .context("decode device event append response")?;
        Ok(event.seq)
    }

    async fn post_session_event(
        &self,
        session_id: &str,
        event_type: &str,
        text: &str,
        request_seq: i64,
        data: Option<serde_json::Value>,
    ) -> Result<i64> {
        let session = urlencoding_encode(session_id);
        let mut body = serde_json::json!({
            "type": event_type,
            "text": truncate_chars(text, MAX_RESPONSE_CHARS),
            "origin": &self.config.api.device_id,
        });
        if request_seq > 0
            && let Some(obj) = body.as_object_mut()
        {
            obj.insert(
                "request_seq".to_string(),
                serde_json::Value::Number(serde_json::Number::from(request_seq)),
            );
        }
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
        let response = ensure_success(response, "post launched session event").await?;
        let event = response
            .json::<RelayEvent>()
            .await
            .context("decode session event append response")?;
        Ok(event.seq)
    }

    async fn handle_launch(
        &self,
        event: RelayEvent,
        sessions: &SessionAgents,
        soft_interrupt_queues: &SessionInterruptQueues,
        shutdown_signals: &SessionCancelSignals,
        swarm_members: Arc<RwLock<HashMap<String, SwarmMember>>>,
    ) -> Result<()> {
        let request =
            LaunchRequest::from_event(&event, self.config.default_working_dir.as_deref())?;
        crate::logging::info(&format!(
            "Jade relay launching headed session for device command seq={} chars={}",
            event.seq,
            request.text.chars().count()
        ));

        let (session_id, cwd) = create_launch_session(&request)?;
        let launched = spawn_launch_window(
            &session_id,
            &cwd,
            request.selfdev,
            request.provider_key.as_deref(),
        )?;
        if !launched {
            anyhow::bail!("no supported terminal found for headed Jcode launch")
        }

        let launched_data = serde_json::json!({
            "session_id": &session_id,
            "working_dir": cwd.display().to_string(),
            "phase": "launched",
        });
        let _ = self
            .post_device_event(
                "launch_status",
                &format!("Launched headed Jcode session {session_id}"),
                event.seq,
                Some(launched_data),
            )
            .await;

        if request.text.trim().is_empty() {
            self.spawn_session_listener(
                session_id,
                0,
                sessions,
                soft_interrupt_queues,
                shutdown_signals,
                swarm_members,
            );
            return Ok(());
        }

        if let Err(error) = wait_for_live_session(&session_id, sessions, LAUNCH_SESSION_WAIT).await
        {
            let message =
                format!("launched session {session_id} but it did not connect: {error:#}");
            let _ = self
                .post_device_event(
                    "launch_error",
                    &message,
                    event.seq,
                    Some(serde_json::json!({ "session_id": &session_id })),
                )
                .await;
            return Err(error);
        }

        let prompt_seq = self
            .post_session_event(
                &session_id,
                "prompt",
                &request.text,
                0,
                Some(serde_json::json!({
                    "source": "device_launch",
                    "launch_seq": event.seq,
                    "device_id": &self.config.api.device_id,
                })),
            )
            .await?;

        let _ = self
            .post_session_event(
                &session_id,
                "status",
                "Jade relay launch prompt processing started",
                prompt_seq,
                Some(serde_json::json!({
                    "phase": "running",
                    "prompt_seq": prompt_seq,
                    "session_id": &session_id,
                    "source": "device_launch",
                })),
            )
            .await;

        let after = match deliver_to_launched_session(
            &session_id,
            &request.text,
            sessions,
            Arc::clone(&swarm_members),
        )
        .await
        {
            Ok(reply) => {
                let response_seq = self
                    .post_session_event(
                        &session_id,
                        "response",
                        &reply,
                        prompt_seq,
                        Some(serde_json::json!({
                            "phase": "completed",
                            "prompt_seq": prompt_seq,
                            "session_id": &session_id,
                            "source": "device_launch",
                        })),
                    )
                    .await?;
                let status_seq = self
                    .post_session_event(
                        &session_id,
                        "status",
                        "Jade relay launch prompt processing completed",
                        prompt_seq,
                        Some(serde_json::json!({
                            "phase": "completed",
                            "prompt_seq": prompt_seq,
                            "response_seq": response_seq,
                            "session_id": &session_id,
                            "source": "device_launch",
                        })),
                    )
                    .await
                    .unwrap_or(response_seq);
                let _ = self
                    .post_device_event(
                        "launch_status",
                        &format!("Delivered launch prompt to {session_id}"),
                        event.seq,
                        Some(serde_json::json!({
                            "session_id": &session_id,
                            "prompt_seq": prompt_seq,
                            "response_seq": response_seq,
                            "phase": "processed",
                        })),
                    )
                    .await;
                status_seq
            }
            Err(error) => {
                let message = format!("delivery failed: {error:#}");
                let error_seq = self
                    .post_session_event(
                        &session_id,
                        "error",
                        &message,
                        prompt_seq,
                        Some(serde_json::json!({
                            "phase": "failed",
                            "prompt_seq": prompt_seq,
                            "session_id": &session_id,
                            "source": "device_launch",
                        })),
                    )
                    .await
                    .unwrap_or(prompt_seq);
                let _ = self
                    .post_device_event(
                        "launch_error",
                        &message,
                        event.seq,
                        Some(serde_json::json!({
                            "session_id": &session_id,
                            "prompt_seq": prompt_seq,
                            "error_seq": error_seq,
                        })),
                    )
                    .await;
                return Err(error);
            }
        };

        self.spawn_session_listener(
            session_id,
            after,
            sessions,
            soft_interrupt_queues,
            shutdown_signals,
            swarm_members,
        );
        Ok(())
    }

    fn spawn_session_listener(
        &self,
        session_id: String,
        after: i64,
        sessions: &SessionAgents,
        soft_interrupt_queues: &SessionInterruptQueues,
        shutdown_signals: &SessionCancelSignals,
        swarm_members: Arc<RwLock<HashMap<String, SwarmMember>>>,
    ) {
        let config = RelayListenerConfig {
            api: self.config.api.clone(),
            session_id: session_id.clone(),
            process_existing_prompts: false,
        };
        let sessions = Arc::clone(sessions);
        let soft_interrupt_queues = Arc::clone(soft_interrupt_queues);
        let shutdown_signals = Arc::clone(shutdown_signals);
        tokio::spawn(async move {
            crate::logging::info(&format!(
                "Starting Jade relay listener for launched session {session_id} after seq {after}"
            ));
            let client = RelayClient::new(config);
            client
                .run_from_after(
                    after,
                    sessions,
                    soft_interrupt_queues,
                    shutdown_signals,
                    swarm_members,
                )
                .await;
        });
    }
}
