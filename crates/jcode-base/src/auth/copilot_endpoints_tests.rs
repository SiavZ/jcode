// Purpose: Compare public, cloud and server URL derivation and reject malformed host configuration.
// Invariants: Derive endpoints without network access and disallow path, port and credential overrides.
// Outbound module/file tree:
// crates/jcode-base/src/auth/copilot_endpoints_tests.rs
// └── crates/jcode-base/src/auth/copilot_endpoints.rs
//! Purpose: Tests for Copilot endpoint derivation and hostname validation.
//! Invariants: Pure value tests; no I/O.

use super::*;

#[test]
fn public_host_preserves_the_existing_endpoints() {
    let public = CopilotEndpoints::from_enterprise_url(None).unwrap();
    assert_eq!(public.token_url, COPILOT_TOKEN_URL);
    assert_eq!(public.api_base, COPILOT_API_BASE);
    for alias in ["github.com", "https://GITHUB.COM/", "github.com."] {
        assert_eq!(
            CopilotEndpoints::from_enterprise_url(Some(alias)).unwrap(),
            public
        );
    }
}

#[test]
fn cloud_and_server_hosts_use_their_own_rest_api_origins() {
    let cloud = CopilotEndpoints::from_enterprise_url(Some("https://EXAMPLE.ghe.com/")).unwrap();
    assert_eq!(cloud.host, "example.ghe.com");
    assert_eq!(cloud.github_api_base, "https://api.example.ghe.com");
    assert_eq!(
        cloud.token_url,
        "https://api.example.ghe.com/copilot_internal/v2/token"
    );
    assert_eq!(cloud.api_base, "https://copilot-api.example.ghe.com");
    assert_eq!(
        cloud.device_code_url,
        "https://example.ghe.com/login/device/code"
    );
    let server = CopilotEndpoints::from_enterprise_url(Some("github.example.test")).unwrap();
    assert_eq!(server.github_api_base, "https://github.example.test/api/v3");
}

#[test]
fn malformed_or_unsafe_endpoint_configuration_fails_closed() {
    for host in [
        "",
        "...",
        "example..test",
        "-bad.example",
        "bad-.example",
        "https://example.ghe.com/path",
        "http://example.ghe.com",
        "user@example.ghe.com",
        "example.ghe.com:443",
        "example.ghe.com?x=1",
        "example.ghe.com#x",
        "example.ghe.com\n",
        "127.0.0.1",
        "[::1]",
    ] {
        assert!(
            CopilotEndpoints::from_enterprise_url(Some(host)).is_err(),
            "{host:?}"
        );
    }
}
