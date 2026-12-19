// Purpose: Verify remote quoting, named account placement, status parsing and import reply validation.
// Invariants: Keep payloads out of command arguments and reject mismatched success replies and untrusted error text.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/auth_remote/command/tests.rs
// ├── crates/jcode-base/src/auth/status_types.rs
// ├── crates/jcode-base/src/provider_catalog.rs
// ├── crates/jcode-tui/src/tui/app/auth_remote/command.rs
// ├── crates/jcode-tui/src/tui/app/auth_remote/command/reply.rs
// └── external: serde_json [test]
use super::*;
#[test]
fn named_ssh_login_only_passes_account_during_begin() {
    let target = Target {
        host: "test-host".into(),
        binary: "jcode".into(),
        cwd: None,
        socket: None,
        account_label: Some("work ' team".into()),
    };
    for operation in [
        Operation::Begin,
        Operation::Callback,
        Operation::Code,
        Operation::Complete,
        Operation::Cancel,
        Operation::Status,
    ] {
        let cmd = target.command("openai", "safe_flow", operation);
        let args: Vec<_> = cmd
            .as_std()
            .get_args()
            .map(|arg| arg.to_string_lossy().into_owned())
            .collect();
        let remote = args.last().unwrap();
        if operation == Operation::Begin {
            assert!(remote.contains("--account 'work '\\'' team'"));
        } else {
            assert!(!remote.contains("--account"));
        }
        assert!(args.iter().any(|arg| arg == "ForwardAgent=no"));
        assert!(args.iter().any(|arg| arg == "ClearAllForwardings=yes"));
    }
}

#[test]
fn ssh_status_reuses_hardened_target_without_login_or_import_arguments() {
    let target = Target {
        host: "test-host".into(),
        binary: "/srv/a'b/jcode".into(),
        cwd: Some("/srv/a b".into()),
        socket: Some("/run/remote.sock".into()),
        account_label: None,
    };
    let cmd = target.command("unused-provider", "unused-flow", Operation::Status);
    let args: Vec<_> = cmd
        .as_std()
        .get_args()
        .map(|a| a.to_string_lossy().into_owned())
        .collect();
    let remote = args.last().unwrap();
    assert!(remote.contains("'/srv/a'\\''b/jcode'"));
    assert!(remote.contains("--cwd '/srv/a b'"));
    assert!(remote.contains("--socket '/run/remote.sock'"));
    assert!(remote.ends_with("auth status --json"));
    for forbidden in [
        "unused-provider",
        "unused-flow",
        "--flow-id",
        "login ",
        "import ",
    ] {
        assert!(!remote.contains(forbidden), "{forbidden}");
    }
    for required in [
        "-T",
        "BatchMode=yes",
        "StrictHostKeyChecking=yes",
        "ForwardAgent=no",
        "ClearAllForwardings=yes",
        "PermitLocalCommand=no",
        "StdinNull=no",
        "RemoteCommand=none",
        "ControlMaster=no",
        "ConnectTimeout=20",
    ] {
        assert!(args.iter().any(|arg| arg == required), "{required}");
    }
}

#[test]
fn ssh_status_only_returns_known_provider_states_and_fixed_method_labels() {
    let states = [
        ("available", crate::auth::AuthState::Available),
        ("expired", crate::auth::AuthState::Expired),
        ("not_configured", crate::auth::AuthState::NotConfigured),
    ];
    let catalog = crate::provider_catalog::login_providers();
    let mut rows: Vec<_> = catalog
        .iter()
        .enumerate()
        .map(|(index, descriptor)| {
            serde_json::json!({
                "id": descriptor.id,
                "status": states[index % states.len()].0,
                "method": "OAuth (account: `must-not-surface@example.test`)\u{1b}[2J",
                "credential_source": "/home/private/account.json",
                "access_token": "must-not-surface",
            })
        })
        .collect();
    rows.push(serde_json::json!({"id": "unknown\u{1b}[2J", "status": "not_configured"}));
    rows.push(serde_json::json!({"id": "claude-api", "status": "not_configured"}));
    let bytes = serde_json::to_vec(&serde_json::json!({"providers": rows})).unwrap();
    let Ok(Reply::Status { providers }) = parse_reply(&bytes, Operation::Status, "") else {
        panic!("Expected provider status");
    };
    assert_eq!(providers.len(), catalog.len());
    for (index, provider) in providers.iter().enumerate() {
        assert_eq!(provider.id, catalog[index].id);
        assert_eq!(provider.state, states[index % states.len()].1);
        let expected_method = match provider.state {
            crate::auth::AuthState::Available => catalog[index].auth_status_method.to_string(),
            crate::auth::AuthState::Expired => {
                format!("{} (expired)", catalog[index].auth_status_method)
            }
            crate::auth::AuthState::NotConfigured => "not configured".to_string(),
        };
        assert_eq!(provider.method_detail, expected_method);
    }
    let debug = format!("{providers:?}");
    for forbidden in ["must-not-surface", "private", "access_token", "\u{1b}"] {
        assert!(!debug.contains(forbidden));
    }
}

#[test]
fn ssh_status_missing_providers_are_not_invented_as_signed_out() {
    let response = br#"{"providers":[{"id":"openai","status":"available"}]}"#;
    let Ok(Reply::Status { providers }) = parse_reply(response, Operation::Status, "") else {
        panic!("Expected provider status");
    };
    assert_eq!(providers.len(), 1);
    assert_eq!(providers[0].id, "openai");
    assert!(matches!(
        parse_reply(br#"{"providers":[]}"#, Operation::Status, ""),
        Ok(Reply::Status { providers }) if providers.is_empty()
    ));
}

#[test]
fn ssh_status_unknown_credentials_cannot_make_a_newer_host_look_empty() {
    for state in ["available", "expired", "unknown"] {
        let mut rows: Vec<_> = crate::provider_catalog::auth_status_login_providers()
            .into_iter()
            .map(|provider| serde_json::json!({"id": provider.id, "status": "not_configured"}))
            .collect();
        rows.push(serde_json::json!({
            "id": "must-not-surface\u{1b}[2J",
            "status": state,
            "method": "private account label",
        }));
        let error = parse_status(&serde_json::json!({"providers": rows}))
            .err()
            .unwrap();
        assert_eq!(
            error,
            "Unrecognized remote auth provider status. Update Jcode on this computer."
        );
        assert!(!error.contains("must-not-surface"));
        assert!(!error.contains("private"));
    }
}

#[test]
fn ssh_status_rejects_invalid_duplicate_or_unknown_states_without_echoing_input() {
    for response in [
            br#"{"providers":[{"id":"openai","status":"must-not-surface"}]}"#.as_slice(),
            br#"{"providers":[{"id":"openai","status":"available"},{"id":"openai","status":"expired"}]}"#.as_slice(),
            br#"{"providers":[{"id":"openai-api","status":"available"},{"id":"openai-api","status":"not_configured"}]}"#.as_slice(),
            br#"{"providers":[{"id":"openai-api","status":"must-not-surface"}]}"#.as_slice(),
            br#"{"providers":[{"id":"openai"}]}"#.as_slice(),
            br#"{"providers":"must-not-surface"}"#.as_slice(),
            br#"{"status":"error","message":"must-not-surface"}"#.as_slice(),
            b"must-not-surface".as_slice(),
        ] {
            let error = parse_reply(response, Operation::Status, "").err().unwrap();
            assert!(!error.contains("must-not-surface"));
        }
}

#[test]
fn ssh_status_cannot_be_mistaken_for_login_or_import_success() {
    let response = br#"{"providers":[{"id":"openai","status":"available"}]}"#;
    for operation in [
        Operation::Begin,
        Operation::Callback,
        Operation::Import,
        Operation::Cancel,
    ] {
        assert!(parse_reply(response, operation, "openai").is_err());
    }
    let response = br#"{"provider":"openai","status":"authenticated"}"#;
    assert!(parse_reply(response, Operation::Status, "openai").is_err());
}

#[test]
fn ssh_login_command_quotes_paths_and_never_carries_payload() {
    let target = Target {
        host: "test-host".into(),
        binary: "/srv/a'b/jcode".into(),
        cwd: Some("/srv/a b".into()),
        socket: Some("/run/remote.sock".into()),
        account_label: None,
    };
    let cmd = target.command("openai", "random_flow", Operation::Callback);
    let args: Vec<_> = cmd
        .as_std()
        .get_args()
        .map(|a| a.to_string_lossy().into_owned())
        .collect();
    let remote = args.last().unwrap();
    assert!(remote.contains("'/srv/a'\\''b/jcode'"));
    assert!(remote.contains("--cwd '/srv/a b'"));
    assert!(remote.contains("--socket '/run/remote.sock'"));
    assert!(remote.ends_with("--callback-url -"));
    assert!(remote.contains("--flow-id 'random_flow'"));
    assert!(args.iter().any(|a| a == "StrictHostKeyChecking=yes"));
}

#[test]
fn ssh_login_json_only_accepts_expected_safe_fields() {
    let response = br#"{"status":"pending","provider":"openai","auth_url":"https://auth.openai.com/authorize?state=x","input_kind":"callback_url","verifier":"must-not-surface"}"#;
    assert!(matches!(
        parse_reply(response, Operation::Begin, "openai"),
        Ok(Reply::Pending { .. })
    ));
    assert!(parse_reply(response, Operation::Begin, "claude").is_err());
    let unsafe_url = br#"{"status":"pending","provider":"openai","auth_url":"file:///etc/passwd","input_kind":"callback_url"}"#;
    assert!(parse_reply(unsafe_url, Operation::Begin, "openai").is_err());
    let error = br#"{"status":"error","provider":"openai","message":"secret-code"}"#;
    assert!(
        !parse_reply(error, Operation::Callback, "openai")
            .err()
            .unwrap()
            .contains("secret-code")
    );
}

#[test]
fn ssh_import_reuses_target_and_hardening_without_oauth_or_secret_arguments() {
    let target = Target {
        host: "test-host".into(),
        binary: "/srv/a'b/jcode".into(),
        cwd: Some("/srv/a b".into()),
        socket: Some("/run/remote.sock".into()),
        account_label: None,
    };
    for provider in ["openai", "claude"] {
        let cmd = target.command(provider, "unused-flow", Operation::Import);
        let args: Vec<_> = cmd
            .as_std()
            .get_args()
            .map(|a| a.to_string_lossy().into_owned())
            .collect();
        let remote = args.last().unwrap();
        assert!(remote.contains("'/srv/a'\\''b/jcode'"));
        assert!(remote.contains("--cwd '/srv/a b'"));
        assert!(remote.contains("--socket '/run/remote.sock'"));
        assert!(remote.ends_with(&format!(
            "auth import --provider '{provider}' --stdin --json"
        )));
        assert!(!remote.contains("--flow-id"));
        assert!(!remote.contains("unused-flow"));
        assert!(!remote.contains("--callback-url"));
        for required in [
            "-T",
            "BatchMode=yes",
            "StrictHostKeyChecking=yes",
            "ForwardAgent=no",
            "ClearAllForwardings=yes",
            "PermitLocalCommand=no",
            "StdinNull=no",
            "RemoteCommand=none",
            "ControlMaster=no",
            "ConnectTimeout=20",
        ] {
            assert!(args.iter().any(|arg| arg == required), "{required}");
        }
    }
}

#[test]
fn ssh_import_accepts_only_matching_import_success_and_ignores_remote_error_text() {
    let imported = br#"{"status":"imported","provider":"openai","secret":"must-not-surface"}"#;
    assert!(matches!(
        parse_reply(imported, Operation::Import, "openai"),
        Ok(Reply::Imported)
    ));
    assert!(parse_reply(imported, Operation::Import, "claude").is_err());
    assert!(parse_reply(imported, Operation::Begin, "openai").is_err());
    for response in [
        br#"{"status":"authenticated","provider":"openai"}"#.as_slice(),
        br#"{"status":"error","provider":"openai","message":"must-not-surface"}"#.as_slice(),
        b"not-json must-not-surface".as_slice(),
    ] {
        let error = parse_reply(response, Operation::Import, "openai")
            .err()
            .unwrap();
        assert!(!error.contains("must-not-surface"));
    }
}
