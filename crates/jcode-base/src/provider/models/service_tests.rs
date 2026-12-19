// Purpose: Exercise refresh admission, stale hydration, revision tracking and account-local model failures.
// Invariants: Forced requests respect live in-flight guards and empty input cannot erase useful catalogs.
// Outbound module/file tree:
// crates/jcode-base/src/provider/models/service_tests.rs
// ├── crates/jcode-base/src/provider/model_catalog_service.rs
// └── external: std [test]
use super::*;

fn service() -> ModelCatalogService {
    ModelCatalogService::new(
        Duration::from_secs(60),
        Duration::from_secs(60),
        Duration::from_secs(60),
    )
}

#[test]
fn replace_scope_models_updates_catalog_and_revision() {
    let service = service();
    let models = HashSet::from(["gpt-5.5".to_string(), "gpt-5.4".to_string()]);

    assert!(service.replace_scope_models("default", models, SystemTime::now()));

    assert_eq!(
        service.model_ids("default"),
        Some(vec!["gpt-5.4".to_string(), "gpt-5.5".to_string()])
    );
    assert!(service.is_fresh("default"));
    assert_eq!(service.revision(), 1);
}

#[test]
fn begin_refresh_blocks_duplicate_until_finished_then_retry_throttles() {
    let service = service();

    assert!(service.begin_refresh("default"));
    assert!(!service.begin_refresh("default"));

    service.finish_refresh("default");
    assert!(!service.begin_refresh("default"));
}

#[test]
fn forced_catalog_refresh_bypasses_freshness_and_throttle_but_not_in_flight() {
    let service = service();
    service.replace_scope_models(
        "default",
        HashSet::from(["future-model".to_string()]),
        SystemTime::now(),
    );
    assert!(!service.begin_refresh("default"));
    assert!(service.begin_forced_refresh("default"));
    assert!(!service.begin_forced_refresh("default"));
    service.finish_refresh("default");
    assert!(!service.begin_refresh("default"));
    assert!(service.begin_forced_refresh("default"));
    assert!(service.begin_forced_refresh("different-account"));
}

#[test]
fn abandoned_in_flight_refresh_expires_and_is_reclaimed() {
    // Zero retry interval so throttling does not mask the in-flight check.
    let service = ModelCatalogService::new(
        Duration::from_secs(60),
        Duration::ZERO,
        Duration::from_secs(60),
    );

    assert!(service.begin_refresh("default"));
    // A live in-flight refresh still blocks a duplicate.
    assert!(!service.begin_refresh("default"));

    // Simulate the refresh task hanging/dying without finish_refresh.
    service.backdate_in_flight_for_tests("default", IN_FLIGHT_REFRESH_EXPIRY * 2);

    // The stale marker must not freeze the scope forever: refresh resumes.
    assert!(service.should_refresh("default"));
    assert!(service.begin_refresh("default"));
    // And the reclaimed slot blocks duplicates again.
    assert!(!service.begin_refresh("default"));
}

#[test]
fn hydrating_stale_disk_snapshot_does_not_mark_scope_fresh() {
    let service = service();
    let models = HashSet::from(["gpt-5.5".to_string()]);

    // Snapshot observed well past the 60s cache TTL.
    let observed_at = SystemTime::now() - Duration::from_secs(3600);
    assert!(service.hydrate_scope_models_from_snapshot("default", models, observed_at));

    // Models are available immediately for display...
    assert_eq!(
        service.model_ids("default"),
        Some(vec!["gpt-5.5".to_string()])
    );
    // ...but the scope is not considered fresh, so a live refresh can run.
    assert!(!service.is_fresh("default"));
    assert!(service.should_refresh("default"));
}

#[test]
fn hydrating_recent_disk_snapshot_keeps_scope_fresh() {
    let service = service();
    let models = HashSet::from(["gpt-5.5".to_string()]);

    let observed_at = SystemTime::now() - Duration::from_secs(5);
    assert!(service.hydrate_scope_models_from_snapshot("default", models, observed_at));

    assert!(service.is_fresh("default"));
    assert!(!service.should_refresh("default"));
}

#[test]
fn empty_model_sets_do_not_replace_existing_catalog() {
    let service = service();
    assert!(!service.replace_scope_models("default", HashSet::new(), SystemTime::now()));
    assert_eq!(service.model_ids("default"), None);
    assert_eq!(service.revision(), 0);
}

#[test]
fn runtime_unavailability_is_account_scoped_and_clearable() {
    let service = service();
    service.record_runtime_model_unavailable("default", "gpt-5.5", "quota exceeded");

    let unavailable = service
        .runtime_model_unavailability("default", "gpt-5.5")
        .expect("runtime marker should be present");
    assert_eq!(unavailable.reason, "quota exceeded");
    assert!(
        service
            .runtime_model_unavailability("other", "gpt-5.5")
            .is_none()
    );

    assert!(service.clear_runtime_model_unavailable("default", "gpt-5.5"));
    assert!(
        service
            .runtime_model_unavailability("default", "gpt-5.5")
            .is_none()
    );
    // A second clear is a no-op and must report so, letting callers skip
    // catalog-generation bumps that would defeat shared route memos.
    assert!(!service.clear_runtime_model_unavailable("default", "gpt-5.5"));
}

#[test]
fn runtime_unavailability_scope_clear_drops_all_models_for_account() {
    let service = service();
    service.record_runtime_model_unavailable("default", "gpt-5.5", "quota exceeded");
    service.record_runtime_model_unavailable("default", "gpt-5.4", "quota exceeded");

    service.clear_runtime_model_unavailable_scope("default");

    assert!(
        service
            .runtime_model_unavailability("default", "gpt-5.5")
            .is_none()
    );
    assert!(
        service
            .runtime_model_unavailability("default", "gpt-5.4")
            .is_none()
    );
}
