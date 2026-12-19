// Purpose: Read billing periods and submit spending caps, checkout, portal and plan requests.
// Invariants: Encode integer limits exactly and validate returned navigation URLs.
// Outbound module/file tree:
// crates/jcode-base/src/subscription_api/billing.rs
// ├── crates/jcode-base/src/subscription_api.rs
// ├── external: Jcode billing API [runtime]
// ├── external: anyhow [runtime]
// ├── external: reqwest [runtime]
// ├── external: serde [runtime]
// ├── external: serde_json [runtime]
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-base/src/subscription_api/billing.rs
// ├── crates/jcode-base/src/subscription_api.rs
// └── crates/jcode-base/src/subscription_api_tests.rs
use super::*;

/// Usage-billing state for the current period, from `GET /v1/billing`.
#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
pub struct BillingStatus {
    #[serde(default)]
    pub monthly_hard_cap_cents: u64,
    /// Monthly plan in dollars, present only for active subscribers.
    #[serde(default)]
    pub plan_usd: Option<u64>,
    #[serde(default)]
    pub activation: BillingActivation,
    #[serde(default)]
    pub promotional_credit: BillingCredit,
    #[serde(default)]
    pub period: BillingPeriod,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
pub struct BillingActivation {
    #[serde(default)]
    pub state: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
pub struct BillingCredit {
    #[serde(default)]
    pub original_microusd: u64,
    #[serde(default)]
    pub remaining_microusd: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
pub struct BillingPeriod {
    #[serde(default)]
    pub resets_at: Option<String>,
    #[serde(default)]
    pub billable_microusd: u64,
    #[serde(default)]
    pub remaining_cap_microusd: u64,
}

impl BillingStatus {
    pub fn monthly_hard_cap_usd(&self) -> f64 {
        self.monthly_hard_cap_cents as f64 / 100.0
    }

    pub fn billable_usd(&self) -> f64 {
        self.period.billable_microusd as f64 / 1_000_000.0
    }

    pub fn promotional_credit_usd(&self) -> f64 {
        self.promotional_credit.remaining_microusd as f64 / 1_000_000.0
    }
}

#[derive(Deserialize)]
struct BillingEnvelope {
    billing: BillingStatus,
}

#[derive(Deserialize)]
struct PortalWire {
    url: String,
}

async fn account_response_body(
    response: reqwest::Response,
) -> std::result::Result<String, AccountApiError> {
    let status = response.status();
    let body = response.text().await.map_err(offline)?;
    if status.is_success() {
        return Ok(body);
    }
    Err(match status {
        StatusCode::UNAUTHORIZED => AccountApiError::Unauthorized,
        StatusCode::FORBIDDEN => AccountApiError::Forbidden,
        _ => AccountApiError::Http {
            status: status.as_u16(),
            code: error_code(&body),
        },
    })
}

/// Fetch usage billing (monthly hard cap, period spend, credit).
pub async fn fetch_billing_with(
    client: &reqwest::Client,
    api_base: &str,
    api_key: &str,
) -> std::result::Result<BillingStatus, AccountApiError> {
    let response = client
        .get(endpoint_url(api_base, "billing"))
        .bearer_auth(api_key)
        .timeout(ME_FETCH_TIMEOUT)
        .send()
        .await
        .map_err(offline)?;
    let body = account_response_body(response).await?;
    serde_json::from_str::<BillingEnvelope>(&body)
        .map(|envelope| envelope.billing)
        .map_err(|_| AccountApiError::InvalidResponse("malformed /v1/billing JSON"))
}

#[derive(Serialize)]
struct MonthlyHardCapRequest {
    monthly_hard_cap_cents: u64,
}

#[derive(Serialize)]
struct PlanRequest {
    plan_usd: u64,
}

/// Set the monthly spending hard cap, in whole cents. Returns the new state.
pub async fn set_monthly_hard_cap_with(
    client: &reqwest::Client,
    api_base: &str,
    api_key: &str,
    cents: u64,
) -> std::result::Result<BillingStatus, AccountApiError> {
    let response = client
        .put(endpoint_url(api_base, "billing/hard-cap"))
        .bearer_auth(api_key)
        .json(&MonthlyHardCapRequest {
            monthly_hard_cap_cents: cents,
        })
        .timeout(ME_FETCH_TIMEOUT)
        .send()
        .await
        .map_err(offline)?;
    let body = account_response_body(response).await?;
    serde_json::from_str::<BillingEnvelope>(&body)
        .map(|envelope| envelope.billing)
        .map_err(|_| AccountApiError::InvalidResponse("malformed /v1/billing/hard-cap JSON"))
}

/// Create a short-lived Stripe billing portal session (payment method,
/// invoices, cancellation). Only `https://` URLs are returned.
pub async fn billing_portal_url_with(
    client: &reqwest::Client,
    api_base: &str,
    api_key: &str,
) -> std::result::Result<String, AccountApiError> {
    let response = client
        .post(endpoint_url(api_base, "billing/portal"))
        .bearer_auth(api_key)
        .timeout(DEVICE_REQUEST_TIMEOUT)
        .send()
        .await
        .map_err(offline)?;
    let body = account_response_body(response).await?;
    let url = serde_json::from_str::<PortalWire>(&body)
        .map_err(|_| AccountApiError::InvalidResponse("malformed billing portal JSON"))?
        .url;
    if !url.starts_with("https://") {
        return Err(AccountApiError::InvalidResponse(
            "billing portal URL was not https",
        ));
    }
    Ok(url)
}

/// Open Stripe Checkout for a new subscription at `plan_usd` dollars a month
/// (a multiple of $10). Stripe Checkout offers Link and saved cards, so most
/// people never retype card details. Only `checkout.stripe.com` URLs are
/// returned.
pub async fn start_subscription_checkout_with(
    client: &reqwest::Client,
    api_base: &str,
    api_key: &str,
    plan_usd: u64,
) -> std::result::Result<String, AccountApiError> {
    let response = client
        .post(endpoint_url(api_base, "billing/subscribe"))
        .bearer_auth(api_key)
        .json(&PlanRequest { plan_usd })
        .timeout(DEVICE_REQUEST_TIMEOUT)
        .send()
        .await
        .map_err(offline)?;
    let body = account_response_body(response).await?;
    let url = serde_json::from_str::<PortalWire>(&body)
        .map_err(|_| AccountApiError::InvalidResponse("malformed checkout JSON"))?
        .url;
    if !url.starts_with("https://checkout.stripe.com/") {
        return Err(AccountApiError::InvalidResponse(
            "checkout URL was not Stripe Checkout",
        ));
    }
    Ok(url)
}

/// Result of an in-place plan switch.
#[derive(Debug, Clone, Deserialize, PartialEq)]
pub struct PlanChange {
    pub plan_usd: u64,
    pub monthly_limit_usd: f64,
    /// When the new price applies, e.g. "next_invoice".
    #[serde(default)]
    pub effective: String,
}

/// Switch an active subscription to `plan_usd` dollars a month. Uses the
/// payment method already on the subscription, so nothing is entered.
pub async fn change_plan_with(
    client: &reqwest::Client,
    api_base: &str,
    api_key: &str,
    plan_usd: u64,
) -> std::result::Result<PlanChange, AccountApiError> {
    let response = client
        .post(endpoint_url(api_base, "billing/plan"))
        .bearer_auth(api_key)
        .json(&PlanRequest { plan_usd })
        .timeout(DEVICE_REQUEST_TIMEOUT)
        .send()
        .await
        .map_err(offline)?;
    let body = account_response_body(response).await?;
    serde_json::from_str(&body)
        .map_err(|_| AccountApiError::InvalidResponse("malformed plan change JSON"))
}

#[cfg(test)]
mod scalar_payload_tests {
    use super::*;

    #[test]
    fn account_scalar_payloads_match_exact_legacy_wire() {
        let client = reqwest::Client::new();
        for value in [0, 1, u64::MAX] {
            let cap = MonthlyHardCapRequest {
                monthly_hard_cap_cents: value,
            };
            let plan = PlanRequest { plan_usd: value };
            let cap_bytes = serde_json::to_vec(&serde_json::json!({
                "monthly_hard_cap_cents": value
            }))
            .unwrap();
            let plan_bytes = serde_json::to_vec(&serde_json::json!({ "plan_usd": value })).unwrap();
            assert_eq!(serde_json::to_vec(&cap).unwrap(), cap_bytes);
            assert_eq!(serde_json::to_vec(&plan).unwrap(), plan_bytes);

            // Build only, never send: verify reqwest retains the exact wire body.
            for (path, body, expected) in [
                (
                    "billing/hard-cap",
                    client.put("https://example.invalid").json(&cap),
                    &cap_bytes,
                ),
                (
                    "billing/subscribe",
                    client.post("https://example.invalid").json(&plan),
                    &plan_bytes,
                ),
                (
                    "billing/plan",
                    client.post("https://example.invalid").json(&plan),
                    &plan_bytes,
                ),
            ] {
                let request = body.build().unwrap();
                assert_eq!(
                    request.body().unwrap().as_bytes().unwrap(),
                    expected,
                    "{path}"
                );
            }
        }
    }
}
