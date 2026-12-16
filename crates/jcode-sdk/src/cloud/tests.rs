// Purpose: Exercise email and device sign-in, profile refresh, host polling and push lifecycle.
// Invariants: A loopback server supplies scripted responses and captures request fields without cloud credentials.
// Outbound module/file tree:
// crates/jcode-sdk/src/cloud/tests.rs
// ├── crates/jcode-sdk/src/cloud.rs
// ├── crates/jcode-sdk/src/cloud/types.rs
// ├── external: serde_json [test]
// └── external: std [test]
use super::*;

fn reply(v: serde_json::Value) -> ConnectReply {
    serde_json::from_value(v).unwrap()
}

#[test]
fn target_validation_rejects_injection() {
    let ok = reply(
        serde_json::json!({"ready":true,"address":"203.0.113.7","user":"ec2-user","host_keys":["ssh-ed25519 AAAAC3", "ssh-rsa AAAA"]}),
    );
    let t = CloudTarget::from_reply(&ok).unwrap();
    assert_eq!(t.port, 22);
    assert_eq!(t.host_keys, vec!["ssh-ed25519 AAAAC3".to_string()]);
    assert_eq!(t.known_hosts(), "203.0.113.7 ssh-ed25519 AAAAC3\n");
    for bad in [
        serde_json::json!({"address":"evil.example","user":"u","host_keys":["ssh-ed25519 AAAA"]}),
        serde_json::json!({"address":"203.0.113.7","user":"-l root","host_keys":["ssh-ed25519 AAAA"]}),
        serde_json::json!({"address":"203.0.113.7","user":"u","host_keys":["ssh-rsa AAAA"]}),
        serde_json::json!({"address":"203.0.113.7","user":"u","host_keys":["ssh-ed25519 A\n* x"]}),
        serde_json::json!({"address":"203.0.113.7","user":"u","port":0,"host_keys":["ssh-ed25519 AAAA"]}),
    ] {
        assert!(
            CloudTarget::from_reply(&reply(bad.clone())).is_err(),
            "accepted {bad}"
        );
    }
}

#[test]
fn known_hosts_brackets_non_default_ports() {
    let t = CloudTarget::from_reply(&reply(serde_json::json!({"address":"::1","port":2222,"user":"u","host_keys":["ssh-ed25519 AAAA"]}))).unwrap();
    assert_eq!(t.known_hosts(), "[::1]:2222 ssh-ed25519 AAAA\n");
}

#[test]
fn errors_explain_sign_in_and_subscription() {
    assert_eq!(describe(401, "", "").kind, ErrorKind::CloudAuth);
    assert_eq!(
        describe(402, "cloud_not_entitled", "").kind,
        ErrorKind::CloudNotEntitled
    );
    assert_eq!(describe(500, "", "").message, "Request failed (HTTP 500)");
}

/// Minimal one-shot HTTP server for flow tests.
pub(super) fn serve(
    replies: Vec<(u16, &'static str)>,
) -> (String, std::sync::mpsc::Receiver<String>) {
    use std::io::{Read, Write};
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        for (status, body) in replies {
            let (mut s, _) = listener.accept().unwrap();
            let mut buf = Vec::new();
            let mut chunk = [0u8; 4096];
            loop {
                let n = s.read(&mut chunk).unwrap();
                buf.extend_from_slice(&chunk[..n]);
                let text = String::from_utf8_lossy(&buf).to_string();
                if let Some(end) = text.find("\r\n\r\n") {
                    let len = text[..end]
                        .lines()
                        .find_map(|l| {
                            l.to_ascii_lowercase()
                                .strip_prefix("content-length:")
                                .map(|v| v.trim().parse::<usize>().unwrap())
                        })
                        .unwrap_or(0);
                    let body = &text[end + 4..];
                    let chunked = text[..end]
                        .to_ascii_lowercase()
                        .contains("transfer-encoding: chunked");
                    if (chunked && body.ends_with("0\r\n\r\n"))
                        || (!chunked && buf.len() >= end + 4 + len)
                    {
                        tx.send(text).unwrap();
                        break;
                    }
                }
            }
            write!(s, "HTTP/1.1 {status} X\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).unwrap();
        }
    });
    (base, rx)
}

#[test]
fn email_login_sends_client_name_and_returns_account() {
    let (base, seen) = serve(vec![
        (200, r#"{"login_token":"lt"}"#),
        (
            200,
            r#"{"api_key":"k","email":"a@b","given_name":"Ada","name":"Ada Lovelace"}"#,
        ),
    ]);
    let cloud = CloudClient::new("jcode-test").with_api_base(base.clone());
    assert_eq!(cloud.start_email_login("a@b").unwrap(), "lt");
    let first = seen.recv().unwrap();
    assert!(first.starts_with("POST /auth/email/start"));
    let body: serde_json::Value =
        serde_json::from_str(first.split("\r\n\r\n").nth(1).unwrap()).unwrap();
    assert_eq!(body["client_name"], "jcode-test", "{first}");
    let account = cloud.verify_email_login("lt", "123456").unwrap();
    assert_eq!(
        account,
        Account {
            api_key: "k".into(),
            email: Some("a@b".into()),
            given_name: Some("Ada".into()),
            name: Some("Ada Lovelace".into()),
            api_base: base
        }
    );
}

#[test]
fn device_poll_handles_pending_slow_down_and_success() {
    let (base, _seen) = serve(vec![
        (400, r#"{"error":{"code":"authorization_pending"}}"#),
        (400, r#"{"error":{"code":"slow_down","interval":9}}"#),
        (200, r#"{"api_key":"k"}"#),
    ]);
    let cloud = CloudClient::new("t").with_api_base(base);
    let mut login = DeviceLogin {
        device_code: "d".into(),
        verification_uri_complete: "u".into(),
        interval: 5,
        expires_in: 0,
    };
    assert!(cloud.poll_device_login(&mut login).unwrap().is_none());
    assert!(cloud.poll_device_login(&mut login).unwrap().is_none());
    assert_eq!(login.interval, 9);
    assert_eq!(
        cloud
            .poll_device_login(&mut login)
            .unwrap()
            .unwrap()
            .api_key,
        "k"
    );
}

#[test]
fn account_legacy_persistence_and_profile_roundtrip() {
    let legacy: Account = serde_json::from_str(r#"{"api_key":"legacy","email":"a@b"}"#).unwrap();
    assert_eq!(legacy.api_base, DEFAULT_API_BASE);
    assert_eq!(legacy.given_name, None);
    assert_eq!(legacy.name, None);
    let account = Account {
        given_name: Some("Ada".into()),
        name: Some("Ada Lovelace".into()),
        ..legacy
    };
    let encoded = serde_json::to_value(&account).unwrap();
    assert_eq!(encoded["given_name"], "Ada");
    assert_eq!(encoded["name"], "Ada Lovelace");
    assert_eq!(serde_json::from_value::<Account>(encoded).unwrap(), account);
}

#[test]
fn device_login_propagates_profile_names() {
    let (base, _seen) = serve(vec![(
        200,
        r#"{"api_key":"k","given_name":"Ada","name":"Ada Lovelace"}"#,
    )]);
    let mut login = DeviceLogin {
        device_code: "d".into(),
        verification_uri_complete: "u".into(),
        interval: 5,
        expires_in: 0,
    };
    let account = CloudClient::new("t")
        .with_api_base(base)
        .poll_device_login(&mut login)
        .unwrap()
        .unwrap();
    assert_eq!(account.given_name.as_deref(), Some("Ada"));
    assert_eq!(account.name.as_deref(), Some("Ada Lovelace"));
}

#[test]
fn refresh_profile_uses_account_endpoint_and_preserves_legacy_names() {
    let (base, seen) = serve(vec![
        (
            200,
            r#"{"valid":true,"given_name":"Ada","name":"Ada Lovelace"}"#,
        ),
        (200, r#"{"valid":true}"#),
        (200, r#"{"valid":true,"given_name":null,"name":null}"#),
        (200, r#"{"given_name":"Augusta"}"#),
    ]);
    let original: Account = serde_json::from_value(serde_json::json!({
        "api_key": "secret", "email": "a@b", "api_base": format!("{base}/")
    }))
    .unwrap();
    let cloud = CloudClient::new("t").with_api_base("http://127.0.0.1:1");
    let refreshed = cloud.refresh_account_profile(&original).unwrap();
    assert_eq!(refreshed.given_name.as_deref(), Some("Ada"));
    assert_eq!(refreshed.name.as_deref(), Some("Ada Lovelace"));
    assert_eq!(refreshed.api_key, original.api_key);
    assert_eq!(refreshed.email, original.email);
    assert_eq!(refreshed.api_base, original.api_base);
    assert_eq!(original.given_name, None);
    assert_eq!(
        cloud.refresh_account_profile(&refreshed).unwrap(),
        refreshed
    );
    assert_eq!(
        cloud.refresh_account_profile(&refreshed).unwrap(),
        refreshed
    );
    let partial = cloud.refresh_account_profile(&refreshed).unwrap();
    assert_eq!(partial.given_name.as_deref(), Some("Augusta"));
    assert_eq!(partial.name, refreshed.name);
    for request in seen.iter().take(4) {
        assert!(request.starts_with("GET /auth/verify HTTP/1.1"));
        assert!(
            request
                .to_ascii_lowercase()
                .contains("authorization: bearer secret")
        );
    }
}

#[test]
fn refresh_profile_rejects_auth_errors_and_malformed_profiles() {
    let (base, _seen) = serve(vec![
        (401, r#"{"error":{"code":"unauthorized"}}"#),
        (200, r#"{"given_name":123}"#),
        (200, "not json"),
    ]);
    let account: Account =
        serde_json::from_value(serde_json::json!({"api_key":"k","api_base":base})).unwrap();
    let cloud = CloudClient::new("t");
    assert_eq!(
        cloud.refresh_account_profile(&account).unwrap_err().kind,
        ErrorKind::CloudAuth
    );
    assert_eq!(
        cloud.refresh_account_profile(&account).unwrap_err().kind,
        ErrorKind::UnexpectedReply
    );
    assert_eq!(
        cloud.refresh_account_profile(&account).unwrap_err().kind,
        ErrorKind::UnexpectedReply
    );
}

#[test]
fn host_connect_polls_until_ready_with_bearer_auth() {
    let (base, seen) = serve(vec![
        (200, r#"{"state":"provisioning","ready":false}"#),
        (
            200,
            r#"{"state":"running","ready":true,"address":"203.0.113.7","user":"u","host_keys":["ssh-ed25519 AAAA"]}"#,
        ),
    ]);
    let mut cloud = CloudClient::new("t");
    cloud.poll_interval = Duration::from_millis(10);
    let account = Account {
        api_key: "secret".into(),
        email: None,
        given_name: None,
        name: None,
        api_base: base,
    };
    let progress = std::sync::Mutex::new(Vec::new());
    let target = cloud
        .wait_for_host(
            &account,
            "ssh-ed25519 KEY",
            &|m| progress.lock().unwrap().push(m.to_string()),
            &|| false,
        )
        .unwrap();
    assert_eq!(target.user, "u");
    assert_eq!(
        progress.into_inner().unwrap(),
        vec!["Jcode Cloud machine is provisioning…"]
    );
    let req = seen.recv().unwrap().to_ascii_lowercase();
    assert!(req.contains("authorization: bearer secret"));
}

#[test]
fn push_device_lifecycle_and_send() {
    let (base, seen) = serve(vec![
        (200, r#"{"ok":true}"#),
        (200, r#"{"sent":1,"devices":1}"#),
        (200, r#"{"ok":true}"#),
        (
            401,
            r#"{"error":{"code":"unauthorized","message":"revoked"}}"#,
        ),
    ]);
    let cloud = CloudClient::new("t");
    let account = Account {
        api_key: "k".into(),
        email: None,
        given_name: None,
        name: None,
        api_base: base,
    };
    let device = PushDevice {
        token: push_token_hex(&[0xab, 0x01]),
        environment: PushEnvironment::Production,
        bundle_id: "sh.jcode.mobile.rust".into(),
        device_name: Some("iPhone".into()),
    };
    cloud.register_push_device(&account, &device).unwrap();
    let req = seen.recv().unwrap();
    assert!(req.starts_with("POST /push/devices"));
    assert!(req.contains(r#""token":"ab01""#));
    assert!(req.contains(r#""environment":"production""#));

    let receipt = cloud
        .send_push(
            &account,
            &PushNotification {
                kind: PushKind::TurnDone,
                session_id: "s1".into(),
                session_title: None,
                body: "done".into(),
                turn_id: Some(3),
            },
        )
        .unwrap();
    assert_eq!(
        receipt,
        PushReceipt {
            sent: 1,
            devices: 1
        }
    );
    assert!(seen.recv().unwrap().contains(r#""kind":"turn_done""#));

    cloud.unregister_push_device(&account, "ab01").unwrap();
    assert!(seen.recv().unwrap().starts_with("DELETE /push/devices"));

    assert!(cloud.reset_push_badge(&account).is_err());
}

#[test]
fn unauthorized_host_connect_is_cloud_auth() {
    let (base, _seen) = serve(vec![(
        401,
        r#"{"error":{"code":"unauthorized","message":"x"}}"#,
    )]);
    let account = Account {
        api_key: "k".into(),
        email: None,
        given_name: None,
        name: None,
        api_base: base,
    };
    let err = CloudClient::new("t")
        .request_host_connect(&account, "k")
        .unwrap_err();
    assert_eq!(err.kind, ErrorKind::CloudAuth);
}
