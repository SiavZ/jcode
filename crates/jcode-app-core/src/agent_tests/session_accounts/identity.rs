// Purpose: Verify restored Claude account pins follow account identity, accept weak label matches, explain dropped pins and select the CLI instance.
// Invariants: A reused label with a different identity is rejected, a dropped pin notice names its replacement, and resumed pins pick their own CLI instance.
// Outbound module/file tree:
// crates/jcode-app-core/src/agent_tests/session_accounts/identity.rs
// ├── crates/jcode-app-core/src/agent_tests/session_accounts.rs
// ├── crates/jcode-app-core/src/session_accounts.rs
// ├── crates/jcode-base/src/auth/claude.rs
// ├── crates/jcode-base/src/auth/test_sandbox.rs
// ├── crates/jcode-base/src/config.rs
// ├── crates/jcode-base/src/env.rs
// ├── crates/jcode-env/src/lib.rs
// ├── external: chrono [test]
// ├── external: std [test]
// └── external: tokio [test]
use super::*;

/// Rewrite the stored Claude accounts as (label, email) pairs.
fn restore_claude_accounts_as(accounts: &[(&str, &str)]) {
    let mut auth = crate::auth::claude::load_auth_file().expect("auth file");
    auth.anthropic_accounts = accounts
        .iter()
        .map(|(label, email)| crate::auth::claude::AnthropicAccount {
            record_id: None,
            label: label.to_string(),
            access: format!("access-{email}"),
            refresh: format!("refresh-{email}"),
            expires: chrono::Utc::now().timestamp_millis() + 3_600_000,
            email: Some(email.to_string()),
            subscription_type: Some("max".to_string()),
            scopes: Vec::new(),
        })
        .collect();
    auth.active_anthropic_account = Some(accounts[0].0.to_string());
    crate::auth::claude::save_auth_file(&auth).expect("save auth");
}

/// Greptile "Reused label defeats saved pin": the saved pin's label now
/// belongs to another login. Restore must resolve by identity, re-pin to the
/// identity's new label, or drop the pin and tell the user. It must never
/// keep a pin whose label names a different identity.
#[tokio::test]
async fn restore_rejects_reused_label_and_follows_identity() {
    let _sandbox = crate::auth::test_sandbox::AuthTestSandbox::new().expect("sandbox");
    store_claude_accounts();

    // Fox was removed and its label reused by a different subscription.
    restore_claude_accounts_as(&[
        ("claude-otter", "otter@example.com"),
        ("claude-fox", "wolf@example.com"),
    ]);
    let mut saved = Session::create(None, None);
    saved.account_pins.insert("claude".to_string(), fox_pin());
    saved.save_prepared().expect("persist session");

    let provider = PinProvider::new(None);
    let provider_dyn: Arc<dyn Provider> = Arc::new(provider.clone());
    let registry = Registry::new(provider_dyn.clone()).await;
    let mut agent = Agent::new(provider_dyn, registry);
    agent.restore_session(&saved.id).expect("resume");
    assert_eq!(
        provider
            .pins
            .lock()
            .unwrap()
            .get(&AccountProviderKind::Claude),
        None,
        "a pin whose label now names another login must be dropped"
    );
    assert!(agent.account_pins().is_empty());
    let notices = agent.take_account_notices();
    let reason = notices
        .iter()
        .find_map(|event| match event {
            ServerEvent::SessionAccountChanged {
                provider, reason, ..
            } if provider == "claude" => reason.clone(),
            _ => None,
        })
        .expect("the user is told the pin was dropped");
    assert!(
        reason.contains("claude-fox") && reason.contains("default claude-otter"),
        "{reason}"
    );
    assert!(agent.take_account_notices().is_empty(), "announced once");

    // Fox's login now lives at another label: the window follows it there.
    restore_claude_accounts_as(&[
        ("claude-otter", "otter@example.com"),
        ("claude-fox", "wolf@example.com"),
        ("claude-panda", "fox@example.com"),
    ]);
    let mut saved = Session::create(None, None);
    saved.account_pins.insert("claude".to_string(), fox_pin());
    saved.save_prepared().expect("persist session");
    let provider = PinProvider::new(None);
    let provider_dyn: Arc<dyn Provider> = Arc::new(provider.clone());
    let registry = Registry::new(provider_dyn.clone()).await;
    let mut agent = Agent::new(provider_dyn, registry);
    agent.restore_session(&saved.id).expect("resume");
    let expected = AccountPin::new("claude-panda", Some("fox@example.com".to_string()));
    assert_eq!(
        provider
            .pins
            .lock()
            .unwrap()
            .get(&AccountProviderKind::Claude),
        Some(&expected)
    );
    assert_eq!(agent.account_pins().get("claude"), Some(&expected));
}

/// A weak (refresh-hash) identity rotates with every refresh, so a label
/// match still counts.
#[tokio::test]
async fn weak_identity_pin_still_accepts_label_match() {
    let _sandbox = crate::auth::test_sandbox::AuthTestSandbox::new().expect("sandbox");
    crate::auth::claude::upsert_account(crate::auth::claude::AnthropicAccount {
        record_id: None,
        label: "claude-otter".to_string(),
        access: "access".to_string(),
        refresh: "refresh-now".to_string(),
        expires: chrono::Utc::now().timestamp_millis() + 3_600_000,
        email: None,
        subscription_type: None,
        scopes: Vec::new(),
    })
    .expect("store");
    let pin = AccountPin::new("claude-otter", Some("rt:0123456789abcdef".to_string()));
    assert_eq!(
        crate::session_accounts::resolve_pin(AccountProviderKind::Claude, &pin).as_deref(),
        Some("claude-otter")
    );
}

/// Greptile "Restore notice contradicts replacement": a dropped pin's notice
/// goes out after Subscribe may have pinned a replacement. It must name the
/// account the window really uses.
#[tokio::test]
async fn dropped_pin_notice_names_the_replacement_pin() {
    let _sandbox = crate::auth::test_sandbox::AuthTestSandbox::new().expect("sandbox");
    store_claude_accounts();
    restore_claude_accounts_as(&[
        ("claude-otter", "otter@example.com"),
        ("claude-fox", "wolf@example.com"),
    ]);
    let mut saved = Session::create(None, None);
    saved.account_pins.insert("claude".to_string(), fox_pin());
    saved.save_prepared().expect("persist session");

    let provider = PinProvider::new(None);
    let provider_dyn: Arc<dyn Provider> = Arc::new(provider.clone());
    let registry = Registry::new(provider_dyn.clone()).await;
    let mut agent = Agent::new(provider_dyn, registry);
    agent.restore_session(&saved.id).expect("resume");
    // Subscribe's `--account` replacement lands before the notice is sent.
    agent
        .set_account_pin(
            AccountProviderKind::Claude,
            Some(AccountPin::new(
                "claude-fox",
                Some("wolf@example.com".to_string()),
            )),
        )
        .expect("replacement pin");
    let reason = agent
        .take_account_notices()
        .into_iter()
        .find_map(|event| match event {
            ServerEvent::SessionAccountChanged { reason, .. } => reason,
            _ => None,
        })
        .expect("notice");
    assert!(
        !reason.contains("uses the default") && reason.contains("this window uses claude-fox"),
        "notice contradicts the replacement pin: {reason}"
    );
}

/// A saved Claude account runs through its Claude Code instance by default, so
/// resuming a session pinned to it must also pin that instance; otherwise the
/// CLI silently falls back to its own default login.
#[tokio::test]
async fn resumed_claude_account_pin_selects_its_cli_instance() {
    let _sandbox = crate::auth::test_sandbox::AuthTestSandbox::new().expect("sandbox");
    struct RestoreBin(Option<std::ffi::OsString>);
    impl Drop for RestoreBin {
        fn drop(&mut self) {
            match self.0.take() {
                Some(value) => crate::env::set_var("JCODE_CLAUDE_CODE_BIN", value),
                None => crate::env::remove_var("JCODE_CLAUDE_CODE_BIN"),
            }
        }
    }
    let _bin = RestoreBin(jcode_env::var_os("JCODE_CLAUDE_CODE_BIN"));
    // Any existing file stands in for the `claude` binary; nothing spawns.
    crate::env::set_var("JCODE_CLAUDE_CODE_BIN", std::env::current_exe().unwrap());
    store_claude_accounts();
    let mut saved = Session::create(None, None);
    saved.account_pins.insert("claude".to_string(), fox_pin());
    saved.save_prepared().expect("persist session");

    let resume = |id: &str| {
        let provider = PinProvider::new(None);
        let provider_dyn: Arc<dyn Provider> = Arc::new(provider.clone());
        let mut agent = Agent::new(provider_dyn, Registry::empty());
        agent.restore_session(id).expect("resume");
        let pin = provider
            .pins
            .lock()
            .unwrap()
            .get(&AccountProviderKind::ClaudeCode)
            .cloned();
        pin.map(|pin| pin.label)
    };
    assert_eq!(resume(&saved.id).as_deref(), Some("claude-fox"));
    crate::config::Config::set_claude_account_native("claude-fox", true, None).unwrap();
    assert_eq!(
        resume(&saved.id),
        None,
        "a native-mode account keeps no CLI pin"
    );
}
