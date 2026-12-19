// Purpose: Exercise pasted key entry through catalog activation, event handling and model selection.
// Invariants: Avoid degraded success notices and wrong-profile or duplicate generic routes after activation.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/tests/state_model_poke_03/cerebras_login.rs
// ├── crates/jcode-app-core/src/tool/mod.rs
// ├── crates/jcode-base/src/bus.rs
// ├── crates/jcode-base/src/config.rs
// ├── crates/jcode-base/src/provider_catalog.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-provider-core/src/provider.rs
// ├── crates/jcode-tui/src/tui/app/auth/completion.rs
// ├── crates/jcode-tui/src/tui/app/auth/login_input.rs
// ├── crates/jcode-tui/src/tui/app/auth/providers.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive/keys.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive_model_picker.rs
// ├── crates/jcode-tui/src/tui/app/local.rs
// ├── crates/jcode-tui/src/tui/app/tests/state_model_poke_03.rs
// ├── crates/jcode-tui/src/tui/app/tests/support_failover/part_01/provider_fixtures.rs
// ├── crates/jcode-tui/src/tui/app/tests/support_failover/part_01/test_environment.rs
// ├── crates/jcode-tui/src/tui/app/tui_lifecycle_startup.rs
// ├── crates/jcode-tui/src/tui/app/turn_fields.rs
// ├── crates/jcode-tui/src/tui/inline_picker.rs
// ├── crates/jcode-tui/src/tui/ui.rs
// ├── external: crossterm [test]
// ├── external: std [test]
// └── external: tokio [test]
use super::*;

#[test]
fn test_tui_cerebras_paste_key_lifecycle_has_no_degraded_success_messages() {
    let _env_lock = crate::storage::lock_test_env();
    let _guard = AzureLoginEnvGuard::save(&[
        "CEREBRAS_API_KEY",
        "JCODE_OPENROUTER_API_BASE",
        "JCODE_OPENROUTER_API_KEY_NAME",
        "JCODE_OPENROUTER_ENV_FILE",
        "JCODE_OPENROUTER_CACHE_NAMESPACE",
        "JCODE_OPENROUTER_PROVIDER_FEATURES",
        "JCODE_OPENROUTER_MODEL_CATALOG",
        "JCODE_OPENROUTER_AUTH_HEADER",
        "JCODE_OPENROUTER_DYNAMIC_BEARER_PROVIDER",
        "JCODE_RUNTIME_PROVIDER",
        "JCODE_ACTIVE_PROVIDER",
        "JCODE_INITIAL_PROVIDER_EXPLICIT",
    ]);
    ensure_test_jcode_home_if_unset();
    clear_persisted_test_ui_state();
    crate::tui::ui::clear_test_render_state_for_tests();

    let fake_provider = AuthUxStateSpaceProvider {
        authed: StdArc::new(AtomicBool::new(false)),
        refreshes: StdArc::new(AtomicUsize::new(0)),
        model: StdArc::new(StdMutex::new("gpt-5.5".to_string())),
        set_model_requests: StdArc::new(StdMutex::new(Vec::new())),
        provider_id: "cerebras",
        provider_label: "Cerebras",
        models: &["qwen-3-235b-a22b-instruct-2507", "llama3.1-8b"],
        include_wrong_profile_first: true,
        include_generic_profile_duplicate: true,
    };
    let refreshes = fake_provider.refreshes.clone();
    let set_model_requests = fake_provider.set_model_requests.clone();
    let provider: Arc<dyn Provider> = Arc::new(fake_provider);
    let rt = tokio::runtime::Runtime::new().unwrap();
    let registry = rt.block_on(crate::tool::Registry::new(provider.clone()));
    let mut app = App::new_for_test_harness(provider, registry);
    app.queue_mode = false;
    app.diff_mode = crate::config::DiffDisplayMode::Inline;

    let mut bus_rx = crate::bus::Bus::global().subscribe();
    while bus_rx.try_recv().is_ok() {}

    app.start_login_provider(
        crate::provider_catalog::resolve_login_provider("cerebras")
            .expect("Cerebras login provider"),
    );

    let prompt = app
        .display_messages
        .last()
        .expect("login prompt")
        .content
        .clone();
    assert!(prompt.contains("Cerebras API Key"), "{prompt}");
    assert!(prompt.contains("Default model: gpt-oss-120b"), "{prompt}");
    assert!(prompt.contains("Paste your API key below"), "{prompt}");

    let pending = app
        .pending_login
        .take()
        .expect("pending Cerebras key login");
    let _runtime_guard = rt.enter();
    app.handle_login_input(pending, "test-cerebras-key".to_string());

    let mut saw_saved = false;
    let mut saw_catalog_started = false;
    let mut saw_activation = false;
    let mut saw_catalog_ready = false;
    let mut login_success_events = 0;
    let mut login_failure_events = 0;
    let mut catalog_warning_events = 0;
    let mut activation_events = 0;
    rt.block_on(async {
        while !(saw_saved && saw_catalog_started && saw_activation && saw_catalog_ready) {
            match tokio::time::timeout(Duration::from_secs(2), bus_rx.recv()).await {
                Ok(Ok(crate::bus::BusEvent::LoginCompleted(login))) => {
                    if login.success {
                        login_success_events += 1;
                    } else {
                        login_failure_events += 1;
                    }
                    assert!(login.success, "unexpected failed login event: {login:?}");
                    assert_eq!(login.provider, "Cerebras");
                    assert!(login.message.contains("Cerebras API key saved."));
                    let expected_path = crate::storage::app_config_dir()
                        .unwrap()
                        .join("cerebras.env");
                    assert!(
                        expected_path.exists(),
                        "expected saved key file at {}",
                        expected_path.display()
                    );
                    assert!(login.message.contains("Fetching models now."));
                    assert!(!login.message.contains("did not switch models"));
                    app.handle_login_completed(login);
                    saw_saved = true;
                }
                Ok(Ok(crate::bus::BusEvent::UiActivity(activity))) => {
                    if activity.message.contains("Auth Model Catalog Warning") {
                        catalog_warning_events += 1;
                    }
                    assert!(
                        !activity.message.contains("Auth Model Catalog Warning"),
                        "unexpected warning activity: {}",
                        activity.message
                    );
                    assert!(
                        !activity.message.contains("did not switch models"),
                        "unexpected degraded activity: {}",
                        activity.message
                    );
                    if activity.message.contains("Model Discovery Started") {
                        saw_catalog_started = true;
                    }
                    super::super::local::handle_bus_event(
                        &mut app,
                        Ok(crate::bus::BusEvent::UiActivity(activity)),
                    );
                }
                Ok(Ok(event @ crate::bus::BusEvent::ProviderModelActivated { .. })) => {
                    activation_events += 1;
                    if let crate::bus::BusEvent::ProviderModelActivated {
                        model,
                        provider_key,
                        message,
                        ..
                    } = &event
                    {
                        assert_eq!(model, "qwen-3-235b-a22b-instruct-2507");
                        assert_eq!(provider_key.as_deref(), Some("cerebras"));
                        assert!(message.contains("Cerebras is ready."), "{message}");
                        assert!(!message.contains("wrong-profile-first"), "{message}");
                    }
                    super::super::local::handle_bus_event(&mut app, Ok(event));
                    saw_activation = true;
                }
                Ok(Ok(event @ crate::bus::BusEvent::AuthCatalogRefreshReady)) => {
                    super::super::local::handle_bus_event(&mut app, Ok(event));
                    saw_catalog_ready = true;
                }
                Ok(Ok(_)) => {}
                other => panic!("expected local Cerebras auth lifecycle event, got {other:?}"),
            }
        }
    });

    while let Ok(event) = bus_rx.try_recv() {
        match event {
            crate::bus::BusEvent::LoginCompleted(login) => {
                if login.success {
                    login_success_events += 1;
                } else {
                    panic!("late failed login event after successful auth: {login:?}");
                }
            }
            crate::bus::BusEvent::UiActivity(activity) => {
                if activity.message.contains("Auth Model Catalog Warning") {
                    panic!(
                        "late warning activity after successful auth: {}",
                        activity.message
                    );
                }
                assert!(
                    !activity.message.contains("did not switch models"),
                    "late degraded activity after successful auth: {}",
                    activity.message
                );
            }
            crate::bus::BusEvent::ProviderModelActivated {
                model,
                provider_key,
                message,
                ..
            } => {
                activation_events += 1;
                assert_eq!(model, "qwen-3-235b-a22b-instruct-2507");
                assert_eq!(provider_key.as_deref(), Some("cerebras"));
                assert!(message.contains("Cerebras is ready."), "{message}");
            }
            event @ crate::bus::BusEvent::AuthCatalogRefreshReady => {
                super::super::local::handle_bus_event(&mut app, Ok(event));
            }
            _ => {}
        }
    }

    assert_eq!(refreshes.load(Ordering::SeqCst), 1);
    assert_eq!(
        login_success_events, 1,
        "expected exactly one successful login event"
    );
    assert_eq!(
        login_failure_events, 0,
        "happy auth must not publish failed login events"
    );
    assert_eq!(
        catalog_warning_events, 0,
        "happy auth must not publish catalog warnings"
    );
    assert_eq!(
        activation_events, 1,
        "expected exactly one provider activation event"
    );
    assert_eq!(
        app.session.model.as_deref(),
        Some("qwen-3-235b-a22b-instruct-2507")
    );
    assert_eq!(app.session.provider_key.as_deref(), Some("cerebras"));
    assert_eq!(
        set_model_requests.lock().unwrap().as_slice(),
        ["cerebras:qwen-3-235b-a22b-instruct-2507"],
        "post-login activation must preserve the authenticated Cerebras route instead of switching a bare model"
    );
    let transcript = app
        .display_messages
        .iter()
        .map(|message| message.content.as_str())
        .collect::<Vec<_>>()
        .join("\n\n");
    for forbidden in [
        "Auth Model Catalog Warning",
        "did not switch models",
        "contained no selectable",
        "Saved the API key and fetched the model catalog, but",
        "Login: Cerebras failed",
        "wrong-profile-first",
    ] {
        assert!(
            !transcript.contains(forbidden),
            "transcript contained forbidden degraded-success marker `{forbidden}`:\n{transcript}"
        );
    }

    set_model_requests.lock().unwrap().clear();
    app.open_model_picker();
    wait_for_model_picker_load(&mut app);
    let picker = app
        .inline_interactive_state
        .as_ref()
        .expect("model picker should open after Cerebras auth");
    let qwen_entry = picker
        .entries
        .iter()
        .find(|entry| entry.name == "qwen-3-235b-a22b-instruct-2507")
        .expect("selected Cerebras model should be visible in /model");
    assert_eq!(
        picker
            .entries
            .iter()
            .filter(|entry| entry.name == "qwen-3-235b-a22b-instruct-2507")
            .count(),
        1,
        "Cerebras model picker should not show duplicate rows for the selected model"
    );
    assert!(qwen_entry.options.iter().any(|route| {
        route.provider == "Cerebras"
            && route.api_method == "openai-compatible:cerebras"
            && route.available
    }));
    assert!(
        !qwen_entry
            .options
            .iter()
            .any(|route| route.api_method == "openai-compatible"),
        "generic direct route should be de-duplicated in favor of the Cerebras profile route"
    );
    let llama_idx = picker
        .entries
        .iter()
        .position(|entry| entry.name == "llama3.1-8b")
        .expect("alternate Cerebras model should be visible in /model");
    let llama_entry = &picker.entries[llama_idx];
    assert_eq!(
        picker
            .entries
            .iter()
            .filter(|entry| entry.name == "llama3.1-8b")
            .count(),
        1,
        "Cerebras model picker should not show duplicate rows for alternate models"
    );
    assert!(llama_entry.options.iter().any(|route| {
        route.provider == "Cerebras"
            && route.api_method == "openai-compatible:cerebras"
            && route.available
    }));
    let llama_cerebras_option = llama_entry
        .options
        .iter()
        .position(|route| {
            route.provider == "Cerebras"
                && route.api_method == "openai-compatible:cerebras"
                && route.available
        })
        .expect("alternate model should expose its authenticated Cerebras route");
    assert!(
        !llama_entry
            .options
            .iter()
            .any(|route| route.api_method == "openai-compatible"),
        "generic direct route should be de-duplicated in favor of the Cerebras profile route"
    );
    let filtered_pos = picker
        .filtered
        .iter()
        .position(|&idx| idx == llama_idx)
        .expect("alternate Cerebras model should be selectable in filtered picker list");

    let picker = app.inline_interactive_state.as_mut().unwrap();
    picker.selected = filtered_pos;
    picker.entries[llama_idx].selected_option = llama_cerebras_option;
    picker.column = picker.max_navigable_column();
    app.handle_inline_interactive_key(KeyCode::Enter, KeyModifiers::empty())
        .expect("Cerebras picker selection should switch models");

    assert_eq!(app.session.model.as_deref(), Some("llama3.1-8b"));
    assert_eq!(app.session.provider_key.as_deref(), Some("cerebras"));
    assert_eq!(app.provider.model(), "llama3.1-8b");
    assert_eq!(
        set_model_requests.lock().unwrap().as_slice(),
        ["cerebras:llama3.1-8b"],
        "model picker must route post-auth switches through the authenticated Cerebras profile"
    );
}
