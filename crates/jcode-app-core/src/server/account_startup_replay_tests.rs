//! Purpose: Regress lost acknowledgements and stale account or window authority.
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

#[tokio::test]
async fn three_family_startup_keeps_independent_cli_pin_and_explicit_api_route() {
    let _home = Home::new();
    let claude = saved(Family::Claude, "startup-claude", "offline-claude");
    let openai = saved(Family::OpenAi, "startup-openai", "offline-openai");
    std::fs::write(crate::storage::jcode_dir().unwrap().join("config.toml"), "[provider.claude_code]\nbinary = '/nonexistent/receipt-test-claude'\ndefault_instance = 'independent'\n[[provider.claude_code.instances]]\nid = 'independent'\n").unwrap();
    crate::config::Config::invalidate_cache();
    let input = input(vec![claude, openai, "independent".into()], None);
    let receipt = capture(&request(&input, "startup-capture"), &sessions(), None).unwrap();
    assert_eq!(receipt.captured.as_ref().unwrap().pins.len(), 3);
    let mut agent = agent();
    let _bound = bind(receipt.clone(), &input, "three", &agent).await;
    apply(&receipt, "three", &mut agent).unwrap();
    assert_eq!(agent.account_pins().len(), 3);
    assert_eq!(agent.account_pins()["claude-code"].label, "independent");
    assert_eq!(
        agent.provider_handle().credential_mode(),
        CredentialMode::ApiKey
    );
    assert_eq!(agent.provider_model(), "initial");
}

#[test]
fn invalid_second_pin_never_partially_changes_a_window() {
    let _home = Home::new();
    let label = saved(Family::Claude, "startup-valid", "offline-valid");
    let valid = auth::account_pins::claude_pin(&label).unwrap();
    let requested = BTreeMap::from([
        ("claude".into(), valid),
        ("openai".into(), AccountPin::new("missing-account", None)),
    ]);
    let mut agent = agent();
    let before = SavedChoice::of(agent.session_for_split());
    let revision = agent.user_choice_revision();
    assert!(agent.apply_startup_account_pins(&requested, None).is_err());
    assert!(SavedChoice::of(agent.session_for_split()) == before);
    assert!(agent.account_pins().is_empty());
    assert!(
        Family::ALL
            .into_iter()
            .all(|kind| agent.provider_handle().account_pin(kind).is_none())
    );
    assert_eq!(agent.user_choice_revision(), revision);
    assert_eq!(
        agent.provider_handle().credential_mode(),
        CredentialMode::ApiKey
    );
}

#[test]
fn startup_persistence_failure_restores_model_pins_and_revision() {
    let _home = Home::new();
    let label = saved(Family::OpenAi, "startup-persist", "offline-persist");
    let pin = auth::account_pins::openai_pin(&label).unwrap();
    let mut agent = agent();
    let mut saved = agent.session_for_split().clone();
    saved.save_prepared().unwrap();
    let path = crate::session::session_path(agent.session_id()).unwrap();
    std::fs::remove_file(&path).unwrap();
    std::fs::create_dir(&path).unwrap();
    // A model/pin change is journaled once a snapshot exists, so block both writers.
    let journal = crate::session::session_journal_path_from_snapshot(&path);
    if journal.exists() {
        std::fs::remove_file(&journal).unwrap();
    }
    std::fs::create_dir(&journal).unwrap();
    let before = SavedChoice::of(agent.session_for_split());
    let revision = agent.user_choice_revision();
    let result = agent.apply_startup_account_pins(
        &BTreeMap::from([("openai".into(), pin)]),
        Some("openai-api-key:changed-model"),
    );
    assert!(result.is_err());
    assert!(SavedChoice::of(agent.session_for_split()) == before);
    assert_eq!(agent.provider_model(), "initial");
    assert_eq!(
        agent.provider_handle().credential_mode(),
        CredentialMode::ApiKey
    );
    assert!(
        agent
            .provider_handle()
            .account_pin(Family::OpenAi)
            .is_none()
    );
    assert_eq!(agent.user_choice_revision(), revision);
    std::fs::remove_dir(&path).unwrap();
    std::fs::remove_dir(&journal).unwrap();
}

#[test]
fn implicit_claude_cli_switch_persists_derived_route_and_pin() {
    let _home = Home::new();
    let claude = saved(
        Family::Claude,
        "startup-cli-transport",
        "offline-cli-transport",
    );
    let openai = saved(Family::OpenAi, "startup-keep-openai", "offline-keep-openai");
    std::fs::write(crate::storage::jcode_dir().unwrap().join("config.toml"), format!("[provider.claude_code]\nbinary = '/nonexistent/receipt-test-claude'\n[[provider.claude_code.instances]]\nid = 'transport-instance'\njcode_account = '{claude}'\n")).unwrap();
    crate::config::Config::invalidate_cache();
    let claude_pin = auth::account_pins::claude_pin(&claude).unwrap();
    let openai_pin = auth::account_pins::openai_pin(&openai).unwrap();
    let cli_pin = auth::claude_code::pin_for_label("transport-instance").unwrap();
    let mut provider = Api::new(Family::Claude, CredentialMode::OAuth);
    provider.cli_on_claude_pin = true;
    let provider = Arc::new(provider);
    let mut session = crate::session::Session::create(None, None);
    session.model = Some("initial".into());
    session.provider_key = Some("claude-oauth".into());
    session.route_api_method = Some("claude-oauth".into());
    session
        .account_pins
        .insert("openai".into(), openai_pin.clone());
    let mut agent = Agent::new_with_session(provider.clone(), Registry::empty(), session, None);
    assert_eq!(agent.provider_name(), "Anthropic");
    agent
        .apply_startup_account_pins(
            &BTreeMap::from([("claude".into(), claude_pin.clone())]),
            None,
        )
        .unwrap();
    assert_eq!(agent.provider_name(), "Claude Code");
    assert_eq!(agent.provider_model(), "initial");
    let saved = crate::session::Session::load(agent.session_id()).unwrap();
    let route = jcode_provider_core::claude_code_api_method(Some("transport-instance"));
    assert_eq!(saved.provider_key.as_deref(), Some(route.as_str()));
    assert_eq!(saved.route_api_method.as_deref(), Some(route.as_str()));
    assert_eq!(saved.model.as_deref(), Some("initial"));
    assert_eq!(saved.account_pins["claude"], claude_pin);
    assert_eq!(saved.account_pins["claude-code"], cli_pin);
    assert_eq!(saved.account_pins["openai"], openai_pin);
    assert_eq!(agent.account_pins(), &saved.account_pins);
}

#[tokio::test]
async fn startup_qualified_model_with_other_provider_selector_keeps_the_captured_login() {
    for removed in [false, true] {
        let _home = Home::new();
        let label = saved(
            Family::OpenAi,
            "qualified-work",
            "offline-qualified-original",
        );
        let other = saved(Family::Claude, "explicit-claude", "offline-other-provider");
        let original = auth::account_pins::openai_pin(&label).unwrap();
        let sessions = Arc::new(crate::server::session_manager::SessionManager::new());
        let mut input = input(vec![other], None);
        input.model = Some(format!("openai-oauth@{label}:future-qualified-model"));
        let receipt = capture(&request(&input, "startup-capture"), &sessions, None).unwrap();
        let captured = receipt.captured.as_ref().unwrap();
        assert_eq!(
            captured.model.as_deref(),
            Some("openai-oauth:future-qualified-model")
        );
        assert_eq!(captured.pins["openai"].record_id, original.record_id);
        assert!(captured.pins.contains_key("claude"));
        auth::codex::rename_account(&label, "qualified-renamed").unwrap();
        saved(Family::OpenAi, &label, "offline-qualified-replacement");
        if removed {
            auth::codex::remove_account("qualified-renamed").unwrap();
        }
        let recovered = capture(&request(&input, "startup-resume"), &sessions, None).unwrap();
        assert!(Arc::ptr_eq(&receipt, &recovered));
        let provider = Arc::new(Api::new(Family::OpenAi, CredentialMode::OAuth));
        let mut agent = Agent::new(provider.clone(), Registry::empty());
        let _bound = bind(recovered, &input, "qualified-startup", &agent).await;
        let before = SavedChoice::of(agent.session_for_split());
        let applied = apply(&receipt, "qualified-startup", &mut agent);
        if removed {
            assert!(applied.is_err());
            assert!(SavedChoice::of(agent.session_for_split()) == before);
            assert!(provider.account_pin(Family::OpenAi).is_none());
            assert!(receipt.state.lock().unwrap().applied.is_none());
        } else {
            applied.unwrap();
            let selected = &agent.session_for_split().account_pins["openai"];
            assert_eq!(selected.label, "qualified-renamed");
            assert_eq!(selected.record_id, original.record_id);
            assert_eq!(provider.account_pin(Family::OpenAi), Some(selected.clone()));
            assert_eq!(agent.provider_model(), "future-qualified-model");
            assert_eq!(
                agent.session_for_split().route_api_method.as_deref(),
                Some("openai-oauth@qualified-renamed")
            );
            assert!(
                agent
                    .session_for_split()
                    .account_pins
                    .contains_key("claude")
            );
        }
    }
}
