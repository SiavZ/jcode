// Purpose: Exercise OpenAI cache snapshots, late cost details and Gemini credential pricing.
// Invariants: Cache writes stay inside prompt totals and later reports replace only the current call cost.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/tests/cache_prompt_accounting/provider_usage.rs
// ├── crates/jcode-protocol/src/wire/events.rs
// ├── crates/jcode-provider-core/src/credentials.rs
// ├── crates/jcode-storage/src/lib.rs
// ├── crates/jcode-tui/src/tui/app.rs
// ├── crates/jcode-tui/src/tui/app/event_wrappers.rs
// ├── crates/jcode-tui/src/tui/app/misc_ui.rs
// ├── crates/jcode-tui/src/tui/app/model_context_budget.rs
// ├── crates/jcode-tui/src/tui/app/runtime_types.rs
// ├── crates/jcode-tui/src/tui/app/tests/cache_prompt_accounting.rs
// ├── crates/jcode-tui/src/tui/app/tests/support_failover/part_02.rs
// ├── crates/jcode-tui/src/tui/backend.rs
// ├── crates/jcode-tui/src/tui/backend/connection_state.rs
// ├── crates/jcode-tui/src/tui/info_widget_snapshots.rs
// ├── crates/jcode-tui/src/tui/panel_state.rs
// ├── external: tempfile [test]
// └── external: tokio [test]
use super::*;

#[test]
fn cache_accounting_openai_writes_are_subsets_live_and_completed() {
    let mut app = cache_accounting_openai_app();
    app.streaming.streaming_input_tokens = 10_000;
    app.streaming.streaming_cache_read_tokens = Some(6_000);
    app.streaming.streaming_cache_creation_tokens = Some(2_000);
    let live = cache_accounting_stats(&mut app);
    assert!(
        live.contains("cache_read_pct_of_effective_prompt_including_unrecorded_live: 60%"),
        "{live}"
    );
    assert!(
        live.contains("cache_write_pct_of_effective_prompt_including_unrecorded_live: 20%"),
        "{live}"
    );
    assert!(
        live.contains("effective_prompt_tokens_including_unrecorded_live: 10k (10,000)"),
        "{live}"
    );
    assert!(record_reported_test_cache_usage(&mut app));
    assert_eq!(app.token_accounting.total_cache_prompt_tokens, 10_000);
    assert_eq!(
        app.kv_cache
            .kv_cache_baseline
            .as_ref()
            .unwrap()
            .input_tokens,
        10_000
    );
    let stats = cache_accounting_stats(&mut app);
    assert!(
        stats.contains("cache_read_pct_of_effective_prompt: 60%"),
        "{stats}"
    );
    assert!(
        stats.contains("cache_write_pct_of_effective_prompt: 20%"),
        "{stats}"
    );
    assert!(
        stats.contains(
            "effective_prompt_tokens (input+read+creation for split providers): 10k (10,000)"
        ),
        "{stats}"
    );
    assert!(
        stats.contains("active_route_cache_retention: 30 minutes, provider estimate/minimum"),
        "{stats}"
    );
    let info = app.info_widget_data().cache_hit_info.unwrap();
    assert_eq!(info.prompt_tokens, Some(10_000));
    assert!((info.hit_ratio().unwrap() - 0.6).abs() < 0.0001);
    assert!((info.last_ratio().unwrap() - 0.6).abs() < 0.0001);
}

#[test]
fn cache_accounting_remote_snapshots_count_openai_prompt_once() {
    let rt = tokio::runtime::Runtime::new().unwrap();
    let _guard = rt.enter();
    let mut remote = crate::tui::backend::RemoteConnection::dummy();
    let mut app = cache_accounting_openai_app();
    for (input, read, write) in [
        (8_000, 4_000, None),
        (10_000, 6_000, Some(2_000)),
        (10_000, 6_000, Some(2_000)),
    ] {
        app.handle_server_event(
            crate::protocol::ServerEvent::TokenUsage {
                response_only: false,
                prompt_tokens: None,
                pricing: None,
                cache_write_ttls: None,
                effective_budget: None,
                input,
                output: 100,
                cache_read_input: Some(read),
                cache_creation_input: write,
            },
            &mut remote,
        );
    }
    assert_eq!(app.token_accounting.total_cache_prompt_tokens, 10_000);
    assert_eq!(
        app.token_accounting.total_cache_reported_input_tokens,
        10_000
    );
    assert_eq!(app.token_accounting.total_cache_read_tokens, 6_000);
    assert_eq!(app.token_accounting.total_cache_creation_tokens, 2_000);
    assert_eq!(app.last_turn_input_tokens, Some(10_000));
    let stats = cache_accounting_stats(&mut app);
    assert!(
        stats.contains("cache_read_pct_of_effective_prompt: 60%"),
        "{stats}"
    );
    assert!(
        stats.contains("cache_write_pct_of_effective_prompt: 20%"),
        "{stats}"
    );
}

#[test]
fn remote_late_cache_details_replace_only_the_current_call_cost() {
    let home = tempfile::tempdir().unwrap();
    let _pin = crate::storage::pin_jcode_dir_to(home.path().to_owned());
    let mut app = cache_accounting_openai_app();
    app.remote_provider_model = Some("gpt-6-astra".into());
    let rt = tokio::runtime::Runtime::new().unwrap();
    let _guard = rt.enter();
    let mut remote = crate::tui::backend::RemoteConnection::dummy();
    let mut report = |app: &mut App, read, write, expected: f64| {
        app.handle_server_event(
            crate::protocol::ServerEvent::TokenUsage {
                response_only: false,
                prompt_tokens: None,
                pricing: None,
                cache_write_ttls: None,
                effective_budget: None,
                input: 10_000,
                output: 0,
                cache_read_input: read,
                cache_creation_input: write,
            },
            &mut remote,
        );
        assert!(
            (app.cost.total_cost - expected).abs() < 1e-6,
            "{}",
            app.cost.total_cost
        );
    };
    report(&mut app, None, None, 0.100);
    report(&mut app, Some(6_000), None, 0.046);
    report(&mut app, Some(6_000), None, 0.046);
    report(&mut app, None, Some(2_000), 0.051);
    app.mark_stream_usage_call_boundary();
    report(&mut app, None, None, 0.151);
    report(&mut app, Some(6_000), None, 0.097);
}

#[test]
fn gemini_cost_follows_the_selected_local_or_remote_credential() {
    use jcode_provider_core::ResolvedCredential::{ApiKey, Oauth};
    let home = tempfile::tempdir().unwrap();
    let _pin = crate::storage::pin_jcode_dir_to(home.path().to_owned());
    seed_gemini_pricing(home.path());
    let rt = tokio::runtime::Runtime::new().unwrap();
    for (local, server) in [(ApiKey, Oauth), (Oauth, ApiKey)] {
        let mut app = create_gemini_test_app_with_credential(local);
        app.streaming.streaming_input_tokens = 10_000;
        app.update_cost_impl();
        let local_cost = app.cost.total_cost;
        assert_eq!(local_cost > 0.0, local == ApiKey);
        app.mark_stream_usage_call_boundary();
        app.update_cost_impl();
        assert_eq!(app.cost.total_cost, local_cost);

        let _guard = rt.enter();
        let mut remote = crate::tui::backend::RemoteConnection::dummy();
        app.is_remote = true;
        app.runtime_mode = AppRuntimeMode::RemoteClient;
        app.remote_provider_name = Some("Gemini".into());
        app.remote_provider_model = Some("gemini-2.5-pro".into());
        app.remote_resolved_credential = Some(server);
        cache_usage_event(&mut app, &mut remote, 10_000, 0);
        assert_eq!(app.cost.total_cost > local_cost, server == ApiKey);
    }
}
