// Purpose: Build scripted proxy and inference responses for tenant provider tests.
// Invariants: Validate requested slots and credentials before releasing each scripted response.
// Outbound module/file tree:
// crates/jcode-app-core/src/serverless_runtime_tests.rs
// ├── crates/jcode-app-core/src/serverless_runtime.rs
// ├── crates/jcode-app-core/src/serverless_runtime/byok.rs
// ├── crates/jcode-app-core/src/serverless_runtime/hosted_search_tests.rs
// ├── crates/jcode-app-core/src/serverless_runtime/identity_tests.rs
// ├── crates/jcode-app-core/src/serverless_runtime/routing.rs
// ├── crates/jcode-app-core/src/serverless_runtime_part_01_tests.rs
// ├── crates/jcode-app-core/src/serverless_runtime_part_02_tests.rs
// ├── crates/jcode-base/src/auth/test_sandbox.rs
// ├── crates/jcode-base/src/env.rs
// ├── crates/jcode-base/src/message.rs
// ├── crates/jcode-base/src/provider/external.rs
// ├── crates/jcode-base/src/provider/mod.rs
// ├── crates/jcode-base/src/subscription_catalog.rs
// ├── crates/jcode-provider-anthropic-runtime/src/lib.rs
// ├── crates/jcode-provider-core/src/retry_after.rs
// ├── crates/jcode-provider-openai-runtime/src/lib.rs
// ├── crates/jcode-serverless/src/lib.rs
// ├── external: anyhow [test]
// ├── external: async_trait [test]
// ├── external: futures [test]
// ├── external: reqwest [test]
// ├── external: serde_json [test]
// ├── external: std [test]
// ├── external: tempfile [test]
// └── external: tokio [test]
use super::*;
use crate::message::{Message, StreamEvent, ToolDefinition};
use crate::provider::EventStream;
use async_trait::async_trait;
use futures::stream;
use jcode_serverless::SecretString;
use std::sync::atomic::{AtomicUsize, Ordering};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;

const PRIMARY_SECRET: &str = "sk-primary-regression-secret";
pub(super) const ALTERNATE_SECRET: &str = "sk-alternate-regression-secret";
const TEST_GRANT: &str = "tenant-grant-regression-secret";

#[tokio::test]
async fn verified_account_allowance_syncs_upgrade_and_removes_stale_override() {
    let _sandbox = crate::auth::test_sandbox::AuthTestSandbox::new().unwrap();
    let root = tempfile::tempdir().unwrap();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    crate::env::set_var(
        crate::subscription_catalog::JCODE_API_BASE_ENV,
        format!("http://{}/v1", listener.local_addr().unwrap()),
    );
    let server = tokio::spawn(async move {
        for allowance in [Some(360000_u64), None] {
            let (mut socket, _) = listener.accept().await.unwrap();
            let mut request = [0u8; 8192];
            let n = socket.read(&mut request).await.unwrap();
            assert!(
                std::str::from_utf8(&request[..n])
                    .unwrap()
                    .starts_with("GET /v1/me ")
            );
            let mut body = serde_json::json!({
                "account_id": "account-test", "email": "test@example.com",
                "tier": "none", "status": "active"
            });
            if let Some(seconds) = allowance {
                body["tier"] = "plus".into();
                body["serverless"] = serde_json::json!({"limit_seconds": seconds});
            }
            let body = body.to_string();
            socket.write_all(format!("HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).as_bytes()).await.unwrap();
        }
    });
    let verifier = account_verifier_with_storage(Some(root.path().to_owned()));
    let tenant = verifier("account-test-token".into()).await.unwrap();
    let store = jcode_serverless::TenantStore::for_tenant(root.path(), tenant).unwrap();
    let path = store
        .root()
        .join("serverless-usage/verified_allowance.json");
    let allowance: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    assert_eq!(allowance["limit_seconds"], 360000);
    assert_eq!(allowance["plan"], "plus");
    assert_eq!(allowance["active"], true);
    verifier("account-test-token".into()).await.unwrap();
    let updated: serde_json::Value = serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap();
    assert_eq!(
        updated,
        serde_json::json!({"limit_seconds":null,"active":true,"plan":"none","account_created_at_unix_s":null})
    );
    server.await.unwrap();
}

#[test]
fn byok_cooldown_matches_local_default_and_preserves_precise_retry_hint() {
    assert_eq!(
        byok_failure_cooldown(&anyhow::anyhow!("429 quota exhausted")),
        std::time::Duration::from_secs(300)
    );
    let error = jcode_provider_core::retry_after::error_with_retry_after(
        "429 rate limited".to_string(),
        jcode_provider_core::retry_after::retry_after_body(r#"{"retry_after_seconds":7}"#),
    );
    let delay = byok_failure_cooldown(&error);
    assert!(delay <= std::time::Duration::from_secs(7));
    assert!(delay > std::time::Duration::from_secs(6));
}

#[test]
fn unsupported_provider_never_uses_anthropic_transport() {
    assert!(require_supported_byok_provider("anthropic").is_ok());
    assert!(require_supported_byok_provider("openai").is_ok());
    for provider in ["gemini", "openrouter", "anthropic#2", ""] {
        assert!(require_supported_byok_provider(provider).is_err());
    }
}

async fn byok_mock(
    steps: Vec<(&'static str, u16, String)>,
) -> (ByokTenantProvider, tokio::task::JoinHandle<()>) {
    native_mock("anthropic", steps, None).await
}

// One listener serves both protocols. Every expected request is checked in
// order, and an unexpected request receives no response, failing the bounded
// client timeout rather than accidentally reaching an external service.
async fn native_mock(
    provider: &str,
    steps: Vec<(&'static str, u16, String)>,
    mut after_first_event: Option<tokio::sync::oneshot::Receiver<()>>,
) -> (ByokTenantProvider, tokio::task::JoinHandle<()>) {
    crate::provider::external::register_tenant_native_factory(
        crate::provider::external::ANTHROPIC_RUNTIME,
        |spec| {
            Ok(Arc::new(
                jcode_provider_anthropic_runtime::AnthropicProvider::new_tenant(spec)?,
            ))
        },
    );
    crate::provider::external::register_tenant_native_factory(
        crate::provider::external::OPENAI_RUNTIME,
        |spec| {
            Ok(Arc::new(
                jcode_provider_openai_runtime::TenantOpenAIProvider::new(spec)?,
            ))
        },
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let endpoint = format!("http://{}", listener.local_addr().unwrap());
    let task = tokio::spawn(async move {
        for (expected, status, body) in steps {
            let (expected, expected_effort) = expected
                .split_once("|effort|")
                .map_or((expected, None), |(header, effort)| (header, Some(effort)));
            let (expected, expected_slot) = expected
                .split_once("|slot|")
                .map_or((expected, None), |(header, slot)| (header, Some(slot)));
            let (expected, rejected_secret) = expected
                .split_once("|rejected|")
                .map_or((expected, None), |(header, secret)| (header, Some(secret)));
            let (expected, expected_model) = expected
                .split_once("|model|")
                .map_or((expected, None), |(header, model)| (header, Some(model)));
            let (mut socket, _) =
                tokio::time::timeout(std::time::Duration::from_secs(120), listener.accept())
                    .await
                    .expect("expected tenant-native request")
                    .unwrap();
            let mut request = Vec::new();
            loop {
                let mut chunk = [0u8; 4096];
                let n = socket.read(&mut chunk).await.unwrap();
                assert_ne!(n, 0, "request ended before its body");
                request.extend_from_slice(&chunk[..n]);
                if let Some(end) = request.windows(4).position(|w| w == b"\r\n\r\n") {
                    let headers = String::from_utf8_lossy(&request[..end]).to_lowercase();
                    let length = headers
                        .lines()
                        .find_map(|line| {
                            line.strip_prefix("content-length: ")
                                .map(|n| n.parse::<usize>().unwrap())
                        })
                        .unwrap_or(0);
                    if request.len() >= end + 4 + length {
                        assert!(
                            headers.contains(expected),
                            "unexpected request route or credential"
                        );
                        if let Some(expected_model) = expected_model {
                            let body: serde_json::Value =
                                serde_json::from_slice(&request[end + 4..end + 4 + length])
                                    .unwrap();
                            assert_eq!(body["model"].as_str(), Some(expected_model));
                        }
                        if let Some(expected_effort) = expected_effort {
                            let body: serde_json::Value =
                                serde_json::from_slice(&request[end + 4..end + 4 + length])
                                    .unwrap();
                            if expected_effort == "persistent-clock-history" {
                                live_routes_tests::assert_persistent_clock_history(&body);
                            } else if expected_effort == "persistent" {
                                assert_eq!(
                                    body["reasoning"],
                                    serde_json::json!({"experimental":{"persistent":{"deadline":"24h"}}})
                                );
                                assert!(
                                    body["tools"]
                                        .as_array()
                                        .unwrap()
                                        .iter()
                                        .any(|tool| tool["type"] == "clock")
                                );
                            } else {
                                assert!(
                                    body["tools"]
                                        .as_array()
                                        .unwrap()
                                        .iter()
                                        .all(|tool| tool["type"] != "clock")
                                );
                                assert!(body["reasoning"].get("experimental").is_none());
                                assert_eq!(
                                    body["reasoning"]["effort"].as_str(),
                                    Some(expected_effort)
                                );
                            }
                        }
                        if let Some(rejected_secret) = rejected_secret {
                            let body: serde_json::Value =
                                serde_json::from_slice(&request[end + 4..end + 4 + length])
                                    .unwrap();
                            assert_eq!(body["rejected_secret"], rejected_secret);
                        }
                        if let Some(expected_slot) = expected_slot {
                            assert!(
                                headers.contains(&format!("x-jcode-provider: {expected_slot}\r\n"))
                            );
                        }
                        if headers.starts_with("get ")
                            || headers.starts_with("post /v1/vault/credential/refresh ")
                        {
                            assert!(headers.contains(TEST_GRANT));
                        } else {
                            assert!(
                                headers.starts_with("post /v1/messages ")
                                    || headers.starts_with("post /v1/responses ")
                            );
                            assert!(!headers.contains(TEST_GRANT));
                        }
                        break;
                    }
                }
            }
            let is_native_success = (200..300).contains(&status)
                && !expected.starts_with("get ")
                && !expected.starts_with("post /v1/vault/")
                && !expected.starts_with("x-jcode-provider:");
            let body = if is_native_success
                && !body.starts_with("event:")
                && !body.starts_with("data:")
            {
                let response: serde_json::Value = serde_json::from_str(&body).unwrap();
                let mut sse = String::new();
                for item in response["content"].as_array().into_iter().flatten() {
                    if let Some(text) = item["text"].as_str() {
                        sse.push_str(&format!(
                            "event: content_block_delta\ndata: {}\n\n",
                            serde_json::json!({"index":0,"delta":{"type":"text_delta","text":text}})
                        ));
                    }
                }
                sse.push_str(&format!("event: message_delta\ndata: {}\n\nevent: message_stop\ndata: {{}}\n\n", serde_json::json!({"delta":{"stop_reason":response["stop_reason"].as_str().unwrap_or("end_turn")}})));
                sse
            } else {
                body
            };
            let content_type = if is_native_success {
                "text/event-stream"
            } else {
                "application/json"
            };
            let headers = format!(
                "HTTP/1.1 {status} Mock\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                body.len()
            );
            if is_native_success && let Some(gate) = after_first_event.take() {
                let (first, rest) = body.split_once("\n\n").unwrap();
                socket
                    .write_all(format!("{headers}{first}\n\n").as_bytes())
                    .await
                    .unwrap();
                gate.await.unwrap();
                socket.write_all(rest.as_bytes()).await.unwrap();
            } else {
                socket
                    .write_all(format!("{headers}{body}").as_bytes())
                    .await
                    .unwrap();
            }
        }
    });
    let path = if provider == "openai" {
        "responses"
    } else {
        "messages"
    };
    (
        ByokTenantProvider {
            proxy_endpoint: endpoint.clone(),
            grant: TEST_GRANT.to_string(),
            provider_name: provider.to_string(),
            client: reqwest::Client::builder()
                .no_proxy()
                // It only ends a hung test: 48 copies at once passed 3 s.
                .timeout(std::time::Duration::from_secs(120))
                .build()
                .unwrap(),
            native_endpoint: Some(format!("{endpoint}/v1/{path}")),
            routing_state: Arc::new(std::sync::Mutex::new(routing::RoutingState::default())),
            vault_sync: Default::default(),
            vault_routes: Default::default(),
            exact_route: std::sync::Mutex::new(None),
            served_account: Arc::default(),
            reasoning_effort: std::sync::RwLock::new(None),
            allow_account_failover: std::sync::atomic::AtomicBool::new(false),
            retry_recoverable_rate_limits: std::sync::atomic::AtomicBool::new(false),
        },
        task,
    )
}

pub(super) fn credential(secret: &str) -> String {
    serde_json::json!({"secret": secret, "routing_revision": 1}).to_string()
}

#[tokio::test]
async fn byok_vault_snapshot_preserves_oauth_type_and_account_id() {
    let (provider, server) = byok_mock(vec![(
        "x-jcode-provider: openai#2\r\n",
        200,
        serde_json::json!({
            "secret": "tenant-oauth-snapshot", "routing_revision": 1,
            "expires_at_unix_ms": 9999999999999_i64, "account_id": "tenant-oauth-account",
        })
        .to_string(),
    )])
    .await;
    let snapshot = provider
        .fetch_secret_slot("openai#2", Some(1))
        .await
        .unwrap();
    assert!(snapshot.oauth);
    assert_eq!(snapshot.account_id.as_deref(), Some("tenant-oauth-account"));
    assert_eq!(snapshot.secret, "tenant-oauth-snapshot");
    server.await.unwrap();
}

pub(super) async fn openai_mock(
    steps: Vec<(&'static str, u16, String)>,
) -> (ByokTenantProvider, tokio::task::JoinHandle<()>) {
    native_mock("openai", steps, None).await
}

pub(super) fn openai_routing_response() -> String {
    let mut response: serde_json::Value = serde_json::from_str(&routing_response()).unwrap();
    for (index, route) in response["routing"]["routes"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .enumerate()
    {
        route["provider"] = "openai".into();
        route["slot"] = if index == 0 { "openai" } else { "openai#2" }.into();
        route["account_key"] = if index == 0 { "openai:a" } else { "openai:b" }.into();
    }
    response.to_string()
}

pub(super) fn responses_sse(text: &str) -> String {
    format!(
        "data: {}\n\ndata: {}\n\n",
        serde_json::json!({"type":"response.output_text.delta","delta":text}),
        serde_json::json!({"type":"response.completed","response":{"id":"response-test","usage":{"input_tokens":3,"output_tokens":2}}}),
    )
}

#[path = "serverless_runtime/hosted_search_tests.rs"]
mod hosted_search;
#[path = "serverless_runtime/identity_tests.rs"]
mod identity;

include!("serverless_runtime_part_01_tests.rs");

include!("serverless_runtime_part_02_tests.rs");
