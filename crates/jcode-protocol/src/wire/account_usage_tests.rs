// Purpose: Round-trip account usage requests, extra quota windows, banked resets and recovery cursors.
// Invariants: Keep usage reads lightweight and accept legacy responses without recovery or CLI account lists.
// Outbound module/file tree:
// crates/jcode-protocol/src/wire/account_usage_tests.rs
// ├── crates/jcode-protocol/src/transport.rs
// ├── crates/jcode-protocol/src/wire.rs
// ├── crates/jcode-protocol/src/wire/events.rs
// └── external: serde_json [test]
use super::*;

#[test]
fn account_usage_roundtrips_as_lightweight_control() {
    let request = Request::AccountUsage {
        id: 71,
        recovery: false,
    };
    assert!(request.is_lightweight_control_request());
    assert_eq!(request.id(), 71);
    let decoded: Request = serde_json::from_str(&serde_json::to_string(&request).unwrap()).unwrap();
    assert!(matches!(decoded, Request::AccountUsage { id: 71, .. }));
    let legacy: Request = serde_json::from_value(serde_json::json!({
        "type": "account_usage", "id": 71
    }))
    .unwrap();
    assert!(matches!(
        legacy,
        Request::AccountUsage {
            recovery: false,
            ..
        }
    ));
    let snapshot = AccountUsageSnapshot {
        additional_windows: vec![AccountUsageWindow {
            label: "Future model / month".into(),
            usage_ratio: 0.61,
            resets_at: Some("2099-01-01T00:00:00Z".into()),
        }],
        label: "remote-account".into(),
        email: None,
        exhausted: false,
        primary_label: Some("5h".into()),
        five_hour_ratio: Some(0.35),
        secondary_label: Some("7d".into()),
        five_hour_resets_at: Some("2099-01-01T01:00:00Z".into()),
        seven_day_resets_at: Some("2099-01-04T02:00:00Z".into()),
        seven_day_ratio: Some(0.8),
        resets_at: Some("2099-01-01T01:00:00Z".into()),
        error: None,
        banked_resets: None,
        banked_expires_at: None,
        banked_next_at: None,
    };
    let event = ServerEvent::AccountUsage {
        id: 71,
        anthropic: vec![snapshot.clone()],
        openai: Vec::new(),
        recoveries: vec![AccountUsageRecovery {
            provider: "openai".into(),
            account_label: "remote-account".into(),
            checked_at_unix_ms: 0,
            cursor: Some(UsageRecoveryCursor {
                daemon: "test-daemon".into(),
                sequence: 17,
            }),
        }],
        cli_accounts: Vec::new(),
    };
    let decoded: ServerEvent =
        serde_json::from_str(&serde_json::to_string(&event).unwrap()).unwrap();
    let ServerEvent::AccountUsage {
        id,
        anthropic,
        openai,
        recoveries,
        ..
    } = decoded
    else {
        panic!("wrong response")
    };
    assert_eq!(id, 71);
    assert_eq!(anthropic, vec![snapshot.clone()]);
    assert!(openai.is_empty());
    assert_eq!(recoveries[0].checked_at_unix_ms, 0);
    assert_eq!(recoveries[0].cursor.as_ref().unwrap().sequence, 17);
    let legacy: ServerEvent = serde_json::from_value(serde_json::json!({
        "type": "account_usage", "id": 71, "anthropic": [], "openai": []
    }))
    .unwrap();
    // No CLI report yet: the field stays off the wire for older clients.
    assert!(
        !serde_json::to_string(&legacy)
            .unwrap()
            .contains("cli_accounts")
    );
    assert!(
        matches!(legacy, ServerEvent::AccountUsage { recoveries, cli_accounts, .. }
        if recoveries.is_empty() && cli_accounts.is_empty())
    );
    let mut legacy = serde_json::to_value(&snapshot).unwrap();
    legacy.as_object_mut().unwrap().remove("additional_windows");
    let legacy: AccountUsageSnapshot = serde_json::from_value(legacy).unwrap();
    assert!(legacy.additional_windows.is_empty());
}
