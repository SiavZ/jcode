// Purpose: Classify provider failures, encode switch prompts and enforce the three automatic switching permissions.
// Invariants: Automatic switches require consent, source membership and target approval. A policy rejection alone cannot disable a provider.
// Outbound module/file tree:
// crates/jcode-provider-core/src/failover.rs
// ├── crates/jcode-provider-core/src/failover/tests.rs
// ├── external: serde [runtime]
// └── external: serde_json [runtime]
// Inbound consuming file tree:
// crates/jcode-provider-core/src/failover.rs
// ├── crates/jcode-app-core/src/mobile_push_tests/payload_tests.rs
// ├── crates/jcode-app-core/src/serverless_client/completion.rs
// ├── crates/jcode-app-core/src/serverless_client/inference.rs
// ├── crates/jcode-app-core/src/serverless_client/inference/tests.rs
// ├── crates/jcode-provider-core/src/failover/tests.rs
// ├── crates/jcode-provider-core/src/lib.rs
// ├── crates/jcode-provider-openrouter-runtime/src/openrouter_sse_stream/retry_policy.rs
// ├── crates/jcode-tui/src/tui/app/helpers_rate_limit_parse.rs
// ├── crates/jcode-tui/src/tui/app/model_context.rs
// ├── crates/jcode-tui/src/tui/app/model_context_failover_notices.rs
// ├── crates/jcode-tui/src/tui/app/model_context_fallback_recovery.rs
// ├── crates/jcode-tui/src/tui/app/model_context_offers.rs
// ├── crates/jcode-tui/src/tui/app/model_context_turn_error.rs
// ├── crates/jcode-tui/src/tui/app/tests/remote_failover_routes.rs
// ├── crates/jcode-tui/src/tui/app/tests/support_failover/part_01/failover_prompt.rs
// ├── crates/jcode-tui/src/tui/app/tests/support_failover/part_02.rs
// ├── crates/jcode-tui/src/tui/app/tests/support_failover/part_02/failover_recovery.rs
// └── crates/jcode-tui/src/tui/app/tests/window_accounts_local.rs
use serde::{Deserialize, Serialize};

/// How the error of a failed session save starts. The disk failed, not the
/// account, whatever the system calls it ("Disk quota exceeded").
pub const SESSION_SAVE_FAILED: &str = "Could not save the session";

const PROVIDER_FAILOVER_PROMPT_PREFIX: &str = "[jcode-provider-failover]";

/// Preflight result shared across the worker's string-only inference boundary.
pub const MISSING_PROVIDER: &str = "No model provider configured for this request. Use `/login` to connect a provider or `/model` to select a configured model.";

/// Shared permission gate for automatic account/model switches. Explicit user
/// selections do not use this gate. Eligibility must be recomputed immediately
/// before applying a switch, not trusted from an earlier offer or countdown.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AutomaticFailoverEligibility {
    pub automatic_consent: bool,
    pub source_pool_member: bool,
    pub target_pool_approved: bool,
}

impl AutomaticFailoverEligibility {
    pub fn denial_reason(self) -> Option<&'static str> {
        if !self.automatic_consent {
            Some("countdown auto-switch is disabled")
        } else if !self.source_pool_member {
            Some("source account is not in the auto-switch group")
        } else if !self.target_pool_approved {
            Some("target account is not eligible in the auto-switch group")
        } else {
            None
        }
    }

    pub fn allowed(self) -> bool {
        self.denial_reason().is_none()
    }
}

#[cfg(test)]
mod automatic_eligibility_tests {
    use super::AutomaticFailoverEligibility;

    #[test]
    fn every_permission_is_required_and_can_be_revoked() {
        for automatic_consent in [false, true] {
            for source_pool_member in [false, true] {
                for target_pool_approved in [false, true] {
                    let gate = AutomaticFailoverEligibility {
                        automatic_consent,
                        source_pool_member,
                        target_pool_approved,
                    };
                    assert_eq!(
                        gate.allowed(),
                        automatic_consent && source_pool_member && target_pool_approved
                    );
                    assert_eq!(gate.denial_reason().is_none(), gate.allowed());
                }
            }
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ProviderFailoverPrompt {
    pub from_provider: String,
    pub from_label: String,
    pub to_provider: String,
    pub to_label: String,
    /// Exact pool-approved model request. Old prompts without a route require manual consent.
    #[serde(default)]
    pub target_route: Option<String>,
    pub reason: String,
    pub estimated_input_chars: usize,
    pub estimated_input_tokens: usize,
}

impl ProviderFailoverPrompt {
    pub fn to_error_message(&self) -> String {
        let payload = serde_json::to_string(self).unwrap_or_else(|_| "{}".to_string());
        format!(
            "{PROVIDER_FAILOVER_PROMPT_PREFIX}{payload}\n{} is unavailable; switching to {} would resend about {} input tokens (~{} chars).",
            self.from_label, self.to_label, self.estimated_input_tokens, self.estimated_input_chars,
        )
    }
}

pub fn parse_failover_prompt_message(message: &str) -> Option<ProviderFailoverPrompt> {
    let line = message.lines().next()?.trim();
    let json = line.strip_prefix(PROVIDER_FAILOVER_PROMPT_PREFIX)?;
    let prompt: ProviderFailoverPrompt = serde_json::from_str(json).ok()?;
    // Check both the entire error chain and the decoded JSON reason. A
    // provider-switch offer would resend the original input.
    (crate::recovery::turn_stop(message).is_none()
        && crate::recovery::turn_stop(&prompt.reason).is_none())
    .then_some(prompt)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FailoverDecision {
    None,
    RetryNextProvider,
    RetryAndMarkUnavailable,
}

impl FailoverDecision {
    pub fn should_failover(self) -> bool {
        !matches!(self, Self::None)
    }

    pub fn should_mark_provider_unavailable(self) -> bool {
        matches!(self, Self::RetryAndMarkUnavailable)
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::None => "none",
            Self::RetryNextProvider => "retry-next-provider",
            Self::RetryAndMarkUnavailable => "retry-and-mark-unavailable",
        }
    }
}

fn contains_independent_status_code(haystack: &str, code: &str) -> bool {
    let haystack_bytes = haystack.as_bytes();
    let code_len = code.len();

    haystack.match_indices(code).any(|(start, _)| {
        let before_ok = start == 0 || !haystack_bytes[start - 1].is_ascii_digit();
        let end = start + code_len;
        let after_ok = end == haystack_bytes.len() || !haystack_bytes[end].is_ascii_digit();
        before_ok && after_ok
    })
}

/// Only explicit plan/window or balance exhaustion bypasses the TUI countdown.
/// HTTP 429, rate limits, billing errors and generic quota errors are ambiguous.
pub fn is_definitive_usage_exhaustion(message: &str) -> bool {
    let lower = message.to_ascii_lowercase();
    if crate::recovery::turn_stop_lowercase(&lower).is_some() {
        return false;
    }
    definitive_usage_exhaustion(&lower)
}

fn definitive_usage_exhaustion(lower: &str) -> bool {
    [
        "usage_limit_reached",
        "usage limit reached",
        "usage limit has been reached",
        "you have reached your usage limit",
        "you have reached your weekly limit",
        "usage exhausted",
        "selected serverless account has exhausted its usage quota",
        "quota exhausted",
        "quota has been exhausted",
        "quota_exhausted",
        "individual quota reached",
        "credits have run out",
        "credit balance is too low",
        "insufficient_quota",
        "insufficient credit",
        "weekly limit reached",
        "weekly limit has been reached",
        "weekly usage limit reached",
    ]
    .iter()
    .any(|needle| lower.contains(needle))
}

/// A request-specific rejection can carry the same 403 as an account failure.
pub fn is_content_policy_error(message: &str) -> bool {
    let lower = message.to_ascii_lowercase();
    lower
        .lines()
        .filter(|line| !is_request_metadata(line))
        .any(|line| {
            line.contains("content_policy_violation")
                || line.contains("content policy violation")
                || line.contains("blocked by content safety policy")
                || line.contains("content blocked by safety policy")
        })
}

pub fn classify_failover_error_message(message: &str) -> FailoverDecision {
    // Both routing reports quote earlier failures. Caching either one nests
    // reports and restarts the provider cooldown on every turn.
    let message = message.trim_start();
    if message.starts_with(PROVIDER_FAILOVER_PROMPT_PREFIX)
        || message.starts_with("No tokens/providers left:")
        || message.contains(SESSION_SAVE_FAILED)
        || is_content_policy_error(message)
    {
        return FailoverDecision::None;
    }
    let lower = message.to_ascii_lowercase();
    if crate::recovery::turn_stop_lowercase(&lower).is_some() {
        return FailoverDecision::None;
    }

    let request_size_or_context = [
        "context length",
        "context_length",
        "context window",
        "maximum context",
        "prompt is too long",
        "input is too long",
        "too many tokens",
        "max tokens",
        "token limit",
        "token_limit",
        "413 payload too large",
        "413 request entity too large",
    ]
    .iter()
    .any(|needle| lower.contains(needle))
        || contains_independent_status_code(&lower, "413");
    if request_size_or_context {
        return FailoverDecision::RetryNextProvider;
    }

    let rate_or_quota = definitive_usage_exhaustion(&lower)
        || [
            "rate limit",
            "rate-limited",
            "too many requests",
            "quota",
            "credit balance",
            "credits have run out",
            "insufficient credit",
            "billing",
            "payment required",
            "usage tier",
            // Plan/usage-window exhaustion, e.g. OpenAI OAuth `usage_limit_reached`.
            "usage_limit",
            "usage limit",
        ]
        .iter()
        .any(|needle| lower.contains(needle))
        || contains_independent_status_code(&lower, "429")
        || contains_independent_status_code(&lower, "402");
    if rate_or_quota {
        return FailoverDecision::RetryAndMarkUnavailable;
    }

    // After same-model retries, a temporary verification failure can still
    // carry HTTP 403 Forbidden. Do not cool down or switch the selected route.
    let forbidden = (lower.contains("forbidden")
        || contains_independent_status_code(&lower, "403"))
        && !jcode_tool_types::recovery::model_access_check_failed_lowercase(&lower);

    let auth_or_access = [
        // Some backends omit HTTP status codes for disabled accounts.
        "account_deactivated",
        "account_disabled",
        "account_banned",
        "account_suspended",
        "account has been deactivated",
        "account has been disabled",
        "account has been banned",
        "account has been suspended",
        "account is deactivated",
        "account is disabled",
        "account is banned",
        "account is suspended",
        "account suspended",
        "account banned",
        "organization has been disabled",
        "access denied",
        "not accessible by integration",
        "provider unavailable",
        "provider not available",
        "provider is unavailable",
        "provider currently unavailable",
        "provider not configured",
        "credentials are not configured",
        "no credentials",
        "token exchange failed",
        // Cached permanent refresh rejection no longer carries the original
        // OAuth error code or HTTP status, but still needs account failover.
        "refresh token was previously rejected",
        "authentication failed",
        "unauthorized",
    ]
    .iter()
    .any(|needle| lower.contains(needle))
        || crate::transport::has_rejected_oauth_grant(&lower)
        || contains_independent_status_code(&lower, "401")
        || forbidden;
    if auth_or_access {
        return FailoverDecision::RetryAndMarkUnavailable;
    }

    FailoverDecision::None
}

/// True when an error means "this account is out of credit / payment
/// required" (HTTP 402 or billing wording) and will not recover by itself.
///
/// A usage-window 402 that carries a reset instant (`resets_at`/`reset_at`,
/// e.g. Openference's "1500 requests per 5 hours") is excluded: jcode holds
/// and auto-resumes those instead of switching provider. Only the response
/// body is searched for the reset fields (the text after `response:` in a
/// formatted HTTP error), so an endpoint URL or query string that happens to
/// contain those words does not hide a real out-of-credit error.
pub fn is_billing_exhausted_error_message(message: &str) -> bool {
    let lower = message.to_ascii_lowercase();
    let payload = if let Some(idx) = lower.find("response:") {
        lower[idx + "response:".len()..].to_string()
    } else {
        lower
            .lines()
            .filter(|line| !is_request_metadata(line))
            .collect::<Vec<_>>()
            .join("\n")
    };
    if payload.contains("resets_at") || payload.contains("reset_at") {
        return false;
    }
    // An explicit authentication, rate-limit or server failure cannot become
    // billing exhaustion because a model, endpoint or hint mentions payment.
    if let Some(status) = parse_http_status_message(&lower) {
        return status == 402;
    }
    contains_independent_status_code(&payload, "402")
        || [
            "payment required",
            "insufficient credit",
            "insufficient balance",
            "insufficient_balance",
            "credit balance",
            "credits have run out",
            "out of credit",
        ]
        .iter()
        .any(|needle| payload.contains(needle))
}

fn is_request_metadata(line: &str) -> bool {
    ["endpoint:", "model:", "auth:"]
        .iter()
        .any(|prefix| line.trim_start().starts_with(prefix))
}

/// Parse a formatted status, a relayed HTTP status, or a leading status code.
/// Request metadata and codes embedded in identifiers or longer numbers are ignored.
pub fn parse_http_status_message(message: &str) -> Option<u16> {
    let lower = message.to_ascii_lowercase();
    for line in lower.lines().filter(|line| !is_request_metadata(line)) {
        let line = line.trim_start();
        let tail = ["status:", "http ", "anthropic api error ("]
            .iter()
            .find_map(|marker| {
                line.match_indices(marker).find_map(|(idx, _)| {
                    let boundary = idx == 0
                        || !line.as_bytes()[idx - 1].is_ascii_alphanumeric()
                            && line.as_bytes()[idx - 1] != b'_';
                    boundary.then_some(&line[idx + marker.len()..])
                })
            })
            .unwrap_or(line)
            .trim_start();
        let digits = tail.bytes().take_while(u8::is_ascii_digit).count();
        if digits == 3
            && !tail
                .as_bytes()
                .get(digits)
                .is_some_and(|byte| byte.is_ascii_alphanumeric() || *byte == b'_')
            && let Ok(status) = tail[..digits].parse::<u16>()
            && (100..600).contains(&status)
        {
            return Some(status);
        }
    }
    None
}

/// Whether a failed request means the provider is temporarily overloaded on
/// its side: HTTP 5xx (including the non-standard 529 "overloaded"), or the
/// wording providers use for a busy period ("heavy usage", "try again in a
/// moment"). The provider answered, so this is not a network problem, but
/// waiting and resending the same turn usually works.
///
/// Permanent failures are never an overload, even when their body happens
/// to use overload wording (a 404 model-not-found saying "temporarily
/// unavailable"): the statuses the provider runtime refuses to retry
/// (400, 401, 402, 403, 404, 405, 406, 422) are rejected before the wording
/// is checked.
pub fn is_provider_overload_message(message: &str) -> bool {
    // "Resource temporarily unavailable" can be the disk's answer to a save.
    if message.contains(SESSION_SAVE_FAILED) {
        return false;
    }
    let status = parse_http_status_message(message);
    if matches!(status, Some(400 | 401 | 402 | 403 | 404 | 405 | 406 | 422)) {
        return false;
    }
    let lower = message.to_ascii_lowercase();
    status.is_some_and(|code| (500..=599).contains(&code))
        || [
            "overloaded",
            "heavy usage",
            "temporarily unavailable",
            "temporary unavailability",
            "try again in a moment",
            "server is busy",
            "at capacity",
            "capacity constraints",
            "503 service unavailable",
            "502 bad gateway",
            "504 gateway timeout",
            // A provider mid-deploy ("We're deploying an update right now
            // ... Please try again shortly.", "code":"DEPLOYING").
            "deploying",
            "try again shortly",
            // The provider lost its own upstream mid-response ("The model
            // provider's stream was interrupted. Please retry.").
            "stream was interrupted",
            // Chinese-language gateways: "服务暂时不可用" ("service temporarily
            // unavailable ... please retry later").
            "服务暂时不可用",
        ]
        .iter()
        .any(|marker| lower.contains(marker))
}

#[cfg(test)]
mod tests;
