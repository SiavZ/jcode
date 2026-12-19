// Purpose: Verify attached startup pins accounts per provider family, keeps explicit API routes and restores pins after persistence failure.
// Invariants: Never partially apply an invalid pin set to a window and keep the captured login for qualified models.
// Outbound module/file tree:
// crates/jcode-app-core/src/server/account_startup/pin_tests.rs
// ├── crates/jcode-app-core/src/server/account_startup_tests.rs
// ├── crates/jcode-app-core/src/server/session_manager.rs
// ├── crates/jcode-base/src/config.rs
// ├── crates/jcode-base/src/session.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-provider-core/src/lib.rs
// ├── external: std [test]
// └── external: tokio [test]
use super::*;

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
