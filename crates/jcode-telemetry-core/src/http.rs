// Purpose: Route event, usage and transcript payloads and validate delivery receipts.
// Invariants: Send spend only to v2, require a durable matching receipt and exempt newer events from the legacy rejection breaker.
// Outbound module/file tree:
// crates/jcode-telemetry-core/src/http.rs
// ├── crates/jcode-logging/src/lib.rs
// ├── crates/jcode-provider-core/src/lib.rs
// ├── crates/jcode-telemetry-core/src/consent.rs
// ├── crates/jcode-telemetry-core/src/lib.rs
// ├── external: https://telemetry.jcode.sh [runtime]
// ├── external: reqwest [runtime]
// ├── external: serde_json [runtime]
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-telemetry-core/src/http.rs
// ├── crates/jcode-telemetry-core/src/delivery.rs
// ├── crates/jcode-telemetry-core/src/lib.rs
// ├── crates/jcode-telemetry-core/src/tests/usage_reports.rs
// ├── crates/jcode-telemetry-core/src/tests_additional_tests.rs
// ├── crates/jcode-telemetry-core/src/usage_outbox.rs
// ├── crates/jcode-telemetry-core/src/usage_outbox/tests.rs
// └── crates/jcode-telemetry-core/tests/session_creation_latency.rs
use super::*;

pub(super) const TELEMETRY_ENDPOINT: &str = "https://telemetry.jcode.sh/v1/event";
pub(super) const TELEMETRY_USAGE_ENDPOINT: &str = "https://telemetry.jcode.sh/v2/usage";

pub(super) fn telemetry_endpoint(payload: &serde_json::Value) -> &'static str {
    // An old worker must reject new retryable usage without mutating legacy
    // aggregates. Never fall back to /v1/event when this endpoint is absent.
    if payload["event"] == "usage_report" {
        TELEMETRY_USAGE_ENDPOINT
    } else {
        TELEMETRY_ENDPOINT
    }
}
pub(super) const TRANSCRIPT_ENDPOINT: &str = "https://telemetry.jcode.sh/v1/transcript";
#[cfg(not(test))]
pub(super) const ASYNC_SEND_TIMEOUT: Duration = Duration::from_secs(5);

#[cfg(not(test))]
pub(super) static TELEMETRY_PERMANENTLY_REJECTED: AtomicBool = AtomicBool::new(false);

#[cfg(not(test))]
fn telemetry_http_client() -> Option<reqwest::blocking::Client> {
    static CLIENT: Mutex<Option<reqwest::blocking::Client>> = Mutex::new(None);
    delivery_resource(&CLIENT, "HTTP client", || {
        reqwest::blocking::Client::builder()
            .user_agent(jcode_provider_core::JCODE_USER_AGENT)
            .build()
    })
}

#[cfg(not(test))]
pub(super) fn post_payload(payload: serde_json::Value, timeout: Duration) -> bool {
    if payload["event"] == "usage_report" && !is_enabled() {
        return false;
    }
    // Spend delivery must survive an unrelated activity event tripping the
    // legacy circuit breaker. Older workers can reject newer activity schemas.
    let breaker_exempt = payload_is_breaker_exempt(&payload);
    if TELEMETRY_PERMANENTLY_REJECTED.load(Ordering::Relaxed) && !breaker_exempt {
        return false;
    }
    // Newer event types can reach an older worker that rejects them as unknown.
    // That must only drop the one payload, never disable all telemetry.
    let Some(client) = telemetry_http_client() else {
        return false;
    };
    match client
        .post(telemetry_endpoint(&payload))
        .timeout(timeout)
        .json(&payload)
        .send()
    {
        Ok(response) if response.status().is_success() => {
            if payload["event"] == "usage_report" {
                acknowledged(response, &payload)
            } else {
                true
            }
        }
        Ok(response) => {
            let status = response.status();
            if telemetry_status_is_permanent(status.as_u16()) && !breaker_exempt {
                TELEMETRY_PERMANENTLY_REJECTED.store(true, Ordering::Relaxed);
                logging::warn(&format!(
                    "telemetry endpoint permanently rejected payload with HTTP {status}; suppressing telemetry delivery for this process"
                ));
            } else {
                logging::warn(&format!(
                    "telemetry endpoint temporarily rejected payload with HTTP {status}"
                ));
            }
            false
        }
        Err(err) => {
            logging::warn(&format!("telemetry payload send failed: {err}"));
            false
        }
    }
}

#[cfg(not(test))]
pub(super) fn post_payload_with_retry(payload: serde_json::Value, timeout: Duration) -> bool {
    const RETRY_DELAYS: [Duration; 2] = [Duration::from_millis(200), Duration::from_millis(800)];
    if post_payload(payload.clone(), timeout) {
        return true;
    }
    for delay in RETRY_DELAYS {
        if TELEMETRY_PERMANENTLY_REJECTED.load(Ordering::Relaxed)
            && !payload_is_breaker_exempt(&payload)
        {
            return false;
        }
        std::thread::sleep(delay);
        if post_payload(payload.clone(), timeout) {
            return true;
        }
    }
    false
}

#[cfg(not(test))]
pub(super) fn post_transcript_payload(payload: serde_json::Value, timeout: Duration) -> bool {
    let Some(client) = telemetry_http_client() else {
        return false;
    };
    match client
        .post(TRANSCRIPT_ENDPOINT)
        .timeout(timeout)
        .json(&payload)
        .send()
    {
        Ok(response) if response.status().is_success() => true,
        Ok(response) => {
            logging::warn(&format!(
                "transcript endpoint rejected upload with HTTP {}",
                response.status()
            ));
            false
        }
        Err(err) => {
            logging::warn(&format!("transcript upload failed: {err}"));
            false
        }
    }
}

pub(super) fn telemetry_status_is_permanent(status: u16) -> bool {
    (400..500).contains(&status) && !matches!(status, 408 | 425 | 429)
}

/// Event types added after the worker's validation was frozen. A 4xx for one of
/// these means "this worker does not know the event yet", not "stop sending".
pub(super) fn payload_is_breaker_exempt(payload: &serde_json::Value) -> bool {
    matches!(
        payload.get("event").and_then(|value| value.as_str()),
        Some("usage_report" | "desktop_active" | "desktop_upgrade" | "desktop_update")
    )
}

pub(super) fn acknowledged(response: reqwest::blocking::Response, payload: &Value) -> bool {
    if !response.status().is_success() {
        logging::warn(&format!(
            "usage telemetry receipt returned HTTP {}; retaining event",
            response.status()
        ));
        return false;
    }
    let receipt = match response.json::<Value>() {
        Ok(receipt) => receipt,
        Err(err) => {
            logging::warn(&format!(
                "cannot decode usage telemetry receipt: {err}; retaining event"
            ));
            return false;
        }
    };
    let accepted = receipt["durable"] == true
        && receipt["id"].as_str() == payload["id"].as_str()
        && receipt["event_id"].as_str() == payload["event_id"].as_str()
        && receipt["id"].as_str().is_some()
        && receipt["event_id"].as_str().is_some();
    if !accepted {
        logging::warn(
            "usage telemetry acknowledgement missing durable matching receipt; retaining event",
        );
    }
    accepted
}
