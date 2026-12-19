// Purpose: Exercise status classification, consent envelopes and bounded error redaction.
// Invariants: Keep route metadata intact while rejecting leaked secrets and spurious rate-limit matches.
// Outbound module/file tree:
// crates/jcode-serverless/src/gateway/turns/client_error_body_tests.rs
// ├── crates/jcode-provider-core/src/lib.rs
// ├── crates/jcode-serverless/src/gateway/turns/errors.rs
// └── external: anyhow [test]
use super::{client_error_body, upstream_failure_status};

#[test]
fn structured_consent_preserves_route_while_sanitizing_reason() {
    let mut prompt = jcode_provider_core::ProviderFailoverPrompt {
        from_provider: "claude".into(),
        from_label: "Claude (work account)".into(),
        to_provider: "openai".into(),
        to_label: "OpenAI (personal account)".into(),
        target_route: Some("openai-oauth@personal:gpt-future".into()),
        reason: format!(
            "upstream key sk-secret token=private {}",
            "usage window exhausted ".repeat(50)
        ),
        estimated_input_chars: 32000,
        estimated_input_tokens: 8000,
    };
    let body = client_error_body(&prompt.to_error_message());
    assert!(!body.contains("sk-secret"));
    assert!(!body.contains("token=private"));
    let recovered = jcode_provider_core::parse_failover_prompt_message(&body).unwrap();
    assert!(recovered.reason.len() <= 603);
    assert!(recovered.reason.contains("[redacted]"));
    prompt.reason = recovered.reason.clone();
    assert_eq!(
        jcode_provider_core::parse_failover_prompt_message(&body),
        Some(prompt)
    );
}

#[test]
fn upstream_rate_limits_map_to_429() {
    let err = anyhow::anyhow!(
        "Anthropic BYOK error (429 Too Many Requests): This request would exceed your account's rate limit"
    );
    assert_eq!(upstream_failure_status(&err), "429 Too Many Requests");
    for (reason, status) in [
        (
            "selected serverless account has exhausted its usage quota",
            "429 Too Many Requests",
        ),
        (
            "selected serverless account is not in the uploaded vault",
            "409 Conflict",
        ),
        (
            "selected serverless account is cooling down",
            "409 Conflict",
        ),
    ] {
        assert_eq!(upstream_failure_status(&anyhow::anyhow!(reason)), status);
    }
    let err = anyhow::anyhow!("connection reset by peer at 14290ms");
    assert_eq!(upstream_failure_status(&err), "502 Bad Gateway");
}

#[test]
fn includes_cause_and_redacts_secrets() {
    let body = client_error_body("upstream 429 rate limited key sk-abc123 Bearer xyz");
    assert!(body.contains("429 rate limited"));
    assert!(!body.contains("sk-abc123"));
    assert!(!body.contains("Bearer"));
}

#[test]
fn truncates_long_detail() {
    let body = client_error_body(&"é".repeat(2000));
    assert!(body.len() < 700);
}
