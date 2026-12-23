// Purpose: Encode bounded typed decisions, verify entitlement and process retries or voice hedges.
// Invariants: Preflight precedes subscription uploads. Validate complete answers and keep retries on the original route.
// Outbound module/file tree:
// crates/jcode-base/src/jev/transport.rs
// ├── crates/jcode-base/src/jev.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/subscription_api.rs
// ├── crates/jcode-base/src/subscription_notice.rs
// ├── external: Jev decision service [runtime]
// ├── external: anyhow [runtime]
// ├── external: bytes [runtime]
// ├── external: futures [runtime]
// ├── external: reqwest [runtime]
// ├── external: serde_json [runtime]
// └── external: tokio [runtime]
// Inbound consuming file tree:
// crates/jcode-base/src/jev/transport.rs
// ├── crates/jcode-app-core/src/tool/browser_jev.rs
// ├── crates/jcode-base/src/jev.rs
// ├── crates/jcode-base/src/jev/route_tests.rs
// ├── crates/jcode-base/src/jev/tests.rs
// ├── crates/jcode-base/src/jev/transport_tests.rs
// ├── crates/jcode-base/src/jev/voice_tests.rs
// └── crates/jcode-base/src/memory_jev.rs
use super::*;

impl JevClient {
    /// Return the full typed Decisions response, including provider usage.
    /// Never retries using another provider or account after an auth/billing
    /// failure. Callers own the relevance threshold and uncertainty policy.
    pub async fn evaluate(&self, state: Value, questions: Map<String, Value>) -> Result<Value> {
        self.evaluate_policy(state, questions, true).await
    }

    /// A single bounded classification, with no hedging or transient retries.
    /// Retains the same provider binding, entitlement and typed-answer checks.
    pub async fn evaluate_once(
        &self,
        state: Value,
        questions: Map<String, Value>,
    ) -> Result<Value> {
        self.evaluate_policy(state, questions, false).await
    }

    async fn evaluate_policy(
        &self,
        state: Value,
        questions: Map<String, Value>,
        retry: bool,
    ) -> Result<Value> {
        let body = request_body_with_model(
            self.purpose,
            self.provider,
            &self.model_id,
            state,
            &questions,
        )?;
        if let Some(endpoint) = &self.me_endpoint {
            let response = self
                .client
                .get(endpoint)
                .bearer_auth(&self.api_key)
                .timeout(crate::subscription_api::ME_FETCH_TIMEOUT)
                .send()
                .await
                .map_err(|_| {
                    anyhow!(DecisionTransportFailure::Network).context(format!(
                        "Could not verify Jcode {} entitlement; try again later",
                        self.purpose.name()
                    ))
                })?;
            let me = read_response(response, MAX_ME_BYTES, self.provider).await?;
            ensure!(
                me["capabilities"]
                    .get(self.purpose.capability())
                    .and_then(Value::as_bool)
                    == Some(true),
                "Jcode Jev {} is unavailable for this account or gateway. An active entitled subscription and a gateway with {} support are required. Configure a Jev BYOK provider to use your own account.",
                self.purpose.name(),
                self.purpose.capability()
            );
        }
        if retry && self.purpose == JevPurpose::Voice {
            return self.send_hedged(body, &questions).await;
        }
        let value = if retry {
            self.send(&self.endpoint, body).await?
        } else {
            let response = self
                .send_once(&self.client, &self.endpoint, body.into())
                .await?;
            read_response(response, MAX_RESPONSE_BYTES, self.provider).await?
        };
        validate_answers(&value, &questions).with_context(|| {
            format!(
                "Jev model '{}' returned an incompatible Decisions response",
                self.model_id
            )
        })?;
        Ok(value)
    }

    /// Send once, then again on a fresh connection after each
    /// [`VOICE_HEDGE_DELAYS`] step while nothing has answered. The first valid
    /// answer wins and the rest are dropped. A primary failure returns at once,
    /// so auth/billing errors are never duplicated. Hedge failures are ignored
    /// while any other attempt is still pending.
    async fn send_hedged(&self, body: Vec<u8>, questions: &Map<String, Value>) -> Result<Value> {
        use futures::StreamExt;
        // All attempts send identical immutable wire bytes. Share their backing
        // rather than copying the full request for every hedge and retry.
        let body = bytes::Bytes::from(body);
        let attempt = |client: &Client, delay: Duration, primary: bool| {
            let body = body.clone();
            let client = client.clone();
            async move {
                if !delay.is_zero() {
                    tokio::time::sleep(delay).await;
                }
                let result = async {
                    let value = self.send_with(&client, &self.endpoint, body).await?;
                    validate_answers(&value, questions).with_context(|| {
                        format!(
                            "Jev model '{}' returned an incompatible Decisions response",
                            self.model_id
                        )
                    })?;
                    Ok::<_, anyhow::Error>(value)
                }
                .await;
                (primary, result)
            }
        };
        let mut attempts = futures::stream::FuturesUnordered::new();
        attempts.push(attempt(&self.client, Duration::ZERO, true));
        for (client, delay) in self.hedge_clients.iter().zip(VOICE_HEDGE_DELAYS) {
            attempts.push(attempt(client, delay, false));
        }
        let mut hedge_error = None;
        while let Some((primary, result)) = attempts.next().await {
            match result {
                Ok(value) => return Ok(value),
                Err(error) if primary => return Err(error),
                Err(error) => hedge_error = Some(error),
            }
        }
        Err(hedge_error.unwrap_or_else(|| anyhow!("Jev decision request failed")))
    }

    pub(super) async fn send(&self, endpoint: &str, body: Vec<u8>) -> Result<Value> {
        self.send_with(&self.client, endpoint, body.into()).await
    }

    /// Decisions requests are side-effect-free classifications, so transient
    /// overload responses (429/502/503/504/529) are retried with a short bounded
    /// backoff on the same provider and account. Auth, billing, redirect, and
    /// other failures are never retried and never fall back to another account.
    async fn send_with(
        &self,
        client: &Client,
        endpoint: &str,
        body: bytes::Bytes,
    ) -> Result<Value> {
        let mut attempt = 0;
        loop {
            let response = self.send_once(client, endpoint, body.clone()).await?;
            let status = response.status().as_u16();
            // A long Retry-After means a plan quota (hours), not overload.
            // Retrying cannot succeed, so surface the upgrade prompt at once.
            let long_wait = response
                .headers()
                .get(reqwest::header::RETRY_AFTER)
                .and_then(|value| value.to_str().ok())
                .and_then(|value| value.trim().parse::<u64>().ok())
                .is_some_and(|secs| Duration::from_secs(secs) > MAX_RETRY_AFTER);
            if attempt < TRANSIENT_RETRY_DELAYS.len() && is_transient_status(status) && !long_wait {
                let delay = retry_after(&response).unwrap_or(TRANSIENT_RETRY_DELAYS[attempt]);
                attempt += 1;
                crate::logging::info(&format!(
                    "Jev {} returned HTTP {status}; retry {attempt}/{} in {}ms",
                    self.provider.name(),
                    TRANSIENT_RETRY_DELAYS.len(),
                    delay.as_millis()
                ));
                tokio::time::sleep(delay).await;
                continue;
            }
            if status == 400 || status == 404 {
                bail!(
                    "Jev request for model '{}' returned HTTP {status}; verify the model supports the selected Decisions endpoint",
                    self.model_id
                );
            }
            return read_response(response, MAX_RESPONSE_BYTES, self.provider).await;
        }
    }

    async fn send_once(
        &self,
        client: &Client,
        endpoint: &str,
        body: bytes::Bytes,
    ) -> Result<Response> {
        let mut request = client
            .post(endpoint)
            .header(reqwest::header::CONTENT_TYPE, "application/json")
            .body(body);
        if !self.api_key.is_empty() {
            request = request.bearer_auth(&self.api_key);
        }
        if self.provider == JevProvider::Jcode && self.purpose == JevPurpose::Browser {
            // The gateway budgets browser handoffs separately so background
            // memory recall cannot exhaust interactive browsing.
            request = request.header("X-Jcode-Jev-Purpose", "browser");
        }
        if self.provider == JevProvider::OpenRouter {
            request = request.header("HTTP-Referer", "https://jcode.sh").header(
                "X-Title",
                match self.purpose {
                    JevPurpose::Memory => "Jcode Memory",
                    JevPurpose::Browser => "Jcode Browser",
                    JevPurpose::Voice => "Jcode Voice",
                },
            );
        }
        request.send().await.map_err(|_| {
            anyhow!(DecisionTransportFailure::Network)
                .context("Jev decision request failed or timed out; check the selected provider")
        })
    }
}

fn is_transient_status(status: u16) -> bool {
    matches!(status, 429 | 502 | 503 | 504 | 529)
}

/// Honor a short numeric Retry-After. Long waits fail fast instead of
/// stalling the caller beyond the bounded retry budget.
fn retry_after(response: &Response) -> Option<Duration> {
    let secs: u64 = response
        .headers()
        .get(reqwest::header::RETRY_AFTER)?
        .to_str()
        .ok()?
        .trim()
        .parse()
        .ok()?;
    let delay = Duration::from_secs(secs);
    if cfg!(test) {
        return Some(Duration::from_millis(1));
    }
    (delay <= MAX_RETRY_AFTER).then_some(delay)
}

#[cfg(test)]
pub(super) fn request_body(
    provider: JevProvider,
    state: Value,
    questions: &Map<String, Value>,
) -> Result<Vec<u8>> {
    request_body_for(JevPurpose::Memory, provider, state, questions)
}

#[cfg(test)]
pub(super) fn request_body_for(
    purpose: JevPurpose,
    provider: JevProvider,
    state: Value,
    questions: &Map<String, Value>,
) -> Result<Vec<u8>> {
    request_body_with_model(purpose, provider, provider.model(), state, questions)
}

pub(super) fn request_body_with_model(
    purpose: JevPurpose,
    provider: JevProvider,
    model: &str,
    state: Value,
    questions: &Map<String, Value>,
) -> Result<Vec<u8>> {
    if purpose == JevPurpose::Browser {
        ensure!(
            questions.len() == 1
                && questions.get("action").is_some_and(|question| {
                    question["type"] == "choice"
                        && question["instructions"]
                            .as_str()
                            .is_some_and(|s| !s.trim().is_empty())
                        && question["criteria"].as_object().is_some_and(|criteria| {
                            (2..=255).contains(&criteria.len())
                                && criteria.values().all(Value::is_string)
                        })
                }),
            "Browser Decisions requires exactly one action choice question with text instructions and 2 to 255 text criteria"
        );
    }
    ensure!(
        state.is_string() || state.is_object() || state.is_array(),
        "Jev state must be text, an object, or an array"
    );
    ensure!(
        (1..=provider.max_questions()).contains(&questions.len()),
        "Jev requests require between 1 and {} questions",
        provider.max_questions()
    );
    for (id, question) in questions {
        ensure!(!id.is_empty() && id.len() <= 64, "Invalid Jev question ID");
        let instructions = &question["instructions"];
        ensure!(
            instructions.is_string() || instructions.is_object() || instructions.is_array(),
            "Jev questions require instructions"
        );
        match question["type"].as_str() {
            Some("noul") => {}
            Some("choice") => {
                let criteria = question["criteria"].as_object();
                ensure!(
                    criteria.is_some_and(|criteria| {
                        (2..=255).contains(&criteria.len())
                            && criteria.values().all(|v| v.is_string() || v.is_null())
                    }),
                    "Jev choice questions require 2 to 255 described options"
                );
            }
            Some("score") => ensure!(
                question["criteria"].as_array().is_some_and(|criteria| {
                    (2..=255).contains(&criteria.len()) && criteria.iter().all(Value::is_string)
                }),
                "Jev score questions require 2 to 255 level descriptions"
            ),
            _ => bail!("Unsupported Jev question type; expected noul, choice, or score"),
        }
        if provider == JevProvider::Jcode && purpose != JevPurpose::Browser {
            ensure!(
                question["type"] == "noul"
                    && instructions.as_str().is_some_and(|s| !s.trim().is_empty())
                    && question["criteria"]["true"].is_string()
                    && question["criteria"]["false"].is_string(),
                "Jcode memory Decisions supports noul questions with text instructions and true/false criteria"
            );
        }
    }
    // String state is accepted by every provider and preserves the existing
    // OpenRouter Decisions wire contract. Direct providers retain structured data.
    let state =
        if matches!(provider, JevProvider::OpenRouter | JevProvider::Jcode) && !state.is_string() {
            Value::String(serde_json::to_string(&state).map_err(|_| anyhow!("Invalid Jev state"))?)
        } else {
            state
        };
    let body = serde_json::to_vec(&json!({
        "model": model, "state": state, "questions": questions
    }))
    .map_err(|_| anyhow!("Could not encode Jev request"))?;
    ensure!(
        body.len() <= MAX_REQUEST_BYTES,
        "Jev request exceeds the bounded context size"
    );
    Ok(body)
}

/// Parse the gateway's plan-quota body. Only trusted, bounded fields are kept,
/// and the upgrade link must be an https jcode.sh URL so a compromised or
/// misconfigured gateway cannot inject an arbitrary link into the UI.
async fn read_quota_exceeded(
    response: Response,
) -> Option<crate::subscription_notice::QuotaExceeded> {
    let bytes = response.bytes().await.ok()?;
    if bytes.len() > 4096 {
        return None;
    }
    let body: Value = serde_json::from_slice(&bytes).ok()?;
    let error = body.get("error")?;
    if error.get("code")?.as_str()? != "quota_exceeded" {
        return None;
    }
    let text = |key: &str| {
        error
            .get(key)
            .and_then(Value::as_str)
            .map(|value| value.chars().take(300).collect::<String>())
    };
    let upgrade_url = text("upgrade_url").filter(|url| {
        url.starts_with("https://jcode.sh/") || url.starts_with("https://www.jcode.sh/")
    });
    Some(crate::subscription_notice::QuotaExceeded {
        feature: text("purpose").unwrap_or_else(|| "decision".into()),
        tier: text("tier"),
        upgrade_tier: text("upgrade_tier"),
        upgrade_url,
        resets_at: text("resets_at"),
    })
}

async fn read_response(
    mut response: Response,
    limit: usize,
    provider: JevProvider,
) -> Result<Value> {
    let status = response.status();
    if !status.is_success() {
        if provider == JevProvider::Jcode && status.as_u16() == 429 {
            if let Some(quota) = read_quota_exceeded(response).await {
                crate::subscription_notice::record(quota.clone());
                return Err(quota.into());
            }
            return Err(anyhow!(DecisionTransportFailure::Http(429)).context(
                "Jev returned HTTP 429: selected provider is rate limited or overloaded; try again later"
            ));
        }
        let hint = match status.as_u16() {
            401 => "selected provider credential is invalid or revoked",
            403 => "selected provider denied access or the account is not entitled",
            402 => "selected provider credits or account spending limit are exhausted",
            404 => "selected gateway does not support this Jev endpoint",
            429 | 529 => "selected provider is rate limited or overloaded; try again later",
            300..=399 => "redirect refused to protect provider credentials",
            _ => "selected provider is unavailable or rejected the request",
        };
        return Err(anyhow!(DecisionTransportFailure::Http(status.as_u16()))
            .context(format!("Jev returned HTTP {}: {hint}", status.as_u16())));
    }
    ensure!(
        !response
            .content_length()
            .is_some_and(|length| length > limit as u64),
        "Jev response exceeds the bounded response size"
    );
    let mut bytes = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(|_| {
        anyhow!(DecisionTransportFailure::Network).context("Could not read Jev response")
    })? {
        ensure!(
            bytes.len().saturating_add(chunk.len()) <= limit,
            "Jev response exceeds the bounded response size"
        );
        bytes.extend_from_slice(&chunk);
    }
    // Never retain serde's diagnostic, which can quote untrusted response data.
    serde_json::from_slice(&bytes).map_err(|_| anyhow!("Jev returned invalid response JSON"))
}

pub(super) fn validate_answers(value: &Value, questions: &Map<String, Value>) -> Result<()> {
    let answers = value["answers"]
        .as_object()
        .ok_or_else(|| anyhow!("Jev returned no typed answers"))?;
    ensure!(
        answers.len() == questions.len(),
        "Jev returned an incomplete or unexpected answer set"
    );
    for (id, question) in questions {
        let answer = answers
            .get(id)
            .ok_or_else(|| anyhow!("Jev omitted a requested answer"))?;
        ensure!(
            answer["type"] == question["type"],
            "Jev answer type does not match its question"
        );
        if question["type"] == "noul" {
            ensure!(
                answer["noul"]
                    .as_f64()
                    .is_some_and(|v| v.is_finite() && (0.0..=1.0).contains(&v)),
                "Jev returned an invalid noul probability"
            );
        }
    }
    Ok(())
}
