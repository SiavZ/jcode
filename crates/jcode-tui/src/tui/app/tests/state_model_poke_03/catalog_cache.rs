// Purpose: Count route loads for large catalogs, favorite toggles and asynchronous picker opening.
// Invariants: Reuse valid entries, discard single-model fallbacks and preserve typed input during hotkeys.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/tests/state_model_poke_03/catalog_cache.rs
// ├── crates/jcode-app-core/src/tool/mod.rs
// ├── crates/jcode-base/src/config.rs
// ├── crates/jcode-message-types/src/conversation.rs
// ├── crates/jcode-message-types/src/tool_prompt_size.rs
// ├── crates/jcode-provider-core/src/model_catalog.rs
// ├── crates/jcode-provider-core/src/provider.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive/remote_catalog.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive_model_picker.rs
// ├── crates/jcode-tui/src/tui/app/input/events.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_input_helpers.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_runtime.rs
// ├── crates/jcode-tui/src/tui/app/tests/support_failover/part_01.rs
// ├── crates/jcode-tui/src/tui/app/tests/support_failover/part_01/provider_fixtures.rs
// ├── crates/jcode-tui/src/tui/app/tests/support_failover/part_01/test_environment.rs
// ├── crates/jcode-tui/src/tui/app/tui_lifecycle_startup.rs
// ├── crates/jcode-tui/src/tui/app/tui_state.rs
// ├── crates/jcode-tui/src/tui/app/turn_fields.rs
// ├── crates/jcode-tui/src/tui/mod.rs
// ├── crates/jcode-tui/src/tui/ui.rs
// ├── external: anyhow [test]
// ├── external: async_trait [test]
// ├── external: crossterm [test]
// ├── external: std [test]
// └── external: tokio [test]
use super::*;

#[derive(Clone)]
struct CountingModelRoutesProvider {
    calls: StdArc<AtomicUsize>,
    route_count: usize,
    delay: Duration,
}

#[async_trait::async_trait]
impl Provider for CountingModelRoutesProvider {
    async fn complete(
        &self,
        _messages: &[Message],
        _tools: &[crate::message::ToolDefinition],
        _system: &str,
        _resume_session_id: Option<&str>,
    ) -> Result<crate::provider::EventStream> {
        unimplemented!("CountingModelRoutesProvider")
    }

    fn name(&self) -> &str {
        "counting"
    }

    fn model(&self) -> String {
        "counting-a".to_string()
    }

    fn model_routes(&self) -> Vec<crate::provider::ModelRoute> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        if !self.delay.is_zero() {
            std::thread::sleep(self.delay);
        }
        (0..self.route_count)
            .map(|idx| crate::provider::ModelRoute {
                catalog_metadata: None,
                model: if idx < 26 {
                    format!("counting-{}", (b'a' + idx as u8) as char)
                } else {
                    format!("counting-{idx}")
                },
                provider: "Counting".to_string(),
                api_method: "test".to_string(),
                available: true,
                detail: String::new(),
                usage: None,
                cheapness: None,
            })
            .collect()
    }

    fn fork(&self) -> Arc<dyn Provider> {
        Arc::new(self.clone())
    }
}

#[test]
fn test_subagent_model_large_catalog_uses_cached_searchable_picker() {
    with_temp_jcode_home(|| {
        clear_persisted_test_ui_state();
        crate::tui::ui::clear_test_render_state_for_tests();

        let calls = StdArc::new(AtomicUsize::new(0));
        let provider: Arc<dyn Provider> = Arc::new(CountingModelRoutesProvider {
            calls: StdArc::clone(&calls),
            route_count: 400,
            delay: Duration::from_millis(25),
        });
        let rt = tokio::runtime::Runtime::new().unwrap();
        let registry = rt.block_on(crate::tool::Registry::new(provider.clone()));
        let mut app = App::new_for_test_harness(provider, registry);
        app.queue_mode = false;
        app.diff_mode = crate::config::DiffDisplayMode::Inline;

        for c in "/subagent-model".chars() {
            app.handle_key(KeyCode::Char(c), KeyModifiers::empty())
                .unwrap();
        }
        wait_for_model_picker_load(&mut app);

        let picker = app
            .inline_interactive_state
            .as_ref()
            .expect("subagent model picker should be open");
        assert!(picker.preview);
        assert_eq!(picker.entries.len(), 401, "400 models plus inherit");
        assert!(matches!(
            picker.entries[0].action,
            crate::tui::PickerAction::SubagentModelChoice { inherit: true }
        ));
        let calls_after_load = calls.load(Ordering::SeqCst);

        for _ in 0..10 {
            app.handle_key(KeyCode::Down, KeyModifiers::empty())
                .unwrap();
        }
        assert_eq!(
            calls.load(Ordering::SeqCst),
            calls_after_load,
            "navigation must not rebuild or re-query the model catalog"
        );

        app.handle_key(KeyCode::Char('3'), KeyModifiers::empty())
            .unwrap();
        let picker = app.inline_interactive_state.as_ref().unwrap();
        assert!(
            !picker.filtered.is_empty(),
            "typed input should filter models"
        );
        assert!(picker.filtered.len() < picker.entries.len());

        app.handle_key(KeyCode::Enter, KeyModifiers::empty())
            .unwrap();
        app.handle_key(KeyCode::Enter, KeyModifiers::empty())
            .unwrap();
        assert!(app.session.subagent_model.is_some());
        assert_eq!(app.provider.model(), "counting-a");
    });
}

#[test]
fn test_model_picker_reuses_cached_entries_until_invalidated() {
    with_temp_jcode_home(|| {
        clear_persisted_test_ui_state();
        crate::tui::ui::clear_test_render_state_for_tests();

        let calls = StdArc::new(AtomicUsize::new(0));
        let provider: Arc<dyn Provider> = Arc::new(CountingModelRoutesProvider {
            calls: StdArc::clone(&calls),
            route_count: 2,
            delay: Duration::ZERO,
        });
        let rt = tokio::runtime::Runtime::new().unwrap();
        let registry = rt.block_on(crate::tool::Registry::new(provider.clone()));
        let mut app = App::new_for_test_harness(provider, registry);
        app.queue_mode = false;
        app.diff_mode = crate::config::DiffDisplayMode::Inline;

        app.open_model_picker();
        wait_for_model_picker_load(&mut app);
        assert_eq!(calls.load(Ordering::SeqCst), 1);
        assert!(app.model_picker_cache.is_some());

        app.open_model_picker();
        wait_for_model_picker_load(&mut app);
        assert_eq!(
            calls.load(Ordering::SeqCst),
            1,
            "second open should reuse cached picker entries"
        );

        app.invalidate_model_picker_cache();
        app.open_model_picker();
        wait_for_model_picker_load(&mut app);
        assert_eq!(
            calls.load(Ordering::SeqCst),
            2,
            "invalidating should force rebuilding provider routes"
        );
    });
}

#[test]
fn test_shift_tab_model_favorite_hotkey_preserves_input_line() {
    with_temp_jcode_home(|| {
        clear_persisted_test_ui_state();
        crate::tui::ui::clear_test_render_state_for_tests();

        let calls = StdArc::new(AtomicUsize::new(0));
        let provider: Arc<dyn Provider> = Arc::new(CountingModelRoutesProvider {
            calls: StdArc::clone(&calls),
            route_count: 2,
            delay: Duration::ZERO,
        });
        let rt = tokio::runtime::Runtime::new().unwrap();
        let registry = rt.block_on(crate::tool::Registry::new(provider.clone()));
        let mut app = App::new_for_test_harness(provider, registry);
        app.queue_mode = false;
        app.diff_mode = crate::config::DiffDisplayMode::Inline;

        app.set_input_for_test("do not drop this draft");
        let cursor = app.cursor_pos();

        app.handle_key(KeyCode::BackTab, KeyModifiers::SHIFT)
            .unwrap();
        wait_for_model_picker_load(&mut app);

        assert_eq!(app.input(), "do not drop this draft");
        assert_eq!(app.cursor_pos(), cursor);
    });
}

#[test]
fn test_model_picker_opens_simplified_state_before_async_routes_complete() {
    with_temp_jcode_home(|| {
        clear_persisted_test_ui_state();
        crate::tui::ui::clear_test_render_state_for_tests();

        let calls = StdArc::new(AtomicUsize::new(0));
        let provider: Arc<dyn Provider> = Arc::new(CountingModelRoutesProvider {
            calls: StdArc::clone(&calls),
            route_count: 2,
            delay: Duration::from_millis(75),
        });
        let rt = tokio::runtime::Runtime::new().unwrap();
        let registry = rt.block_on(crate::tool::Registry::new(provider.clone()));
        let mut app = App::new_for_test_harness(provider, registry);
        app.queue_mode = false;
        app.diff_mode = crate::config::DiffDisplayMode::Inline;

        app.open_model_picker();

        let picker = app
            .inline_interactive_state
            .as_ref()
            .expect("loading picker should open immediately");
        assert_eq!(picker.entries.len(), 1);
        assert_eq!(picker.entries[0].name, "counting-a");
        assert_eq!(picker.entries[0].options[0].detail, "updating model list…");
        assert!(app.pending_model_picker_load.is_some());
        assert_eq!(
            app.status_notice(),
            Some("Updating model routes…".to_string())
        );

        wait_for_model_picker_load(&mut app);
        let picker = app
            .inline_interactive_state
            .as_ref()
            .expect("hydrated picker should still be open");
        assert!(picker.entries.len() >= 2);
        assert_eq!(app.status_notice(), Some("Model list updated".to_string()));
    });
}

#[test]
fn test_model_picker_does_not_cache_single_model_fallback() {
    with_temp_jcode_home(|| {
        clear_persisted_test_ui_state();
        crate::tui::ui::clear_test_render_state_for_tests();

        let calls = StdArc::new(AtomicUsize::new(0));
        let provider: Arc<dyn Provider> = Arc::new(CountingModelRoutesProvider {
            calls: StdArc::clone(&calls),
            route_count: 1,
            delay: Duration::ZERO,
        });
        let rt = tokio::runtime::Runtime::new().unwrap();
        let registry = rt.block_on(crate::tool::Registry::new(provider.clone()));
        let mut app = App::new_for_test_harness(provider, registry);
        app.queue_mode = false;
        app.diff_mode = crate::config::DiffDisplayMode::Inline;

        app.open_model_picker();
        wait_for_model_picker_load(&mut app);
        assert_eq!(calls.load(Ordering::SeqCst), 1);
        assert!(
            app.model_picker_cache.is_none(),
            "single-model fallback results should not be retained"
        );

        app.open_model_picker();
        wait_for_model_picker_load(&mut app);
        assert_eq!(
            calls.load(Ordering::SeqCst),
            2,
            "single-model fallback should be rebuilt so a later full catalog can surface"
        );
    });
}
