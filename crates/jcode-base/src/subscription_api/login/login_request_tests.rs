// Purpose: Compare borrowed account login requests with the original JSON representation.
// Invariants: Preserve escaping, Unicode and field names after source values leave scope.
// Outbound module/file tree:
// crates/jcode-base/src/subscription_api/login/login_request_tests.rs
// ├── crates/jcode-base/src/subscription_api.rs
// ├── crates/jcode-base/src/subscription_api/login.rs
// ├── external: reqwest [test]
// └── external: serde_json [test]
use super::*;

#[test]
fn login_payloads_match_exact_legacy_wire() {
    for value in [
        "",
        " \t\r\n",
        "example",
        "  雪😀\"\\\n\t\u{0000}  ",
        "\u{2003}雪\u{2003}",
    ] {
        let cases = [
            (
                serde_json::to_vec(&DeviceTokenRequest { device_code: value }).unwrap(),
                serde_json::json!({ "device_code": value }),
            ),
            (
                serde_json::to_vec(&EmailCodeStartRequest::new(value)).unwrap(),
                serde_json::json!({ "client_name": "jcode-cli", "email": value.trim() }),
            ),
            (
                serde_json::to_vec(&EmailCodeVerifyRequest::new(value, value)).unwrap(),
                serde_json::json!({ "login_token": value, "code": value.trim() }),
            ),
        ];
        for (actual, legacy) in cases {
            assert_eq!(actual, serde_json::to_vec(&legacy).unwrap());
        }
    }
    assert_eq!(
        serde_json::to_string(&EmailCodeVerifyRequest::new(" token ", " 123456 ")).unwrap(),
        r#"{"code":"123456","login_token":" token "}"#,
    );
}

#[test]
fn builders_own_login_bodies_after_borrowed_sources_end() {
    let client = reqwest::Client::new();
    for value in ["", " \t\r\n", "  雪😀\"\\\n\t\u{0000}  "] {
        let cases = {
            let source = value.to_owned();
            let device = DeviceTokenRequest {
                device_code: &source,
            };
            let start = EmailCodeStartRequest::new(&source);
            let verify = EmailCodeVerifyRequest::new(&source, &source);
            [
                (
                    "auth/token",
                    client
                        .post("http://localhost.invalid/v1/auth/token")
                        .json(&device),
                    serde_json::to_vec(&serde_json::json!({ "device_code": source })).unwrap(),
                ),
                (
                    "auth/email/start",
                    client
                        .post("http://localhost.invalid/v1/auth/email/start")
                        .json(&start),
                    serde_json::to_vec(
                        &serde_json::json!({ "client_name": "jcode-cli", "email": source.trim() }),
                    )
                    .unwrap(),
                ),
                (
                    "auth/email/verify",
                    client
                        .post("http://localhost.invalid/v1/auth/email/verify")
                        .json(&verify),
                    serde_json::to_vec(
                        &serde_json::json!({ "login_token": source, "code": source.trim() }),
                    )
                    .unwrap(),
                ),
            ]
        };
        for (path, builder, expected) in cases {
            let request = builder.timeout(DEVICE_REQUEST_TIMEOUT).build().unwrap();
            assert_eq!(request.method(), reqwest::Method::POST);
            assert_eq!(
                request.url().as_str(),
                format!("http://localhost.invalid/v1/{path}")
            );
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
}
