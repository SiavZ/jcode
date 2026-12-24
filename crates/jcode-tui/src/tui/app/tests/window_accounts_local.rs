// Purpose: Record per-window provider policies, restored pins and local failover movements with a mock provider.
// Invariants: Save actual account moves, clear obsolete failover homes and keep the account seeding helper visible to sibling suites.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/tests/window_accounts_local.rs
// ├── crates/jcode-app-core/src/tool/mod.rs
// ├── crates/jcode-base/src/auth/claude.rs
// ├── crates/jcode-base/src/protocol.rs
// ├── crates/jcode-base/src/session.rs
// ├── crates/jcode-message-types/src/conversation.rs
// ├── crates/jcode-message-types/src/tool_prompt_size.rs
// ├── crates/jcode-provider-core/src/account_pin.rs
// ├── crates/jcode-provider-core/src/failover.rs
// ├── crates/jcode-provider-core/src/provider.rs
// ├── crates/jcode-tui/src/tui/app/auth_types.rs
// ├── crates/jcode-tui/src/tui/app/input/submission.rs
// ├── crates/jcode-tui/src/tui/app/model_context_countdown.rs
// ├── crates/jcode-tui/src/tui/app/pending_actions.rs
// ├── crates/jcode-tui/src/tui/app/state_ui.rs
// ├── crates/jcode-tui/src/tui/app/tests/support_failover/part_01.rs
// ├── crates/jcode-tui/src/tui/app/tests/window_accounts_local/account_preview.rs
// ├── crates/jcode-tui/src/tui/app/tests/window_accounts_local/account_responses.rs
// ├── crates/jcode-tui/src/tui/app/tui_lifecycle_runtime_session.rs
// ├── crates/jcode-tui/src/tui/app/tui_lifecycle_startup.rs
// ├── crates/jcode-tui/src/tui/app/turn_fields.rs
// ├── crates/jcode-tui/src/tui/app/window_account.rs
// ├── crates/jcode-tui/src/tui/app/window_account/failover.rs
// ├── crates/jcode-tui/src/tui/app/window_account/local.rs
// ├── external: anyhow [test]
// ├── external: async_trait [test]
// ├── external: chrono [test]
// ├── external: std [test]
// └── external: tokio [test]
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/app/tests/window_accounts_local.rs
// ├── crates/jcode-tui/src/tui/app/tests/commands_accounts_02/accounts_overlay_regressions.rs
// ├── crates/jcode-tui/src/tui/app/tests/commands_accounts_02/accounts_persistent_workflow.rs
// ├── crates/jcode-tui/src/tui/app/tests/commands_accounts_02/part_01/account_overview.rs
// ├── crates/jcode-tui/src/tui/app/tests/window_accounts_local/account_preview.rs
// ├── crates/jcode-tui/src/tui/app/tests/window_accounts_local/account_responses.rs
// └── crates/jcode-tui/src/tui/app/tests_additional_tests.rs
// Per-window accounts in a local (standalone) TUI session: the provider must
// act on what the window shows (failover toggle, pins restored on resume).

/// Records `set_account_failover` and keeps its own pins, like the real
/// multi-provider.
#[derive(Clone, Default)]
struct AccountRecordingProvider {
    failover_calls: StdArc<StdMutex<Vec<Option<bool>>>>,
    pins: StdArc<
        StdMutex<
            std::collections::BTreeMap<
                jcode_provider_core::AccountProviderKind,
                jcode_provider_core::AccountPin,
            >,
        >,
    >,
    /// Failover homes; `return_account_home_if_reset` treats them as reset.
    homes: StdArc<
        StdMutex<
            std::collections::BTreeMap<
                jcode_provider_core::AccountProviderKind,
                jcode_provider_core::AccountPin,
            >,
        >,
    >,
}

#[async_trait::async_trait]
impl Provider for AccountRecordingProvider {
    async fn complete(
        &self,
        _messages: &[crate::message::Message],
        _tools: &[crate::message::ToolDefinition],
        _system: &str,
        _resume_session_id: Option<&str>,
    ) -> Result<crate::provider::EventStream> {
        unimplemented!("AccountRecordingProvider")
    }
    fn name(&self) -> &str {
        "claude"
    }
    fn fork(&self) -> Arc<dyn Provider> {
        Arc::new(self.clone())
    }
    fn account_pin(
        &self,
        kind: jcode_provider_core::AccountProviderKind,
    ) -> Option<jcode_provider_core::AccountPin> {
        self.pins.lock().unwrap().get(&kind).cloned()
    }
    fn set_account_pin(
        &self,
        kind: jcode_provider_core::AccountProviderKind,
        pin: Option<jcode_provider_core::AccountPin>,
    ) -> Result<()> {
        let mut pins = self.pins.lock().unwrap();
        match pin {
            Some(pin) => pins.insert(kind, pin),
            None => pins.remove(&kind),
        };
        Ok(())
    }
    fn set_account_failover(&self, enabled: Option<bool>) {
        self.failover_calls.lock().unwrap().push(enabled);
    }
    fn account_failover_home(
        &self,
        kind: jcode_provider_core::AccountProviderKind,
    ) -> Option<jcode_provider_core::AccountPin> {
        self.homes.lock().unwrap().get(&kind).cloned()
    }
    fn set_account_failover_home(
        &self,
        kind: jcode_provider_core::AccountProviderKind,
        home: Option<jcode_provider_core::AccountPin>,
    ) {
        let mut homes = self.homes.lock().unwrap();
        match home {
            Some(home) => homes.insert(kind, home),
            None => homes.remove(&kind),
        };
    }
    fn return_account_home_if_reset(&self) -> Vec<jcode_provider_core::AccountProviderKind> {
        let homes = std::mem::take(&mut *self.homes.lock().unwrap());
        let mut pins = self.pins.lock().unwrap();
        homes
            .into_iter()
            .map(|(kind, home)| {
                pins.insert(kind, home);
                kind
            })
            .collect()
    }
}

fn account_recording_app() -> (App, AccountRecordingProvider) {
    let provider = AccountRecordingProvider::default();
    let provider_dyn: Arc<dyn Provider> = Arc::new(provider.clone());
    let rt = tokio::runtime::Runtime::new().unwrap();
    let registry = rt.block_on(crate::tool::Registry::new(provider_dyn.clone()));
    let mut app = App::new_for_test_harness(provider_dyn, registry);
    app.queue_mode = false;
    (app, provider)
}

/// Greptile "Local toggle misses provider": `/accounts failover on|off` in a
/// local session must reach the provider, not only the display.
#[test]
fn local_account_failover_toggle_reaches_provider() {
    with_temp_jcode_home(|| {
        let (mut app, provider) = account_recording_app();
        let rt = tokio::runtime::Runtime::new().unwrap();
        rt.block_on(async {
            app.input = "/accounts failover off".to_string();
            app.submit_input();
            app.input = "/accounts failover on".to_string();
            app.submit_input();
            app.input = "/accounts failover default".to_string();
            app.submit_input();
        });
        assert_eq!(
            *provider.failover_calls.lock().unwrap(),
            vec![Some(false), Some(true), None],
            "every toggle must be applied to the provider"
        );
        assert_eq!(app.session.account_failover, None);
    });
}

/// Resuming a local session applies its saved failover toggle and pin to the
/// provider.
#[test]
fn local_resume_applies_account_failover_and_pin() {
    with_temp_jcode_home(|| {
        crate::auth::claude::upsert_account(crate::auth::claude::AnthropicAccount {
            record_id: None,
            label: String::new(),
            access: "access-a".to_string(),
            refresh: "refresh-a".to_string(),
            expires: chrono::Utc::now().timestamp_millis() + 3_600_000,
            email: Some("a@example.com".to_string()),
            subscription_type: None,
            scopes: Vec::new(),
        })
        .unwrap();
        let second = crate::auth::claude::upsert_account(crate::auth::claude::AnthropicAccount {
            record_id: None,
            label: String::new(),
            access: "access-b".to_string(),
            refresh: "refresh-b".to_string(),
            expires: chrono::Utc::now().timestamp_millis() + 3_600_000,
            email: Some("b@example.com".to_string()),
            subscription_type: None,
            scopes: Vec::new(),
        })
        .unwrap();
        let mut saved = crate::session::Session::create(None, None);
        saved.account_failover = Some(false);
        saved.account_pins.insert(
            "claude".to_string(),
            jcode_provider_core::AccountPin::new(&second, Some("b@example.com".to_string())),
        );
        saved.save_prepared().unwrap();

        let (mut app, provider) = account_recording_app();
        app.restore_session(&saved.id);
        assert_eq!(
            provider.failover_calls.lock().unwrap().last().copied(),
            Some(Some(false)),
            "the saved toggle must reach the provider"
        );
        assert_eq!(
            provider
                .pins
                .lock()
                .unwrap()
                .get(&jcode_provider_core::AccountProviderKind::Claude)
                .map(|pin| pin.label.clone()),
            Some(second.clone())
        );
        cleanup_reload_context_file(&saved.id);
    });
}

fn claude_window(label: &str, pinned: bool) -> crate::protocol::SessionAccountInfo {
    crate::protocol::SessionAccountInfo {
        provider: "claude".to_string(),
        label: Some(label.to_string()),
        pinned,
        is_default: !pinned,
    }, home: None,}
        provider: "claude".to_string(),
        label: Some(label.to_string()),
        pinned,
        is_default: !pinned, home: None,}
}

pub(super) fn store_two_claude_accounts() -> (String, String) {
    let account = |n: &str| crate::auth::claude::AnthropicAccount {
        record_id: None,
        label: String::new(),
        access: format!("access-{n}"),
        refresh: format!("refresh-{n}"),
        expires: chrono::Utc::now().timestamp_millis() + 3_600_000,
        email: Some(format!("{n}@example.com")),
        subscription_type: None,
        scopes: Vec::new(),
    };
    let first = crate::auth::claude::upsert_account(account("first")).unwrap();
    let second = crate::auth::claude::upsert_account(account("second")).unwrap();
    (first, second)
}

/// Greptile "Local account moves are lost": a failover during a local turn
/// must be saved to the session and announced, like the server agent does.
#[test]
fn local_turn_saves_failover_move() {
    with_temp_jcode_home(|| {
        let (mut app, provider) = account_recording_app();
        let kind = jcode_provider_core::AccountProviderKind::Claude;
        let owl = jcode_provider_core::AccountPin::new("claude-owl", None);
        provider.pins.lock().unwrap().insert(kind, owl.clone());
        app.session.account_pins.insert("claude".to_string(), owl);
        app.replace_window_accounts(vec![claude_window("claude-owl", true)]);
        app.session.save_prepared().unwrap();
        let rt = tokio::runtime::Runtime::new().unwrap();
        rt.block_on(async {
            let observed = app.local_account_turn_start();
            // The provider fails over mid-turn.
            provider.pins.lock().unwrap().insert(
                kind,
                jcode_provider_core::AccountPin::new("claude-otter", None),
            );
            app.local_account_turn_end(observed);
        });
        assert_eq!(
            app.session
                .account_pins
                .get("claude")
                .map(|p| p.label.as_str()),
            Some("claude-otter"),
            "local failover move was not saved to the session"
        );
        let saved = crate::session::Session::load(&app.session.id).unwrap();
        assert_eq!(
            saved.account_pins.get("claude").map(|p| p.label.as_str()),
            Some("claude-otter")
        );
        assert!(
            app.display_messages()
                .iter()
                .any(|m| m.content.contains("moved from claude-owl to claude-otter")),
            "local failover move was not announced"
        );
        assert_eq!(
            app.window_account_label("claude").as_deref(),
            Some("claude-otter")
        );
    });
}

/// Greptile r3 "Manual choice gets undone": after a local failover owl ->
/// otter, a manual switch to fox must also clear the provider's return-home
/// target, so owl's reset does not move the window back.
#[test]
fn local_manual_choice_clears_provider_failover_home() {
    with_temp_jcode_home(|| {
        let (_first, fox) = store_two_claude_accounts();
        let (mut app, provider) = account_recording_app();
        let kind = jcode_provider_core::AccountProviderKind::Claude;
        let owl = jcode_provider_core::AccountPin::new("claude-owl", None);
        provider.pins.lock().unwrap().insert(kind, owl.clone());
        app.session
            .account_pins
            .insert("claude".to_string(), owl.clone());
        app.replace_window_accounts(vec![claude_window("claude-owl", true)]);
        app.session.save_prepared().unwrap();
        let rt = tokio::runtime::Runtime::new().unwrap();
        rt.block_on(async {
            let observed = app.local_account_turn_start();
            // Failover owl -> otter, remembering owl as home.
            provider.pins.lock().unwrap().insert(
                kind,
                jcode_provider_core::AccountPin::new("claude-otter", None),
            );
            provider.homes.lock().unwrap().insert(kind, owl.clone());
            app.local_account_turn_end(observed);
            // The user picks fox by hand.
            app.execute_window_account_command_local(super::auth::AccountCommand::UseInWindow {
                provider_id: "claude".to_string(),
                label: fox.clone(),
            });
            // owl resets; next local turn.
            let observed = app.local_account_turn_start();
            app.local_account_turn_end(observed);
        });
        assert_eq!(
            provider
                .pins
                .lock()
                .unwrap()
                .get(&kind)
                .map(|p| p.label.clone()),
            Some(fox.clone()),
            "manual choice undone: provider returned home to owl"
        );
        let saved = crate::session::Session::load(&app.session.id).unwrap();
        assert_eq!(
            saved.account_pins.get("claude").map(|p| p.label.clone()),
            Some(fox.clone()),
            "manual choice undone: saved move back to owl"
        );
        assert_eq!(app.window_account_label("claude"), Some(fox));
    });
}

/// Turning same-provider account failover off during a countdown cancels a
/// pending move to another account of the same provider; the window keeps
/// its account until the user switches by hand.
#[test]
fn window_policy_off_cancels_same_provider_countdown() {
    with_temp_jcode_home(|| {
        let (mut app, _provider) = account_recording_app();
        let rt = tokio::runtime::Runtime::new().unwrap();
        let target = "claude-oauth@backup:claude-opus-5-5";
        assert!(app.window_allows_automatic_switch(target));
        rt.block_on(async {
            app.input = "/accounts failover off".to_string();
            app.submit_input();
        });
        assert!(!app.window_allows_automatic_switch(target));
        // Cross-provider moves keep their own consent.
        assert!(app.window_allows_automatic_switch("openai-oauth@b:gpt-6.1-sol"));
        app.pending_provider_failover = Some(crate::tui::app::PendingProviderFailover {
            prompt: crate::provider::ProviderFailoverPrompt {
                from_provider: "claude".into(),
                from_label: "Claude (work)".into(),
                to_provider: "claude".into(),
                to_label: "Claude (backup)".into(),
                target_route: Some(target.into()),
                reason: "usage limit".into(),
                estimated_input_chars: 0,
                estimated_input_tokens: 0,
            },
            deadline: Instant::now(),
            remote_resend: None,
        });
        assert!(app.maybe_progress_provider_failover_countdown());
        assert!(app.pending_provider_failover.is_none());
        assert!(!app.pending_turn, "no automatic resend");
        assert!(
            app.display_messages
                .iter()
                .any(|message| message.content.starts_with("Auto-switch canceled"))
        );
    });
}

/// A remote window defers to the server until it has set the policy itself.
#[test]
fn remote_window_policy_defers_to_server_until_known() {
    let mut app = create_test_app();
    app.is_remote = true;
    app.remote_provider_name = Some("Claude".into());
    app.session.account_failover = Some(false);
    let target = "claude-oauth@backup:claude-opus-5-5";
    assert!(app.window_allows_automatic_switch(target));
    app.window_account_failover = Some(false);
    assert!(!app.window_allows_automatic_switch(target));
}

#[path = "window_accounts_local/account_preview.rs"]
mod account_preview;
#[path = "window_accounts_local/account_responses.rs"]
mod account_responses;
