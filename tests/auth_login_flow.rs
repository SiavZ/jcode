// Purpose: Test provider login metadata, live model discovery and the login picker text.
// Invariants: Model discovery talks only to a local fake server.
// Outbound module/file tree:
// tests/auth_login_flow.rs
// ├── crates/jcode-provider-openrouter-runtime/src/lib.rs
// ├── external: anyhow [test]
// ├── external: ratatui [test]
// ├── external: std [test]
// ├── external: tokio [test]
// ├── src/lib.rs
// ├── tests/auth_login_flow/fake_models_server.rs
// └── tests/auth_login_flow/test_env.rs
use anyhow::Result;
use jcode::auth::{AuthState, AuthStatus};
use jcode::provider::Provider;
use jcode::provider_catalog::{OPENAI_COMPAT_LOGIN_PROVIDER, login_providers};
use jcode::tui::login_picker::{LoginPicker, LoginPickerItem, LoginPickerSummary};
use jcode_provider_openrouter_runtime::OpenRouterProvider;
use ratatui::{Terminal, backend::TestBackend, buffer::Buffer};
use std::sync::atomic::Ordering;
use std::time::Duration;

#[path = "auth_login_flow/fake_models_server.rs"]
mod fake_models_server;
#[path = "auth_login_flow/test_env.rs"]
mod test_env;

use fake_models_server::{spawn_models_server, spawn_raw_models_server};
use test_env::TestEnv;

fn assert_models_request(request: &str) {
    assert!(
        request.starts_with("GET /v1/models "),
        "expected GET /v1/models request, got: {request}"
    );
}

fn lower_headers(request: &str) -> String {
    request.to_ascii_lowercase()
}

fn run_current_thread<T>(future: impl std::future::Future<Output = T>) -> T {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("runtime")
        .block_on(future)
}

#[test]
fn every_login_provider_has_auth_status_and_tui_copy_metadata() -> Result<()> {
    let _env = TestEnv::new()?;
    let status = AuthStatus::default();

    for provider in login_providers() {
        assert!(!provider.id.trim().is_empty(), "provider id must be set");
        assert!(
            !provider.display_name.trim().is_empty(),
            "{} display name must be set",
            provider.id
        );
        assert!(
            !provider.menu_detail.trim().is_empty(),
            "{} setup copy must be set",
            provider.id
        );
        assert!(
            !provider.auth_kind.label().trim().is_empty(),
            "{} auth kind label must be set",
            provider.id
        );
        assert!(
            !status
                .method_detail_for_provider(*provider)
                .trim()
                .is_empty(),
            "{} detected setup copy must be renderable",
            provider.id
        );
    }

    Ok(())
}

#[test]
fn live_models_contract_uses_models_endpoint_and_bearer_auth() -> Result<()> {
    let env = TestEnv::new()?;
    let server = spawn_models_server(
        1,
        r#"{"data":[{"id":"bearer-contract-model","object":"model"}]}"#,
        Duration::ZERO,
    );
    env.configure_openai_compatible_runtime(
        &server.api_base,
        "auth-flow-bearer-contract",
        Some("sk-bearer-contract"),
        false,
    );

    let provider = OpenRouterProvider::new()?;
    let models = run_current_thread(provider.fetch_models())?;
    assert_eq!(models[0].id, "bearer-contract-model");

    let request = server.requests.recv_timeout(Duration::from_secs(2))?;
    assert_models_request(&request);
    let headers = lower_headers(&request);
    assert!(
        headers.contains("authorization: bearer sk-bearer-contract"),
        "missing bearer auth header: {request}"
    );
    assert!(
        provider
            .available_models_display()
            .iter()
            .any(|model| model == "bearer-contract-model"),
        "fetched model should be visible immediately after refresh"
    );

    Ok(())
}

#[test]
fn live_models_contract_supports_api_key_header_mode() -> Result<()> {
    let env = TestEnv::new()?;
    let server = spawn_models_server(
        1,
        r#"{"data":[{"id":"header-contract-model","object":"model"}]}"#,
        Duration::ZERO,
    );
    env.configure_openai_compatible_runtime(
        &server.api_base,
        "auth-flow-header-contract",
        Some("sk-header-contract"),
        false,
    );
    jcode::env::set_var("JCODE_OPENROUTER_AUTH_HEADER", "api-key");
    jcode::env::set_var("JCODE_OPENROUTER_AUTH_HEADER_NAME", "x-api-key");

    let provider = OpenRouterProvider::new()?;
    let models = run_current_thread(provider.fetch_models())?;
    assert_eq!(models[0].id, "header-contract-model");

    let request = server.requests.recv_timeout(Duration::from_secs(2))?;
    assert_models_request(&request);
    let headers = lower_headers(&request);
    assert!(
        headers.contains("x-api-key: sk-header-contract"),
        "missing x-api-key auth header: {request}"
    );
    assert!(
        !headers.contains("authorization: bearer"),
        "api-key mode must not also send bearer auth: {request}"
    );

    Ok(())
}

#[test]
fn local_no_auth_models_contract_sends_no_auth_header() -> Result<()> {
    let env = TestEnv::new()?;
    let server = spawn_models_server(
        1,
        r#"{"data":[{"id":"local-no-auth-model","object":"model"}]}"#,
        Duration::ZERO,
    );
    env.configure_openai_compatible_runtime(
        &server.api_base,
        "auth-flow-local-no-auth-contract",
        None,
        true,
    );

    let provider = OpenRouterProvider::new()?;
    let models = run_current_thread(provider.fetch_models())?;
    assert_eq!(models[0].id, "local-no-auth-model");

    let request = server.requests.recv_timeout(Duration::from_secs(2))?;
    assert_models_request(&request);
    let headers = lower_headers(&request);
    assert!(
        !headers.contains("authorization:"),
        "local no-auth endpoint should not send Authorization: {request}"
    );
    assert!(
        !headers.contains("api-key:") && !headers.contains("x-api-key:"),
        "local no-auth endpoint should not send API-key headers: {request}"
    );

    Ok(())
}

#[test]
fn model_picker_cache_miss_schedules_single_background_refresh_and_updates_routes() -> Result<()> {
    let env = TestEnv::new()?;
    let server = spawn_models_server(
        2,
        r#"{"data":[{"id":"background-race-live-model","object":"model"}]}"#,
        Duration::from_millis(25),
    );
    env.configure_openai_compatible_runtime(
        &server.api_base,
        "auth-flow-background-race",
        None,
        true,
    );
    jcode::env::set_var("JCODE_OPENROUTER_MODEL", "background-race-selected-model");

    let provider = OpenRouterProvider::new()?;
    run_current_thread(async {
        let first = provider.available_models_display();
        let second = provider.available_models_display();
        assert!(
            first
                .iter()
                .any(|model| model == "background-race-selected-model")
        );
        assert!(
            second
                .iter()
                .any(|model| model == "background-race-selected-model")
        );

        for _ in 0..100 {
            if provider
                .available_models_display()
                .iter()
                .any(|model| model == "background-race-live-model")
            {
                break;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }

        let display = provider.available_models_display();
        assert!(
            display
                .iter()
                .any(|model| model == "background-race-live-model"),
            "background refresh should update picker models; display={display:?}"
        );
        let routes = provider.model_routes();
        assert!(
            routes.iter().any(|route| {
                route.model == "background-race-live-model"
                    && route.api_method == "openai-compatible"
                    && route.available
            }),
            "background refresh should update model routes; routes={routes:?}"
        );
    });

    let request = server.requests.recv_timeout(Duration::from_secs(2))?;
    assert_models_request(&request);
    std::thread::sleep(Duration::from_millis(100));
    assert_eq!(
        server.request_count.load(Ordering::SeqCst),
        1,
        "concurrent picker renders should coalesce into one background /models request"
    );

    Ok(())
}

#[test]
fn live_model_catalog_failure_keeps_static_and_selected_model_picker_fallbacks() -> Result<()> {
    let env = TestEnv::new()?;
    let server = spawn_raw_models_server(
        1,
        "500 Internal Server Error",
        r#"{"error":"catalog temporarily unavailable"}"#,
        Duration::ZERO,
    );
    env.configure_openai_compatible_runtime(
        &server.api_base,
        "auth-flow-catalog-failure",
        Some("sk-catalog-failure"),
        false,
    );
    jcode::env::set_var("JCODE_OPENROUTER_MODEL", "selected-fallback-model");
    jcode::env::set_var(
        "JCODE_OPENROUTER_STATIC_MODELS",
        "selected-fallback-model\nstatic-fallback-model",
    );

    let provider = OpenRouterProvider::new()?;
    let before = provider.available_models_display();
    assert!(
        before
            .iter()
            .any(|model| model == "selected-fallback-model")
    );
    assert!(before.iter().any(|model| model == "static-fallback-model"));

    let err = run_current_thread(provider.fetch_models()).expect_err("catalog fetch should fail");
    let message = err.to_string();
    assert!(
        message.contains("500") && message.contains("catalog temporarily unavailable"),
        "unexpected catalog failure: {message}"
    );

    let after = provider.available_models_display();
    assert!(
        after.iter().any(|model| model == "selected-fallback-model")
            && after.iter().any(|model| model == "static-fallback-model"),
        "failed live catalog should not remove picker fallbacks; before={before:?} after={after:?}"
    );
    let request = server.requests.recv_timeout(Duration::from_secs(2))?;
    assert_models_request(&request);

    Ok(())
}

fn buffer_to_text(buffer: &Buffer) -> String {
    let area = buffer.area;
    let mut out = String::new();
    for y in area.y..area.y + area.height {
        for x in area.x..area.x + area.width {
            out.push_str(buffer[(x, y)].symbol());
        }
        out.push('\n');
    }
    out
}

#[test]
fn login_picker_renders_openai_compatible_setup_copy() -> Result<()> {
    let mut picker = LoginPicker::with_summary(
        " Login ",
        vec![LoginPickerItem::new(
            1,
            OPENAI_COMPAT_LOGIN_PROVIDER,
            AuthState::Available,
            "http://localhost:11434/v1 configured; no API key required",
        )],
        LoginPickerSummary {
            ready_count: 1,
            recommended_count: 0,
            ..LoginPickerSummary::default()
        },
    );

    let backend = TestBackend::new(120, 44);
    let mut terminal = Terminal::new(backend)?;
    terminal.draw(|frame| picker.render(frame))?;
    let text = buffer_to_text(terminal.backend().buffer());

    for expected in [
        "OpenAI-compatible",
        "/login openai-compatible",
        "API key / CLI",
        "Detected setup",
        "http://localhost:11434/v1 configured; no API key required",
        "custom endpoint setup: base URL first, then API key",
        "Press Enter to begin login.",
    ] {
        assert!(
            text.contains(expected),
            "login picker should render expected copy {expected:?}; rendered:\n{text}"
        );
    }

    Ok(())
}
