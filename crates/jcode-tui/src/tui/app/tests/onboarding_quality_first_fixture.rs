// Purpose: Build an onboarding app around a controllable OpenAI model.
// Invariants: The registry and test harness share one provider initialized to gpt-5.1.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/tests/onboarding_quality_first_fixture.rs
// ├── crates/jcode-app-core/src/tool/mod.rs
// ├── crates/jcode-base/src/provider/mod.rs
// ├── crates/jcode-tui/src/tui/app.rs
// ├── crates/jcode-tui/src/tui/app/tests/onboarding_flow.rs
// ├── crates/jcode-tui/src/tui/app/tui_lifecycle.rs
// ├── external: std [test]
// └── external: tokio [test]
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/app/tests/onboarding_quality_first_fixture.rs
// ├── crates/jcode-tui/src/tui/app/tests/onboarding_flow.rs
// └── crates/jcode-tui/src/tui/app/tests/onboarding_flow/import_recovery.rs
fn quality_first_openai_test_app() -> App {
    let provider: Arc<dyn Provider> = Arc::new(QualityFirstOpenAiProvider {
        model: std::sync::Arc::new(std::sync::RwLock::new("gpt-5.1".to_string())),
    });
    let runtime = tokio::runtime::Runtime::new().expect("registry runtime");
    let registry = runtime.block_on(crate::tool::Registry::new(provider.clone()));
    App::new_for_test_harness(provider, registry)
}
