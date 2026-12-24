// Purpose: Check which account runs a turn that hit a subscription limit, and when.
// Invariants: A turn that did work is never sent again. An answered turn never runs again.
//! A turn that hits a subscription limit: another account takes it, unless it
//! already did work, and a turn that got its answer never runs again.
use super::*;
use crate::provider::RouteSelection;

const LIMIT: &str =
    "weekly limit reached; resets in 7h 53m. [account-usage-limit resets_at=4102444800]";

/// Two accounts of one provider.
#[derive(Clone)]
struct TwoAccounts {
    claude_code: bool,
    account: StdArc<StdMutex<String>>,
}

#[async_trait::async_trait]
impl Provider for TwoAccounts {
    async fn complete(
        &self,
        _: &[Message],
        _: &[crate::message::ToolDefinition],
        _: &str,
        _: Option<&str>,
    ) -> Result<crate::provider::EventStream> {
        unimplemented!("TwoAccounts")
    }
    fn name(&self) -> &str {
        if self.claude_code {
            "Claude Code"
        } else {
            "OpenAI"
        }
    }
    fn model(&self) -> String {
        if self.claude_code {
            "claude-opus-5-5".into()
        } else {
            "gpt-5.4".into()
        }
    }
    fn active_resolved_credential(&self) -> Option<jcode_provider_core::ResolvedCredential> {
        Some(jcode_provider_core::ResolvedCredential::Oauth)
    }
    fn oauth_account_label(&self) -> Option<String> {
        (!self.claude_code).then(|| self.account.lock().unwrap().clone())
    }
    fn resolved_account_label(&self, _: crate::provider::AccountProviderKind) -> Option<String> {
        Some(self.account.lock().unwrap().clone())
    }
    fn model_routes(&self) -> Vec<crate::provider::ModelRoute> {
        let instances = self.claude_code.then(|| {
            let settings = crate::auth::claude_code::settings();
            crate::provider::claude_code_routes_for(&settings, |_| vec![self.model()])
        });
        ["openai-otter", "openai-fox"]
            .map(|label| crate::provider::ModelRoute {
                catalog_metadata: None,
                model: "gpt-5.4".into(),
                provider: "OpenAI".into(),
                api_method: format!("openai-oauth@{label}"),
                available: true,
                detail: String::new(),
                usage: None,
                cheapness: None,
            })
            .into_iter()
            .chain(instances.into_iter().flatten())
            .collect()
    }
    fn set_route_selection(&self, selection: &RouteSelection) -> Result<()> {
        if let jcode_provider_core::RuntimeKey::ClaudeCode {
            instance: Some(instance),
        } = &selection.runtime_key
        {
            *self.account.lock().unwrap() = instance.clone();
        }
        Ok(())
    }
    fn set_model(&self, route: &str) -> Result<()> {
        anyhow::ensure!(route == "openai-oauth@openai-fox:gpt-5.4", "{route}");
        *self.account.lock().unwrap() = "openai-fox".into();
        Ok(())
    }
    fn fork(&self) -> Arc<dyn Provider> {
        Arc::new(self.clone())
    }
}

/// An app whose submitted prompt runs on `account`.
fn two_account_app(claude_code: bool, account: &str) -> (App, StdArc<StdMutex<String>>) {
    let account = StdArc::new(StdMutex::new(account.to_string()));
    let provider: Arc<dyn Provider> = Arc::new(TwoAccounts {
        claude_code,
        account: account.clone(),
    });
    let rt = tokio::runtime::Runtime::new().unwrap();
    let registry = rt.block_on(crate::tool::Registry::new(provider.clone()));
    let mut app = App::new_for_test_harness(provider, registry);
    app.last_submitted_input = Some("finish the refactor".into());
    (app, account)
}

#[test]
fn local_claude_code_limit_moves_the_turn_to_another_account() {
    with_temp_jcode_home(|| {
        seed_failover_openai_accounts();
        write_test_config(
            "[provider.claude_code]\ndefault_instance = \"default\"\n\
             [[provider.claude_code.instances]]\nid = \"default\"\n\
             [[provider.claude_code.instances]]\nid = \"tui-spent\"\n\
             [[provider.claude_code.instances]]\nid = \"tui-ready\"\n",
        );
        crate::auth::account_pool::AccountPool {
            excluded: vec!["claude-code:default".into()],
            ..Default::default()
        }
        .save()
        .unwrap();
        let (mut app, account) = two_account_app(true, "tui-spent");

        app.handle_turn_error(format!("Claude Code (tui-spent) {LIMIT}"));
        assert_eq!(*account.lock().unwrap(), "tui-ready");
        assert!(app.pending_turn && app.turn_waits_to_run_again());
        assert!(app.rate_limit_reset.is_none());
        assert!(app.input.is_empty(), "the turn runs from the transcript");

        // No Claude Code account is left: hold the turn for the reset. Like the
        // daemon, never move it to another provider.
        app.pending_turn = false;
        app.handle_turn_error(format!("Claude Code (tui-ready) {LIMIT}"));
        assert!(app.pending_provider_failover.is_none());
        assert_eq!(*account.lock().unwrap(), "tui-ready");
        assert!(!app.pending_turn);
        assert!(app.rate_limit_reset.is_some());
    });
}

#[test]
fn local_usage_limit_switches_account_before_it_waits_for_the_reset() {
    with_temp_jcode_home(|| {
        write_test_config(
            "[provider]\ncross_provider_failover = \"countdown\"\nexhausted_usage_immediate_failover = false\n",
        );
        for cancel in [false, true] {
            seed_failover_openai_accounts();
            let (mut app, account) = two_account_app(false, "openai-otter");
            app.session.route_api_method = Some("openai-oauth@openai-otter".into());
            app.handle_turn_error(format!("OpenAI {LIMIT}"));
            assert!(app.rate_limit_reset.is_none(), "no wait while one is ready");
            assert!(app.turn_waits_to_run_again());
            let pending = app.pending_provider_failover.as_mut().expect("a switch");
            assert_eq!(
                pending.prompt.target_route.as_deref(),
                Some("openai-oauth@openai-fox:gpt-5.4")
            );
            pending.deadline = Instant::now() - Duration::from_secs(1);
            if cancel {
                app.cancel_pending_provider_failover("Provider auto-switch canceled");
                assert_eq!(app.input, "finish the refactor", "the prompt is not lost");
                assert!(!app.pending_turn);
            } else {
                app.maybe_progress_provider_failover_countdown();
                assert_eq!(*account.lock().unwrap(), "openai-fox");
                assert!(app.pending_turn);
                assert!(app.input.is_empty(), "the turn is not offered twice");
            }
            seed_failover_openai_accounts();
        }
    });
}

#[test]
fn usage_limit_after_work_never_runs_the_prompt_again_by_itself() {
    let error = format!(
        "{}: OpenAI {LIMIT}",
        crate::network_retry::INFERENCE_NO_REPLAY
    );
    with_temp_jcode_home(|| {
        write_test_config("[provider]\ncross_provider_failover = \"countdown\"\n");
        seed_failover_openai_accounts();
        let (mut app, account) = two_account_app(false, "openai-otter");
        app.session.route_api_method = Some("openai-oauth@openai-otter".into());
        app.handle_turn_error(error.clone());
        assert!(app.rate_limit_reset.is_none(), "no resend at the reset");
        assert!(app.pending_provider_failover.is_none() && !app.pending_turn);
        assert_eq!(*account.lock().unwrap(), "openai-otter");
        assert_eq!(app.input, "finish the refactor", "the user decides");
        seed_failover_openai_accounts();
    });

    let rt = tokio::runtime::Runtime::new().unwrap();
    let _guard = rt.enter();
    let mut remote = crate::tui::backend::RemoteConnection::dummy();
    let mut app = remote_turn();
    app.handle_server_event(remote_error(error), &mut remote);
    assert!(app.rate_limit_reset.is_none());
    assert!(app.rate_limit_pending_message.is_none());
    assert_eq!(app.input, "finish the refactor");

    // Work of earlier steps is saved: the turn goes on from there at the reset.
    let mut app = remote_turn();
    app.remote_turn_streamed_output = true;
    app.remote_provider_name = Some("openai".into());
    app.remote_resolved_credential = Some(jcode_provider_core::ResolvedCredential::Oauth);
    app.remote_provider_oauth_account_label = Some("openai-otter".into());
    app.handle_server_event(remote_error(format!("OpenAI {LIMIT}")), &mut remote);
    assert!(app.rate_limit_reset.is_some());
    let held = app.rate_limit_pending_message.as_ref().unwrap();
    assert!(held.content.is_empty() && held.is_system);
    assert!(held.system_reminder.is_some());
}

fn remote_turn() -> App {
    let mut app = create_test_app();
    app.is_remote = true;
    app.is_processing = true;
    app.current_message_id = Some(12);
    app.last_submitted_input = Some("finish the refactor".into());
    app.rate_limit_pending_message = Some(PendingRemoteMessage {
        jarvis_voice: false,
        content: "finish the refactor".into(),
        images: vec![],
        is_system: false,
        system_reminder: None,
        auto_retry: false,
        retry_attempts: 0,
        overload_attempts: 0,
        retry_at: None,
    });
    app
}

fn remote_error(message: String) -> crate::protocol::ServerEvent {
    crate::protocol::ServerEvent::Error {
        id: 12,
        message,
        retry_after_secs: Some(2400),
        server_resumes: false,
    }
}

/// Another turn, such as a finished background task, can run while a turn is
/// held. It answers the held prompt too, so the reset must not run it again.
#[test]
fn held_turn_answered_by_another_turn_is_not_run_again_at_the_reset() {
    let mut app = create_test_app();
    app.last_submitted_input = Some("finish the refactor".into());
    app.handle_turn_error(format!("OpenAI {LIMIT}"));
    assert!(app.rate_limit_reset.is_some());

    app.turn_succeeded();
    if app.rate_limit_reset.is_some() {
        app.rate_limit_reset = Some(Instant::now());
    }
    crate::tui::app::local::handle_tick(&mut app);
    assert!(!app.pending_turn, "the answered turn ran again");
    assert!(app.pending_fallback_offer.is_none());
}
