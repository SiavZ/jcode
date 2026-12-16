// Purpose: Pool HTTP clients, send request-specific authorization and decode typed cloud replies.
// Invariants: Bound the agent cache to eight name and timeout combinations. Never cache account credentials or responses.
// Outbound module/file tree:
// crates/jcode-sdk/src/cloud/transport.rs
// ├── crates/jcode-sdk/src/cloud.rs
// ├── crates/jcode-sdk/src/cloud/timing.rs
// ├── crates/jcode-sdk/src/errors.rs
// ├── external: serde [runtime]
// ├── external: serde_json [runtime]
// ├── external: std [runtime]
// └── external: ureq [runtime]
use super::*;

impl CloudClient {
    fn agent(&self) -> ureq::Agent {
        // Mobile creates short-lived CloudClients while polling a waking host.
        // Keep the transport, not account state, across those calls so every
        // poll does not repeat TCP/TLS setup. ureq pools sockets by origin.
        // Neither credentials nor response bodies enter this bounded cache.
        type Agents = std::collections::VecDeque<(String, Duration, ureq::Agent)>;
        static AGENTS: std::sync::Mutex<Agents> =
            std::sync::Mutex::new(std::collections::VecDeque::new());
        let mut agents = AGENTS
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if let Some(entry) = agents
            .iter()
            .position(|(name, timeout, _)| name == &self.client_name && *timeout == self.timeout)
            .and_then(|index| agents.remove(index))
        {
            let agent = entry.2.clone();
            agents.push_back(entry);
            return agent;
        }
        let agent: ureq::Agent = ureq::Agent::config_builder()
            .timeout_global(Some(self.timeout))
            .http_status_as_error(false)
            .user_agent(format!(
                "{} jcode-sdk-rs/{}",
                self.client_name,
                env!("CARGO_PKG_VERSION")
            ))
            .build()
            .into();
        if agents.len() >= 8 {
            agents.pop_front();
        }
        agents.push_back((self.client_name.clone(), self.timeout, agent.clone()));
        agent
    }

    pub(super) fn post_raw(
        &self,
        path: &str,
        api_key: Option<&str>,
        body: serde_json::Value,
    ) -> Result<(u16, serde_json::Value)> {
        self.send_raw("POST", path, api_key, body)
    }

    pub(super) fn send_raw(
        &self,
        method: &str,
        path: &str,
        api_key: Option<&str>,
        body: serde_json::Value,
    ) -> Result<(u16, serde_json::Value)> {
        let operation = timing::operation(method, path);
        let send_started = Instant::now();
        let mut req = ureq::http::Request::builder()
            .method(method)
            .uri(self.url(path))
            .header("Content-Type", "application/json");
        if let Some(k) = api_key {
            req = req.header("Authorization", format!("Bearer {k}"));
        }
        let req = req.body(body.to_string()).map_err(|e| {
            timing::record("http_send", operation, "error", send_started.elapsed());
            Error::new(ErrorKind::Transport, e.to_string())
        })?;
        let response = self.agent().run(req);
        let outcome = match &response {
            Ok(resp) if resp.status().is_success() => "success",
            Ok(_) => "error",
            Err(ureq::Error::Timeout(_)) => "timeout",
            Err(_) => "error",
        };
        timing::record("http_send", operation, outcome, send_started.elapsed());
        let mut resp = response.map_err(|e| {
            Error::new(
                ErrorKind::ConnectFailed,
                format!("Could not reach jcode.sh: {e}"),
            )
        })?;
        let status = resp.status().as_u16();
        let start = Instant::now();
        let text = resp.body_mut().read_to_string();
        timing::record(
            "http_body",
            operation,
            timing::http_outcome(&text),
            start.elapsed(),
        );
        let text = text.map_err(|e| Error::new(ErrorKind::Transport, e.to_string()))?;
        let start = Instant::now();
        let decoded = serde_json::from_str(&text);
        timing::record(
            "http_decode",
            operation,
            if decoded.is_ok() { "success" } else { "error" },
            start.elapsed(),
        );
        Ok((status, decoded.unwrap_or(serde_json::Value::Null)))
    }

    pub(super) fn post<T: for<'de> Deserialize<'de>>(
        &self,
        path: &str,
        api_key: Option<&str>,
        body: serde_json::Value,
    ) -> Result<T> {
        let (status, body) = self.post_raw(path, api_key, body)?;
        if (200..300).contains(&status) {
            return timing::measured("reply_decode", timing::operation("POST", path), || {
                serde_json::from_value(body).map_err(|e| {
                    Error::new(
                        ErrorKind::UnexpectedReply,
                        format!("Unexpected reply from jcode.sh: {e}"),
                    )
                })
            });
        }
        let err = &body["error"];
        Err(describe(
            status,
            err["code"].as_str().unwrap_or(""),
            err["message"].as_str().unwrap_or(""),
        ))
    }
}
