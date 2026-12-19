// Purpose: Distinguish pre-header HTTP/2 failures and compression rejection from ordinary HTTP errors.
// Invariants: Restrict retry to the supported transport and compression failure shapes.
// Outbound module/file tree:
// crates/jcode-provider-anthropic-runtime/src/transport_retry_tests.rs
// ├── crates/jcode-provider-anthropic-runtime/src/lib_stream_retries.rs
// ├── crates/jcode-provider-anthropic-runtime/src/transport.rs
// └── external: anyhow [test]
//! Purpose: Regress the narrow pre-header HTTP/2 retry and compression fallback.
use super::*;

#[test]
fn http1_fallback_promotes_only_automatic_compression() {
    use CompressionMode::*;
    for (configured, normal, fallback) in [
        (Off, Off, Off),
        (Auto, Auto, Always),
        (Always, Always, Always),
    ] {
        assert_eq!(attempt_compression(configured, false), normal);
        assert_eq!(attempt_compression(configured, true), fallback);
    }
}

#[test]
fn http1_retry_requires_pre_header_send_and_h2_keepalive_timeout() {
    let h2_fault =
        "client error (SendRequest): http2 error: keep-alive timed out: operation timed out";
    assert!(needs_http1_retry(
        &anyhow::anyhow!(h2_fault).context(AnthropicSendFailure)
    ));
    // A body read or server-supplied error with identical text is not a send failure.
    assert!(!needs_http1_retry(&anyhow::anyhow!(h2_fault)));
    for other in [
        "connection reset",
        "http2 error: GOAWAY",
        "Initial response timeout",
        "keep-alive timed out",
    ] {
        assert!(!needs_http1_retry(
            &anyhow::anyhow!(other).context(AnthropicSendFailure)
        ));
    }
}
