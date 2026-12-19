// Purpose: Check device authorization metadata and request ownership after construction.
// Invariants: Serialize optional plan choices consistently and retain the body after inputs drop.
// Outbound module/file tree:
// crates/jcode-base/src/subscription_api/login/device_authorization_request_tests.rs
// ├── crates/jcode-base/src/subscription_api.rs
// ├── crates/jcode-base/src/subscription_api/login.rs
// ├── crates/jcode-base/src/subscription_catalog.rs
// ├── external: reqwest [test]
// ├── external: serde_json [test]
// └── external: std [test]
use super::*;

#[test]
fn metadata_matches_exact_legacy_wire_for_every_tier() {
    for tier in std::iter::once(None).chain(JcodeTier::ALL.iter().copied().map(Some)) {
        let mut legacy = serde_json::json!({ "client_name": "jcode-cli" });
        if let Some(tier) = tier {
            legacy["requested_tier"] = serde_json::Value::String(tier.as_str().to_string());
        }
        let bytes = serde_json::to_vec(&DeviceAuthorizationRequest::new(tier)).unwrap();
        assert_eq!(bytes, serde_json::to_vec(&legacy).unwrap());
        let expected = match tier {
            Some(tier) => format!(
                r#"{{"client_name":"jcode-cli","requested_tier":"{}"}}"#,
                tier.as_str()
            ),
            None => r#"{"client_name":"jcode-cli"}"#.to_string(),
        };
        assert_eq!(bytes, expected.as_bytes());
    }
}

#[test]
fn builder_owns_serialized_metadata_after_source_scope_ends() {
    let client = reqwest::Client::new();
    for tier in std::iter::once(None).chain(JcodeTier::ALL.iter().copied().map(Some)) {
        let (builder, expected) = {
            let metadata = DeviceAuthorizationRequest::new(tier);
            let expected = serde_json::to_vec(&metadata).unwrap();
            let builder = client
                .post("http://localhost.invalid/v1/auth/device")
                .json(&metadata)
                .timeout(DEVICE_REQUEST_TIMEOUT);
            (builder, expected)
        };
        let request = builder.build().unwrap();
        assert_eq!(request.method(), reqwest::Method::POST);
        assert_eq!(request.url().path(), "/v1/auth/device");
        assert_eq!(
            request.headers()[reqwest::header::CONTENT_TYPE],
            "application/json"
        );
        assert!(
            !request
                .headers()
                .contains_key(reqwest::header::AUTHORIZATION)
        );
        assert_eq!(request.timeout(), Some(&DEVICE_REQUEST_TIMEOUT));
        assert_eq!(request.body().unwrap().as_bytes().unwrap(), expected);
    }
}
