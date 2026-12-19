// Purpose: Check URL construction and persisted catalog eligibility across Antigravity endpoint changes.
// Invariants: Serialize environment changes and distinguish unstamped legacy caches from mismatched stamped caches.
// Outbound module/file tree:
// crates/jcode-provider-antigravity/src/endpoint_tests.rs
// ├── crates/jcode-env/src/lib.rs
// ├── crates/jcode-provider-antigravity/src/catalog.rs
// ├── crates/jcode-provider-antigravity/src/lib.rs
// └── external: std [test]
use super::*;
use std::sync::Mutex;

// Serialize env-var mutation across tests in this module: `std::env` is
// process-global, and cargo runs tests in this crate on multiple threads.
static ENV_LOCK: Mutex<()> = Mutex::new(());

#[test]
fn antigravity_endpoint_defaults_to_daily_host() {
    let _guard = ENV_LOCK.lock().unwrap();
    jcode_env::remove_var(ENDPOINT_ENV);
    assert_eq!(antigravity_endpoint(), DEFAULT_ENDPOINT);
    assert_eq!(
        fetch_models_api_url(),
        format!("{DEFAULT_ENDPOINT}/v1internal:fetchAvailableModels")
    );
    assert_eq!(
        generate_content_api_url(),
        format!("{DEFAULT_ENDPOINT}/v1internal:generateContent")
    );
}

#[test]
fn antigravity_endpoint_honors_env_override_and_trims_trailing_slash() {
    let _guard = ENV_LOCK.lock().unwrap();
    jcode_env::set_var(ENDPOINT_ENV, " https://example.googleapis.com/ ");
    assert_eq!(antigravity_endpoint(), "https://example.googleapis.com");
    assert_eq!(
        fetch_models_api_url(),
        "https://example.googleapis.com/v1internal:fetchAvailableModels"
    );
    jcode_env::remove_var(ENDPOINT_ENV);
}

#[test]
fn antigravity_endpoint_ignores_blank_env_override() {
    let _guard = ENV_LOCK.lock().unwrap();
    jcode_env::set_var(ENDPOINT_ENV, "   ");
    assert_eq!(antigravity_endpoint(), DEFAULT_ENDPOINT);
    jcode_env::remove_var(ENDPOINT_ENV);
}

#[test]
fn antigravity_endpoint_falls_back_on_scheme_less_override() {
    let _guard = ENV_LOCK.lock().unwrap();
    jcode_env::set_var(ENDPOINT_ENV, "example.googleapis.com");
    assert_eq!(antigravity_endpoint(), DEFAULT_ENDPOINT);
    jcode_env::remove_var(ENDPOINT_ENV);
}

#[test]
fn antigravity_endpoint_falls_back_on_override_with_query_string() {
    let _guard = ENV_LOCK.lock().unwrap();
    jcode_env::set_var(
        ENDPOINT_ENV,
        "https://example.googleapis.com?not=a-base-url",
    );
    assert_eq!(antigravity_endpoint(), DEFAULT_ENDPOINT);
    jcode_env::remove_var(ENDPOINT_ENV);
}

#[test]
fn antigravity_endpoint_falls_back_on_override_with_fragment() {
    let _guard = ENV_LOCK.lock().unwrap();
    jcode_env::set_var(ENDPOINT_ENV, "https://example.googleapis.com#frag");
    assert_eq!(antigravity_endpoint(), DEFAULT_ENDPOINT);
    jcode_env::remove_var(ENDPOINT_ENV);
}

#[test]
fn antigravity_endpoint_accepts_valid_http_override() {
    let _guard = ENV_LOCK.lock().unwrap();
    jcode_env::set_var(ENDPOINT_ENV, "http://localhost:8080");
    assert_eq!(antigravity_endpoint(), "http://localhost:8080");
    jcode_env::remove_var(ENDPOINT_ENV);
}

fn sample_catalog(endpoint: Option<&str>) -> PersistedCatalog {
    PersistedCatalog {
        models: vec![CatalogModel {
            id: "gemini-3-flash".to_string(),
            display_name: None,
            reset_time: None,
            tag_title: None,
            model_provider: None,
            max_tokens: None,
            max_output_tokens: None,
            recommended: false,
            available: true,
            remaining_fraction_milli: None,
        }],
        fetched_at_rfc3339: "2026-01-01T00:00:00Z".to_string(),
        default_model_id: None,
        endpoint: endpoint.map(str::to_string),
    }
}

#[test]
fn catalog_with_no_recorded_endpoint_matches_any_current_endpoint() {
    let _guard = ENV_LOCK.lock().unwrap();
    jcode_env::remove_var(ENDPOINT_ENV);
    assert!(catalog_matches_current_endpoint(&sample_catalog(None)));
}

#[test]
fn catalog_stamped_with_current_endpoint_matches() {
    let _guard = ENV_LOCK.lock().unwrap();
    jcode_env::remove_var(ENDPOINT_ENV);
    assert!(catalog_matches_current_endpoint(&sample_catalog(Some(
        DEFAULT_ENDPOINT
    ))));
}

#[test]
fn catalog_stamped_with_stale_endpoint_does_not_match_after_override() {
    let _guard = ENV_LOCK.lock().unwrap();
    jcode_env::set_var(ENDPOINT_ENV, "https://example.googleapis.com");
    // Cached from the old default before the override was set.
    assert!(!catalog_matches_current_endpoint(&sample_catalog(Some(
        DEFAULT_ENDPOINT
    ))));
    jcode_env::remove_var(ENDPOINT_ENV);
}
