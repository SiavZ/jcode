// Purpose: Exercise lost acknowledgements, stale homes, replacement logins and concurrent startup attachment.
// Invariants: Keep the original record through renames and reject recapture after a disconnect or a later window choice.
// Outbound module/file tree:
// crates/jcode-app-core/src/server/account_startup_replay_tests.rs
// ├── crates/jcode-app-core/src/server/account_startup.rs
// ├── crates/jcode-app-core/src/server/account_startup/capture.rs
// ├── crates/jcode-app-core/src/server/account_startup_control.rs
// ├── crates/jcode-app-core/src/server/account_startup_tests.rs
// ├── crates/jcode-base/src/auth/account_pins.rs
// ├── crates/jcode-base/src/auth/claude.rs
// ├── crates/jcode-base/src/auth/codex.rs
// ├── crates/jcode-base/src/env.rs
// ├── crates/jcode-base/src/id.rs
// ├── crates/jcode-base/src/protocol.rs
// ├── crates/jcode-base/src/session.rs
// ├── crates/jcode-base/src/storage.rs
// ├── external: std [test]
// └── external: tokio [test]
//! Regress lost acknowledgements and stale account or window authority.
use super::*;

#[tokio::test]
async fn lost_ack_replays_the_same_record_after_rename_and_label_reuse() {
    for family in [Family::Claude, Family::OpenAi] {
        let _home = Home::new();
        let label = saved(family, "startup-original", "offline-original");
        let sessions = sessions();
        let input = input(vec![label.clone()], None);
        let receipt = capture(&request(&input, "startup-capture"), &sessions, None).unwrap();
        let original = receipt.captured.as_ref().unwrap().pins[family.key()].clone();
        match family {
            Family::Claude => auth::claude::rename_account(&label, "startup-renamed"),
            Family::OpenAi => auth::codex::rename_account(&label, "startup-renamed"),
            Family::ClaudeCode => unreachable!(),
        }
        .unwrap();
        saved(family, &label, "offline-replacement");
        let recovered = capture(&request(&input, "startup-resume"), &sessions, None).unwrap();
        assert!(Arc::ptr_eq(&receipt, &recovered));
        let mut agent = agent();
        let first = bind(receipt.clone(), &input, "first", &agent).await;
        let result = apply(&receipt, "first", &mut agent).unwrap();
        assert_eq!(result["startup_account"]["applied"], true);
        assert_eq!(result["account_window"]["session_id"], agent.session_id());
        let pin = &agent.account_pins()[family.key()];
        assert_eq!(pin.record_id, original.record_id);
        assert_eq!(pin.label, "startup-renamed");
        assert_eq!(
            agent.provider_handle().credential_mode(),
            CredentialMode::ApiKey
        );
        let revision = agent.user_choice_revision();
        drop(first);
        let _second = bind(recovered, &input, "second", &agent).await;
        assert!(apply(&receipt, "first", &mut agent).is_err());
        apply(&receipt, "second", &mut agent).unwrap();
        assert_eq!(agent.user_choice_revision(), revision);
        let original_model = agent.provider_model();
        agent.set_model("manual-other").unwrap();
        agent.set_model(&original_model).unwrap();
        assert!(
            apply(&receipt, "second", &mut agent).is_err(),
            "ABA must never revive a receipt"
        );
    }
}

#[tokio::test]
async fn busy_capture_observes_before_lock_wait_and_disconnect_invalidates_queued_apply() {
    for action in ["manual-aba", "disconnect", "reattach", "turn-lease"] {
        let _home = Home::new();
        let label = saved(Family::OpenAi, "startup-busy", "offline-busy");
        let sessions = sessions();
        let agent = Arc::new(Mutex::new(agent()));
        let session = agent.lock().await.session_id().to_owned();
        sessions
            .register_new(session.clone(), agent.clone())
            .await
            .unwrap();
        let mut held = agent.clone().lock_owned().await;
        let input = input(vec![label], Some(session.clone()));
        let receipt = capture(&request(&input, "startup-capture"), &sessions, None).unwrap();
        let prepared = bind(receipt.clone(), &input, "busy", &held).await;
        let mut cli = None;
        let (tx, mut rx) = mpsc::unbounded_channel();
        let frame = Request::RuntimeCommand {
            id: 20,
            command: "ssh_account".into(),
            args: vec!["startup-apply".into(), input.attempt.clone()],
        };
        assert!(control::handle_attached(
            &frame,
            &prepared,
            &mut cli,
            &sessions,
            &agent,
            "busy",
            Some(&input.client_instance_id),
            &session,
            &tx
        ));
        let before = held.provider_model();
        let mut lease = None;
        match action {
            "manual-aba" => {
                held.set_model("another-choice").unwrap();
                held.set_model(&before).unwrap();
            }
            "disconnect" => disconnected(&prepared),
            "reattach" => attachment_request(&Request::Clear { id: 21 }, true, &prepared, &cli),
            "turn-lease" => lease = Some(held.claim_runtime_mutation().unwrap()),
            _ => unreachable!(),
        }
        drop(held);
        assert!(matches!(
            rx.recv().await,
            Some(ServerEvent::Error { id: 20, .. })
        ));
        let held = agent.lock().await;
        assert_eq!(held.provider_model(), before);
        assert!(held.account_pins().is_empty());
        assert!(receipt.state.lock().unwrap().applied.is_none());
        drop(lease);
    }
}

#[tokio::test]
async fn missing_changed_home_expired_and_replaced_runtime_receipts_fail_closed() {
    let _home = Home::new();
    let label = saved(Family::OpenAi, "startup-context", "offline-context");
    let sessions = sessions();
    let input = input(vec![label], None);
    assert!(capture(&request(&input, "startup-resume"), &sessions, None).is_err());
    let receipt = capture(&request(&input, "startup-capture"), &sessions, None).unwrap();
    let mut changed = input.clone();
    changed.selectors = vec!["other-label".into()];
    assert!(capture(&request(&changed, "startup-capture"), &sessions, None).is_err());
    let mut wrong = subscribe(&input);
    if let Request::Subscribe {
        client_instance_id, ..
    } = &mut wrong
    {
        *client_instance_id = Some("other-window".into());
    }
    assert!(
        prepare(Some(receipt.clone()), &mut wrong, "wrong")
            .await
            .is_err()
    );
    let mut original = agent();
    let _bound = bind(receipt.clone(), &input, "context", &original).await;
    let home = crate::storage::jcode_dir().unwrap();
    let other = home.join("other-home");
    std::fs::create_dir(&other).unwrap();
    crate::env::set_var("JCODE_HOME", &other);
    assert!(apply(&receipt, "context", &mut original).is_err());
    crate::env::set_var("JCODE_HOME", &home);
    original.mark_closed();
    let mut replacement = agent();
    replacement.restore_session(original.session_id()).unwrap();
    assert!(
        apply(&receipt, "context", &mut replacement).is_err(),
        "even an unapplied receipt must keep its first runtime"
    );
    let expired = Arc::new(Receipt {
        home,
        created: Instant::now() - MAX_AGE,
        kind: Kind::Startup,
        request: input.clone(),
        captured: Ok(Captured {
            target: None,
            pins: Default::default(),
            model: None,
            origin: Origin::New,
            cli_source: None,
        }),
        state: Default::default(),
        initialization: Arc::new(Mutex::new(())),
    });
    assert!(
        prepare(Some(expired.clone()), &mut subscribe(&input), "expired")
            .await
            .is_err()
    );
    assert!(apply(&expired, "expired", &mut original).is_err());
}

#[tokio::test]
async fn dormant_and_prepared_targets_preserve_later_saved_or_live_choices() {
    for action in ["unchanged", "saved", "live", "failover"] {
        let _home = Home::new();
        let label = saved(Family::OpenAi, "startup-dormant", "offline-dormant");
        let mut session = crate::session::Session::create(None, None);
        session.save_prepared().unwrap();
        let sessions = sessions();
        let input = input(vec![label], Some(session.id.clone()));
        let receipt = capture(&request(&input, "startup-capture"), &sessions, None).unwrap();
        if action == "saved" {
            session.model = Some("later-saved-choice".into());
            session.save_prepared().unwrap();
        }
        if action == "failover" {
            session.account_failover = Some(false);
            session.save_prepared().unwrap();
        }
        let mut resumed = agent();
        resumed.restore_session(&session.id).unwrap();
        let _bound = bind(receipt.clone(), &input, "dormant", &resumed).await;
        if action == "live" {
            resumed.set_model("later-live-choice").unwrap();
        }
        let result = apply(&receipt, "dormant", &mut resumed);
        if action == "unchanged" {
            result.unwrap();
        } else {
            assert!(result.is_err(), "later {action} choice must win");
            assert!(resumed.account_pins().is_empty());
        }
    }
}

#[tokio::test]
async fn relogin_at_same_label_and_workspace_cannot_replace_the_captured_record() {
    let _home = Home::new();
    let label = saved(Family::OpenAi, "startup-workspace", "offline-workspace");
    let input = input(vec![label.clone()], None);
    let receipt = capture(&request(&input, "startup-capture"), &sessions(), None).unwrap();
    let original = receipt.captured.as_ref().unwrap().pins["openai"].clone();
    let mut agent = agent();
    let _bound = bind(receipt.clone(), &input, "relogin", &agent).await;
    let mut replacement = auth::codex::load_auth_file()
        .unwrap()
        .openai_accounts
        .into_iter()
        .find(|row| row.label == label)
        .unwrap();
    replacement.record_id = None;
    replacement.access_token = "offline-new-access".into();
    replacement.refresh_token = "offline-new-refresh".into();
    auth::codex::upsert_account(replacement).unwrap();
    let current = auth::account_pins::openai_pin(&label).unwrap();
    assert_eq!(original.identity, current.identity);
    assert_ne!(original.record_id, current.record_id);
    assert!(apply(&receipt, "relogin", &mut agent).is_err());
    assert!(agent.account_pins().is_empty());
    assert!(receipt.state.lock().unwrap().applied.is_none());
}

#[tokio::test]
async fn parallel_initialization_and_alias_targets_keep_one_canonical_session() {
    let _home = Home::new();
    let label = saved(Family::OpenAi, "startup-parallel", "offline-parallel");
    let mut session = crate::session::Session::create(None, None);
    session.save_prepared().unwrap();
    let alias = crate::id::extract_session_name(&session.id)
        .unwrap()
        .to_owned();
    let input = input(vec![label], Some(alias));
    let receipt = capture(&request(&input, "startup-capture"), &sessions(), None).unwrap();
    let mut first_request = subscribe(&input);
    if let Request::Subscribe {
        target_session_id, ..
    } = &mut first_request
    {
        *target_session_id = Some(session.id.clone());
    }
    let mut first = prepare(Some(receipt.clone()), &mut first_request, "first")
        .await
        .unwrap();
    let mut second_request = subscribe(&input);
    let _second = {
        let second = prepare(Some(receipt), &mut second_request, "second");
        tokio::pin!(second);
        tokio::select! { result = &mut second => panic!("initialization raced: {}", result.is_ok()), _ = tokio::time::sleep(Duration::from_millis(20)) => {} }
        registered(&mut first, &session.id, None);
        second.await.unwrap()
    };
    assert!(
        matches!(second_request, Request::Subscribe { target_session_id: Some(target), .. } if target == session.id)
    );
}

#[test]
fn saved_uuid_ignores_refresh_identity_and_label_metadata() {
    let _home = Home::new();
    let mut session = crate::session::Session::create(None, None);
    session.account_pins.insert(
        "claude".into(),
        AccountPin {
            label: "old-label".into(),
            identity: Some("old-refresh-identity".into()),
            record_id: Some("stable-record".into()),
        },
    );
    let before = SavedChoice::of(&session);
    session.account_pins.get_mut("claude").unwrap().label = "new-label".into();
    session.account_pins.get_mut("claude").unwrap().identity = Some("new-refresh-identity".into());
    assert!(SavedChoice::of(&session) == before);
    session.account_pins.get_mut("claude").unwrap().record_id = Some("replacement-record".into());
    assert!(SavedChoice::of(&session) != before);
}
