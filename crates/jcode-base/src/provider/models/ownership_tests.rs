// Purpose: Check borrowed serialization, concurrent scope retention, ordering and reasoning capability reads.
// Invariants: Compare compact and pretty bytes with the owned representation. Isolate disk fixtures and leave CPU measurements opt-in.
// Outbound module/file tree:
// crates/jcode-base/src/provider/models/ownership_tests.rs
// ├── crates/jcode-base/src/env.rs
// ├── crates/jcode-base/src/provider/models.rs
// ├── crates/jcode-base/src/provider/models/availability.rs
// ├── crates/jcode-base/src/provider/models/catalog_metadata.rs
// ├── crates/jcode-base/src/provider/models/catalog_store.rs
// ├── crates/jcode-base/src/provider/models/catalog_updates.rs
// ├── crates/jcode-base/src/provider/models/hydration_tests.rs
// ├── crates/jcode-base/src/provider/models/model_catalog_state.rs
// ├── crates/jcode-base/src/provider/models_catalog.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-env/src/lib.rs
// ├── crates/jcode-sys/src/lib.rs
// ├── external: serde_json [test]
// ├── external: std [test]
// └── external: tempfile [test]
use super::*;

#[test]
fn openai_route_capacity_ignores_unscoped_context_cache() {
    let _env = crate::storage::lock_test_env();
    let model = "gpt-6-regression-credential-scoped-context";
    populate_context_limits(HashMap::from([(model.to_string(), 123_000)]));
    let resolver = openai_route_context_limit_resolver();
    let legacy = context_limit_for_model_with_provider(model, Some("openai"));
    let api = resolver(model, "openai-api");
    let account = resolver(model, "openai-oauth@regression-new-account");
    CONTEXT_LIMIT_CACHE.write().unwrap().remove(model);
    assert_eq!(legacy, Some(123_000), "reproduce the poisoned global cache");
    assert_eq!(api, Some(1_000_000));
    assert_eq!(account, Some(1_000_000));
}

#[test]
fn model_picker_transfers_first_string_and_preserves_order() {
    let first = "ownership-picker-future-model-a".to_string();
    let second = "ownership-picker-future-model-b".to_string();
    let first_backing = first.as_ptr();
    let second_backing = second.as_ptr();
    let duplicate = first.clone();
    let result = model_ids_with_context_aliases(vec![
        String::new(),
        first,
        duplicate,
        second,
        String::new(),
    ]);
    assert_eq!(
        result,
        [
            "ownership-picker-future-model-a",
            "ownership-picker-future-model-b",
        ]
    );
    assert_eq!(result[0].as_ptr(), first_backing);
    assert_eq!(result[1].as_ptr(), second_backing);
}

fn overlay<'a>(
    store: &'a mut PersistedModelCatalogStore,
    scope: &'a str,
    replacement: &'a PersistedModelCatalogScope,
) -> StoreOverlay<'a> {
    borrowed_catalog_store(
        store,
        scope,
        BorrowedScope {
            models: &replacement.models,
            context_limits: &replacement.context_limits,
            reasoning_efforts: &replacement.reasoning_efforts,
            service_tiers: &replacement.service_tiers,
            observed_at_unix_secs: replacement.observed_at_unix_secs,
        },
    )
}

fn benchmark_snapshot(count: usize) -> PersistedModelCatalogScope {
    let mut result = snapshot(Vec::new(), HashMap::new());
    result.observed_at_unix_secs = 1_795_000_123;
    for index in 0..count {
        let model = format!("future-model-{index:05}-long-model-name");
        result.models.push(model.clone());
        result.context_limits.insert(model.clone(), 128_000 + index);
        result
            .reasoning_efforts
            .insert(model.clone(), vec!["low".into(), "high".into()]);
        result.service_tiers.insert(
            model,
            if index % 2 == 0 {
                vec!["priority".into()]
            } else {
                Vec::new()
            },
        );
    }
    result
}

#[test]
fn borrowed_overlay_matches_legacy_compact_and_pretty_bytes() {
    for count in [0, 1, 32, 2048] {
        let replacement = benchmark_snapshot(count);
        for scope_count in [0, 1, 8] {
            let store = PersistedModelCatalogStore {
                scopes: (0..scope_count)
                    .map(|index| (format!("account::{index}"), benchmark_snapshot(3)))
                    .collect(),
            };
            for scope in ["account::0", "api-key::new-endpoint"] {
                let mut legacy = store.clone();
                legacy.scopes.insert(scope.to_string(), replacement.clone());
                let mut candidate = store.clone();
                let view = overlay(&mut candidate, scope, &replacement);
                assert_eq!(
                    serde_json::to_vec(&view).unwrap(),
                    serde_json::to_vec(&legacy).unwrap()
                );
                assert_eq!(
                    serde_json::to_vec_pretty(&view).unwrap(),
                    serde_json::to_vec_pretty(&legacy).unwrap()
                );
            }
        }
    }
}

#[cfg(target_os = "linux")]
fn thread_cpu_ns() -> u64 {
    jcode_sys::thread_cpu_time().expect("cpu clock").as_nanos() as u64
}

#[test]
#[ignore = "release-only CPU experiment, run explicitly with --release --ignored --nocapture"]
#[cfg(target_os = "linux")]
fn scoped_writer_release_cpu_comparison() {
    assert!(!cfg!(debug_assertions), "run with --release");
    use std::hint::black_box;
    for (name, models, scopes, batch) in [
        ("tiny", 1, 1, 4096),
        ("small", 32, 4, 512),
        ("large", 2048, 8, 8),
    ] {
        let replacement = benchmark_snapshot(models);
        let fixture = PersistedModelCatalogStore {
            scopes: (0..scopes)
                .map(|index| (format!("account::{index}"), benchmark_snapshot(models)))
                .collect(),
        };
        for scope in ["account::0", "api-key::new-endpoint"] {
            let mut legacy_times = Vec::new();
            let mut overlay_times = Vec::new();
            for round in 0..9 {
                for candidate in if round % 2 == 0 {
                    [false, true]
                } else {
                    [true, false]
                } {
                    // Parsing is identical for both paths. Prepare equally owned stores
                    // outside timing to isolate update + serialization + destruction CPU.
                    let stores: Vec<_> = (0..batch).map(|_| fixture.clone()).collect();
                    let start = thread_cpu_ns();
                    for mut store in stores {
                        if candidate {
                            let view = overlay(&mut store, scope, &replacement);
                            black_box(serde_json::to_vec(&view).unwrap());
                        } else {
                            store.scopes.insert(scope.to_string(), replacement.clone());
                            black_box(serde_json::to_vec(&store).unwrap());
                        }
                        black_box(store);
                    }
                    let elapsed = (thread_cpu_ns() - start) / batch;
                    if candidate {
                        overlay_times.push(elapsed);
                    } else {
                        legacy_times.push(elapsed);
                    }
                }
            }
            legacy_times.sort_unstable();
            overlay_times.sort_unstable();
            println!(
                "{name} scope={scope} legacy_ns={} overlay_ns={} ratio={:.4} legacy_samples={legacy_times:?} overlay_samples={overlay_times:?}",
                legacy_times[4],
                overlay_times[4],
                overlay_times[4] as f64 / legacy_times[4] as f64
            );
        }
    }
}

struct CatalogTestHome {
    previous: Option<std::ffi::OsString>,
    _temp: tempfile::TempDir,
    _lock: std::sync::MutexGuard<'static, ()>,
}

impl CatalogTestHome {
    fn new() -> Self {
        let lock = crate::storage::lock_test_env();
        let temp = tempfile::tempdir().unwrap();
        let previous = jcode_env::var_os("JCODE_HOME");
        crate::env::set_var("JCODE_HOME", temp.path());
        Self {
            previous,
            _temp: temp,
            _lock: lock,
        }
    }
}

impl Drop for CatalogTestHome {
    fn drop(&mut self) {
        if let Some(previous) = &self.previous {
            crate::env::set_var("JCODE_HOME", previous);
        } else {
            crate::env::remove_var("JCODE_HOME");
        }
    }
}

#[test]
fn borrowed_persistence_preserves_empty_timestamp_and_concurrent_scopes() {
    let _home = CatalogTestHome::new();
    let file_name = "borrowed-catalog-persistence.json";
    let path = model_catalog_cache_path(file_name).unwrap();
    let replacement = benchmark_snapshot(3);
    let persist = |scope: &str, models: &[String]| {
        persist_scoped_model_catalog(
            file_name,
            scope,
            models,
            &replacement.context_limits,
            &replacement.reasoning_efforts,
            &replacement.service_tiers,
            system_time_from_unix_secs(replacement.observed_at_unix_secs),
        );
    };
    persist("empty", &[]);
    assert!(!path.exists(), "empty input must not create a cache");
    persist("oauth::account", &replacement.models);
    persist("api-key::endpoint", &replacement.models);
    let before = std::fs::read(&path).unwrap();
    persist("oauth::account", &[]);
    assert_eq!(std::fs::read(&path).unwrap(), before);

    std::thread::scope(|threads| {
        for index in 0..8 {
            let persist = &persist;
            let models = &replacement.models;
            threads.spawn(move || persist(&format!("concurrent::{index}"), models));
        }
    });
    let store = load_persisted_model_catalog_store(file_name).unwrap();
    assert_eq!(
        store.scopes.len(),
        10,
        "serialized read-modify-write must retain every scope"
    );
    let expected = serde_json::to_value(&replacement).unwrap();
    for snapshot in store.scopes.values() {
        assert_eq!(serde_json::to_value(snapshot).unwrap(), expected);
    }

    let updated = vec!["updated-model".to_string()];
    persist("oauth::account", &updated);
    let store = load_persisted_model_catalog_store(file_name).unwrap();
    assert_eq!(store.scopes["oauth::account"].models, updated);
    assert_eq!(
        serde_json::to_value(&store.scopes["api-key::endpoint"]).unwrap(),
        expected
    );
    assert_eq!(
        store.scopes["oauth::account"].observed_at_unix_secs,
        replacement.observed_at_unix_secs
    );
}

#[test]
fn anthropic_snapshot_records_model_specific_reasoning_efforts() {
    let _home = CatalogTestHome::new();
    let catalog = AnthropicModelCatalog {
        available_models: ["claude-sonnet-4-6", "claude-opus-4-7", "claude-haiku-4-5"]
            .map(str::to_owned)
            .to_vec(),
        ..Default::default()
    };
    persist_anthropic_model_catalog_for_scope("oauth::test", &catalog);
    let store = load_persisted_model_catalog_store(ANTHROPIC_MODEL_CATALOG_CACHE_FILE).unwrap();
    let efforts = &store.scopes["oauth::test"].reasoning_efforts;
    assert_eq!(
        efforts["claude-sonnet-4-6"],
        ["none", "low", "medium", "high", "max"]
    );
    assert_eq!(
        efforts["claude-opus-4-7"],
        ["none", "low", "medium", "high", "xhigh", "max"]
    );
    assert!(!efforts.contains_key("claude-haiku-4-5"));
}

#[test]
fn owned_capability_reads_preserve_missing_empty_and_account_scopes() {
    let _home = CatalogTestHome::new();
    assert_eq!(cached_openai_reasoning_efforts_for_scope("missing"), None);
    assert_eq!(cached_openai_service_tiers_for_scope("missing"), None);
    let efforts = HashMap::from([
        (
            "future-model".to_string(),
            vec!["high".to_string(), "low".to_string()],
        ),
        ("explicit-empty".to_string(), Vec::new()),
    ]);
    let tiers = HashMap::from([
        ("future-model".to_string(), vec!["priority".to_string()]),
        ("denied".to_string(), Vec::new()),
    ]);
    let mut selected = snapshot(vec!["future-model".to_string()], HashMap::new());
    selected.reasoning_efforts = efforts.clone();
    selected.service_tiers = tiers.clone();
    let store = PersistedModelCatalogStore {
        scopes: HashMap::from([
            ("oauth::account".to_string(), selected),
            (
                "api-key::endpoint".to_string(),
                snapshot(vec!["other".to_string()], HashMap::new()),
            ),
        ]),
    };
    save_persisted_model_catalog_store(OPENAI_MODEL_CATALOG_CACHE_FILE, &store);
    let path = model_catalog_cache_path(OPENAI_MODEL_CATALOG_CACHE_FILE).unwrap();
    let before = std::fs::read(&path).unwrap();
    for _ in 0..2 {
        assert_eq!(
            cached_openai_reasoning_efforts_for_scope("oauth::account"),
            Some(efforts.clone())
        );
        assert_eq!(
            cached_openai_service_tiers_for_scope("oauth::account"),
            Some(tiers.clone())
        );
        assert_eq!(
            cached_openai_reasoning_efforts_for_scope("api-key::endpoint"),
            None
        );
        assert_eq!(
            cached_openai_service_tiers_for_scope("api-key::endpoint"),
            Some(HashMap::new())
        );
        assert_eq!(cached_openai_reasoning_efforts_for_scope("missing"), None);
        assert_eq!(cached_openai_service_tiers_for_scope("missing"), None);
    }
    assert_eq!(std::fs::read(&path).unwrap(), before);
}

fn snapshot(
    models: Vec<String>,
    context_limits: HashMap<String, usize>,
) -> PersistedModelCatalogScope {
    PersistedModelCatalogScope {
        models,
        context_limits,
        reasoning_efforts: HashMap::new(),
        service_tiers: HashMap::new(),
        observed_at_unix_secs: observed_at_unix_secs(SystemTime::now()) - 5,
    }
}

#[path = "hydration_tests.rs"]
mod hydration;
