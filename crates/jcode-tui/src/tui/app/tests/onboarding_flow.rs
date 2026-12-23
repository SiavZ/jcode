// Purpose: Drive entry, model selection, continuation and recent-project review with a recording provider.
// Invariants: Respect explicit defaults and leave startup and remote review in a usable state.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/tests/onboarding_flow.rs
// ├── crates/jcode-base/src/config.rs
// ├── crates/jcode-env/src/lib.rs
// ├── crates/jcode-message-types/src/conversation.rs
// ├── crates/jcode-message-types/src/tool_prompt_size.rs
// ├── crates/jcode-provider-core/src/model_catalog.rs
// ├── crates/jcode-provider-core/src/models.rs
// ├── crates/jcode-provider-core/src/provider.rs
// ├── crates/jcode-provider-metadata/src/catalog.rs
// ├── crates/jcode-provider-metadata/src/types.rs
// ├── crates/jcode-tui/src/tui/app.rs
// ├── crates/jcode-tui/src/tui/app/auth/activation.rs
// ├── crates/jcode-tui/src/tui/app/auth/providers.rs
// ├── crates/jcode-tui/src/tui/app/onboarding_flow.rs
// ├── crates/jcode-tui/src/tui/app/onboarding_flow_control.rs
// ├── crates/jcode-tui/src/tui/app/onboarding_flow_control/navigation.rs
// ├── crates/jcode-tui/src/tui/app/onboarding_flow_control/projects.rs
// ├── crates/jcode-tui/src/tui/app/onboarding_flow_control/startup.rs
// ├── crates/jcode-tui/src/tui/app/runtime_types.rs
// ├── crates/jcode-tui/src/tui/app/state_ui.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_input_helpers.rs
// ├── crates/jcode-tui/src/tui/app/tests/onboarding_flow/import_recovery.rs
// ├── crates/jcode-tui/src/tui/app/tests/onboarding_flow/login_choices.rs
// ├── crates/jcode-tui/src/tui/app/tests/onboarding_flow/onboarding_liveness.rs
// ├── crates/jcode-tui/src/tui/app/tests/onboarding_flow/startup_validation.rs
// ├── crates/jcode-tui/src/tui/app/tests/onboarding_flow_helpers_01.rs
// ├── crates/jcode-tui/src/tui/app/tests/onboarding_flow_telemetry.rs
// ├── crates/jcode-tui/src/tui/app/tests/onboarding_quality_first_fixture.rs
// ├── crates/jcode-tui/src/tui/app/tests/onboarding_recent_project_tests.rs
// ├── crates/jcode-tui/src/tui/app/tests/support_failover/part_01.rs
// ├── crates/jcode-tui/src/tui/render_state.rs
// ├── crates/jcode-tui/src/tui/session_picker/access.rs
// ├── external: async_trait [test]
// ├── external: crossterm [test]
// └── external: std [test]
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/app/tests/onboarding_flow.rs
// ├── crates/jcode-tui/src/tui/app/tests.rs
// ├── crates/jcode-tui/src/tui/app/tests/onboarding_flow_telemetry.rs
// ├── crates/jcode-tui/src/tui/app/tests/onboarding_quality_first_fixture.rs
// └── crates/jcode-tui/src/tui/app/tests/onboarding_recent_project_tests.rs
// Integration tests for the first-run onboarding flow control logic.

use super::onboarding_flow::{ExternalCli, OnboardingFlow, OnboardingPhase};

#[test]
fn should_select_native_copilot_login_for_configured_enterprise() {
    let provider =
        super::onboarding_flow::onboarding_login_provider_for_host(Some("example.ghe.com"));
    assert_eq!(
        provider.target,
        crate::provider_catalog::LoginProviderTarget::Copilot
    );
}

#[test]
fn should_preserve_public_setup_default_without_enterprise() {
    let provider = super::onboarding_flow::onboarding_login_provider_for_host(None);
    assert_eq!(
        provider.target,
        crate::provider_catalog::OPENAI_LOGIN_PROVIDER.target
    );
}

#[derive(Clone)]
struct QualityFirstOpenAiProvider {
    model: std::sync::Arc<std::sync::RwLock<String>>,
}

#[async_trait::async_trait]
impl Provider for QualityFirstOpenAiProvider {
    async fn complete(
        &self,
        _messages: &[Message],
        _tools: &[crate::message::ToolDefinition],
        _system: &str,
        _resume_session_id: Option<&str>,
    ) -> Result<crate::provider::EventStream> {
        unimplemented!("QualityFirstOpenAiProvider")
    }

    fn name(&self) -> &str {
        "OpenAI"
    }

    fn model(&self) -> String {
        self.model.read().unwrap().clone()
    }

    fn model_routes(&self) -> Vec<crate::provider::ModelRoute> {
        vec![
            crate::provider::ModelRoute {
                catalog_metadata: None,
                model: jcode_provider_core::DEFAULT_CLAUDE_MODEL.to_string(),
                provider: "Anthropic".to_string(),
                api_method: "claude-oauth".to_string(),
                available: true,
                detail: String::new(),
                usage: None,
                cheapness: None,
            },
            crate::provider::ModelRoute {
                catalog_metadata: None,
                model: "gpt-5.1".to_string(),
                provider: "OpenAI".to_string(),
                api_method: "openai-api-key".to_string(),
                available: true,
                detail: String::new(),
                usage: None,
                cheapness: None,
            },
            crate::provider::ModelRoute {
                catalog_metadata: None,
                model: jcode_provider_core::DEFAULT_OPENAI_MODEL.to_string(),
                provider: "OpenAI".to_string(),
                api_method: "openai-api-key".to_string(),
                available: true,
                detail: String::new(),
                usage: None,
                cheapness: None,
            },
        ]
    }

    fn set_model(&self, model: &str) -> Result<()> {
        let bare = model.rsplit_once(':').map_or(model, |(_, bare)| bare);
        *self.model.write().unwrap() = bare.to_string();
        Ok(())
    }

    fn fork(&self) -> Arc<dyn Provider> {
        Arc::new(self.clone())
    }
}

include!("onboarding_quality_first_fixture.rs");

fn onboarding_test_app() -> App {
    let mut app = create_test_app();
    // Force the flow on regardless of the on-disk new-user heuristic.
    app.onboarding_flow = Some(OnboardingFlow::begin());
    app
}

#[test]
fn direct_api_key_login_does_not_advertise_a_static_model_default() {
    let mut app = create_test_app();

    app.start_login_provider(
        crate::provider_catalog::resolve_login_provider("openai-api")
            .expect("OpenAI API provider descriptor"),
    );
    let openai_prompt = &app
        .display_messages()
        .last()
        .expect("missing OpenAI API key prompt")
        .content;
    assert!(openai_prompt.contains("OpenAI API Key"));
    assert!(openai_prompt.contains("Paste your API key below"));
    assert!(!openai_prompt.contains("Default model:"));
    assert!(!openai_prompt.contains("Suggested default model:"));

    app.start_login_provider(
        crate::provider_catalog::resolve_login_provider("anthropic-api")
            .expect("Anthropic API provider descriptor"),
    );
    let anthropic_prompt = &app
        .display_messages()
        .last()
        .expect("missing Anthropic API key prompt")
        .content;
    assert!(anthropic_prompt.contains("Anthropic API Key"));
    assert!(anthropic_prompt.contains("Paste your API key below"));
    assert!(!anthropic_prompt.contains("Default model:"));
    assert!(!anthropic_prompt.contains("Suggested default model:"));
}

#[test]
fn onboarding_strongest_model_only_runs_without_explicit_defaults() {
    with_temp_jcode_home(|| {
        let previous_explicit = jcode_env::var_os("JCODE_INITIAL_PROVIDER_EXPLICIT");
        crate::env::remove_var("JCODE_INITIAL_PROVIDER_EXPLICIT");

        let mut app = onboarding_test_app();
        assert!(app.onboarding_should_prefer_strongest_model());

        let mut config = crate::config::Config::load();
        config.provider.default_model = Some("claude-fable-5".to_string());
        config.save().expect("save explicit model default");
        assert!(!app.onboarding_should_prefer_strongest_model());

        config.provider.default_model = None;
        config.provider.default_provider = Some("openai".to_string());
        config.save().expect("save explicit provider default");
        assert!(!app.onboarding_should_prefer_strongest_model());

        config.provider.default_provider = None;
        config.save().expect("clear explicit defaults");
        crate::env::set_var("JCODE_INITIAL_PROVIDER_EXPLICIT", "1");
        assert!(!app.onboarding_should_prefer_strongest_model());

        app.onboarding_auto_model_selection_active
            .store(true, std::sync::atomic::Ordering::Release);
        app.onboarding_finish();
        assert!(
            !app.onboarding_auto_model_selection_active
                .load(std::sync::atomic::Ordering::Acquire),
            "finishing onboarding must cancel a delayed catalog selection"
        );

        if let Some(value) = previous_explicit {
            crate::env::set_var("JCODE_INITIAL_PROVIDER_EXPLICIT", value);
        } else {
            crate::env::remove_var("JCODE_INITIAL_PROVIDER_EXPLICIT");
        }
    });
}

#[test]
fn onboarding_begins_and_advances_past_model_select() {
    let mut app = create_test_app();
    app.onboarding_flow = None;
    app.begin_onboarding_flow();
    // `begin_onboarding_flow` immediately advances past the legacy ModelSelect
    // phase into the action-only start choice.
    assert!(matches!(
        app.onboarding_phase(),
        Some(OnboardingPhase::StartChoice { .. })
    ));
    // begin is idempotent: a second call does not reset the phase.
    app.begin_onboarding_flow();
    assert!(matches!(
        app.onboarding_phase(),
        Some(OnboardingPhase::StartChoice { .. })
    ));
}

#[test]
fn onboarding_can_begin_at_login_phase() {
    let mut app = create_test_app();
    app.onboarding_flow = None;
    app.begin_onboarding_flow_at_login();
    assert!(matches!(
        app.onboarding_phase(),
        Some(OnboardingPhase::Login { .. }) | Some(OnboardingPhase::LoginOpenAi { .. })
    ));
    // begin_at_login is idempotent: a second call does not reset the phase.
    if let Some(flow) = app.onboarding_flow.as_mut() {
        flow.phase = OnboardingPhase::Suggestions;
    }
    app.begin_onboarding_flow_at_login();
    assert!(matches!(
        app.onboarding_phase(),
        Some(OnboardingPhase::Suggestions)
    ));
}

#[test]
fn answering_no_on_continue_prompt_lands_on_regular_session() {
    with_temp_jcode_home(|| {
        let mut app = onboarding_test_app();
        if let Some(flow) = app.onboarding_flow.as_mut() {
            flow.phase = OnboardingPhase::ContinuePrompt {
                cli: ExternalCli::Codex,
                yes_highlighted: true,
                shown_at: std::time::Instant::now(),
            };
        }
        app.onboarding_answer_continue(false);
        // "No" lands on the regular new-session screen: no starter prompts.
        // The only welcome body left is the unauthenticated "log in" hint,
        // which appears on hosts without credentials (CI runners).
        assert!(!app.onboarding_flow_active());
        assert!(
            app.suggestion_prompts()
                .iter()
                .all(|(_, prompt)| prompt == "/login"),
            "{:?}",
            app.suggestion_prompts()
        );
        // No session picker overlay opened on the "No" path.
        assert!(app.session_picker_overlay.is_none());
    });
}

#[test]
fn continue_prompt_key_y_consumes_and_advances() {
    with_temp_jcode_home(|| {
        let mut app = onboarding_test_app();
        if let Some(flow) = app.onboarding_flow.as_mut() {
            flow.phase = OnboardingPhase::ContinuePrompt {
                cli: ExternalCli::ClaudeCode,
                yes_highlighted: true,
                shown_at: std::time::Instant::now(),
            };
        }
        // 'Y' is consumed by the onboarding handler.
        assert!(app.handle_onboarding_continue_prompt_key(KeyCode::Char('Y')));
        // It either opened the picker (StartChoice) or fell back depending on
        // whether transcripts exist in the temp home; either way it leaves
        // ContinuePrompt.
        assert!(!matches!(
            app.onboarding_phase(),
            Some(OnboardingPhase::ContinuePrompt { .. })
        ));
    });
}

#[test]
fn continue_prompt_key_ignored_when_not_in_phase() {
    let mut app = create_test_app();
    app.onboarding_flow = None;
    assert!(!app.handle_onboarding_continue_prompt_key(KeyCode::Char('y')));
}

#[test]
fn onboarding_start_choice_is_action_only_and_defaults_to_review() {
    let mut app = onboarding_test_app();
    if let Some(flow) = app.onboarding_flow.as_mut() {
        flow.phase = OnboardingPhase::ModelSelect;
    }

    app.onboarding_after_model_select();

    assert!(matches!(
        app.onboarding_phase(),
        Some(OnboardingPhase::StartChoice { .. })
    ));
    assert_eq!(app.session_picker_mode, SessionPickerMode::Onboarding);
    let picker = app
        .session_picker_overlay
        .as_ref()
        .expect("start choice picker")
        .borrow();
    assert_eq!(picker.visible_session_count(), 0);
    assert!(picker.onboarding_review_recent_project_highlighted());
    assert!(!picker.onboarding_start_new_highlighted());
    drop(picker);
    let phase = app.onboarding_phase().cloned();
    app.handle_key(KeyCode::Esc, KeyModifiers::NONE).unwrap();
    assert_eq!(app.onboarding_phase(), phase.as_ref());
    assert!(app.session_picker_overlay.is_some());
}

include!("onboarding_recent_project_tests.rs");

#[test]
fn starting_recent_project_review_queues_remote_turn_without_stuck_sending() {
    let mut app = onboarding_test_app();
    app.is_remote = true;
    let repository = app
        .onboarding_recent_project_path()
        .expect("remote session should provide its working directory");
    let expected = App::onboarding_recent_project_review_prompt(&repository);

    app.onboarding_start_recent_project_review();

    assert!(!app.onboarding_flow_active());
    assert!(
        !app.pending_turn,
        "remote review must not set the local pending-turn flag"
    );
    assert!(
        !app.is_processing,
        "remote review must stay idle until the remote queue dispatches"
    );
    assert!(app.input.is_empty());
    assert_eq!(app.queued_messages, vec![expected]);
}

#[test]
fn recent_project_review_falls_back_cleanly_when_no_repo_is_known() {
    let mut app = onboarding_test_app();
    app.is_remote = true;
    app.session.working_dir = jcode_env::home_dir().map(|path| path.to_string_lossy().into_owned());

    app.onboarding_start_recent_project_review();

    assert!(!app.pending_turn);
    assert!(app.queued_messages.is_empty());
    assert!(!app.onboarding_flow_active());
    assert!(
        app.status_notice
            .as_ref()
            .is_some_and(|(notice, _)| { notice.contains("No active Git repository found") })
    );
}

include!("onboarding_flow_telemetry.rs");

include!("onboarding_flow_helpers_01.rs");

#[path = "onboarding_flow/import_recovery.rs"]
mod import_recovery;
#[path = "onboarding_flow/login_choices.rs"]
mod login_choices;
#[path = "onboarding_flow/onboarding_liveness.rs"]
mod onboarding_liveness;
#[path = "onboarding_flow/startup_validation.rs"]
mod startup_validation;
