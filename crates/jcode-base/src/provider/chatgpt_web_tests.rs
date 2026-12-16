// Purpose: Check ChatGPT Web discovery, cached availability, and model identity.
// Invariants: Failed refreshes preserve observed availability. Invalid snapshots and malformed effort labels must not enter the picker.
// Outbound module/file tree:
// crates/jcode-base/src/provider/chatgpt_web_tests.rs
// ├── crates/jcode-base/src/config.rs
// ├── crates/jcode-base/src/env.rs
// ├── crates/jcode-base/src/provider/catalog_routes.rs
// ├── crates/jcode-base/src/provider/chatgpt_web.rs
// ├── crates/jcode-base/src/provider/chatgpt_web_catalog_tests.rs
// ├── crates/jcode-base/src/provider/chatgpt_web_instance.rs
// ├── crates/jcode-base/src/provider/mod.rs
// ├── crates/jcode-base/src/provider/models.rs
// ├── crates/jcode-base/src/provider/route_builders.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-env/src/lib.rs
// ├── crates/jcode-provider-core/src/lib.rs
// ├── external: ChatGPT Web [test]
// ├── external: anyhow [test]
// ├── external: async_trait [test]
// ├── external: serde_json [test]
// ├── external: std [test]
// ├── external: tempfile [test]
// └── external: tokio [test]

use super::*;
use serde_json::json;

struct HomeGuard {
    previous: Option<std::ffi::OsString>,
    _temp: tempfile::TempDir,
    _lock: std::sync::MutexGuard<'static, ()>,
}

impl HomeGuard {
    fn new() -> Self {
        let lock = crate::storage::lock_test_env();
        let temp = tempfile::tempdir().unwrap();
        let previous = jcode_env::var_os("JCODE_HOME");
        crate::env::set_var("JCODE_HOME", temp.path());
        // These tests cover an opted-in user; the opt-out has its own test.
        crate::config::Config::set_chatgpt_web_enabled(true).unwrap();
        crate::config::Config::invalidate_cache();
        Self {
            previous,
            _temp: temp,
            _lock: lock,
        }
    }
}
impl Drop for HomeGuard {
    fn drop(&mut self) {
        match &self.previous {
            Some(value) => crate::env::set_var("JCODE_HOME", value),
            None => crate::env::remove_var("JCODE_HOME"),
        }
    }
}

#[test]
fn chatgpt_web_legacy_fixed_ids_map_to_their_family_and_power() {
    assert_eq!(
        legacy_web_alias("gpt-6-thinking[web]"),
        Some(("gpt-6[web]", "medium"))
    );
    assert_eq!(
        legacy_web_alias(crate::provider::CHATGPT_WEB_MODEL),
        Some(("gpt-5.6-sol[web]", "max"))
    );
    assert_eq!(legacy_web_alias("gpt-6[web]"), None);
    for (legacy, (family, _)) in [
        "gpt-6-pro[web]",
        "gpt-6-instant[web]",
        "gpt-5.6-thinking[web]",
        "gpt-5.6-instant[web]",
    ]
    .into_iter()
    .filter_map(|id| legacy_web_alias(id).map(|alias| (id, alias)))
    {
        assert!(jcode_provider_core::is_chatgpt_web_model(legacy));
        assert_eq!(
            jcode_provider_core::normalize_chatgpt_web_model_label(
                family.trim_end_matches("[web]")
            )
            .as_deref(),
            Some(family)
        );
    }
}

#[tokio::test]
async fn chatgpt_web_turned_off_hides_cached_models_and_never_starts_a_browser() {
    let _home = HomeGuard::new();
    let snapshot = parse_discovery(
        json!({"models":[{"label":"GPT-6","available":true,"detail":"","reasoning_options":[]}]}),
    )
    .unwrap();
    store_cache(snapshot);
    assert!(find_model("gpt-6[web]").is_some());

    crate::config::Config::set_chatgpt_web_enabled(false).unwrap();
    crate::config::Config::invalidate_cache();
    assert!(cached_models().is_empty());
    assert!(find_model("gpt-6[web]").is_none());
    let error = refresh_models().await.unwrap_err().to_string();
    assert_eq!(error, super::super::chatgpt_web_instance::DISABLED_MESSAGE);
    // The refused refresh is not recorded as a failure against the cache.
    assert!(load_cache().snapshot.last_refresh_error.is_none());

    crate::config::Config::set_chatgpt_web_enabled(true).unwrap();
    crate::config::Config::invalidate_cache();
    assert!(find_model("gpt-6[web]").unwrap().available);
}

#[test]
fn chatgpt_web_cache_restart_keeps_observed_models_and_drops_slug_mappings() {
    let _home = HomeGuard::new();
    assert!(cached_models().is_empty());
    let snapshot = parse_discovery(json!({"models":[{"label":"GPT-6","available":true,"detail":"","reasoning_options":[{"value":"none","label":"Instant","available":true}]}]})).unwrap();
    store_cache(snapshot);
    assert!(find_model("gpt-6[web]").unwrap().available);
    assert!(cached_reasoning_options("gpt-6[web]")[0].available);
    assert!(super::super::known_openai_model_ids().contains(&"gpt-6[web]".to_string()));
    let routes = super::super::simplified_model_routes_for_picker("OpenAI", "", Vec::new());
    assert_eq!(routes.len(), 1);
    assert_eq!(routes[0].api_method, "chatgpt-web");
    assert!(routes[0].available);
    assert_eq!(
        super::super::openrouter_catalog_model_id("gpt-6[web]"),
        None
    );
    *CACHE.lock().unwrap() = Cache::default();
    assert!(find_model("gpt-6[web]").unwrap().available);
    assert!(cached_reasoning_options("gpt-6[web]")[0].available);
    assert!(find_model("gpt-6").is_none());
    let mut cache = load_cache().snapshot;
    cache.models[0]
        .expected_upstream_models
        .push("invented".to_string());
    store_cache(cache);
    assert!(
        find_model("gpt-6[web]")
            .unwrap()
            .expected_upstream_models
            .is_empty()
    );
    store_cache(Snapshot {
        version: 1,
        ..Default::default()
    });
    assert!(cached_models().is_empty());
}

#[tokio::test]
#[ignore = "requires jcode's private ChatGPT browser profile to be signed in; reads the picker in an owned Temporary Chat tab and never sends a message"]
async fn chatgpt_web_live_catalog_discovers_models_and_reasoning_without_messages() {
    let models = refresh_models().await.unwrap();
    assert!(!models.is_empty());
    for model in models.iter().filter(|model| model.available) {
        assert!(model.expected_upstream_models.is_empty());
        let options = cached_reasoning_options(&model.model);
        assert!(!options.is_empty(), "{}: {options:?}", model.model);
        assert!(
            options.iter().all(|option| option.available),
            "{}: {options:?}",
            model.model
        );
        eprintln!("{model:?}\nreasoning={options:?}");
    }
}

struct FakePage {
    ops: std::sync::Mutex<Vec<String>>,
    fail_probe: bool,
}

#[async_trait::async_trait]
impl DiscoveryPage for FakePage {
    async fn ui(&self, request: serde_json::Value) -> Result<serde_json::Value> {
        let op = request["op"].as_str().unwrap().to_string();
        if op == "catalog" {
            // This fake exercises the picker fallback path.
            anyhow::bail!("catalog unavailable");
        }
        self.ops.lock().unwrap().push(op.clone());
        match op.as_str() {
            "discover" => Ok(json!({"models":[
                {"label":"GPT-6","available":true,"detail":"","reasoning_options":[]},
                {"label":"GPT-5.6 Sol","available":false,"detail":"Locked","reasoning_options":[]}
            ]})),
            "probe" => {
                assert_eq!(request["label"], "GPT-6", "locked models are never probed");
                if self.fail_probe {
                    anyhow::bail!("probe failed");
                }
                Ok(
                    json!({"reasoning_options":[{"value":"none","label":"Instant","available":true}]}),
                )
            }
            other => panic!("unexpected discovery op {other}"),
        }
    }
}

#[tokio::test]
async fn chatgpt_web_prefetch_without_native_provider_discovers_catalog() {
    let page = FakePage {
        ops: Default::default(),
        fail_probe: false,
    };
    let mut observed = None;
    super::super::prefetch_openai_or_web_catalog(None, async {
        observed = Some(discover_on(&page).await?);
        Ok(())
    })
    .await
    .unwrap();
    let snapshot = observed.expect("browser-only catalog refresh must run without native auth");
    assert_eq!(snapshot.models[0].model, "gpt-6[web]");
    assert!(snapshot.models[0].available);
    assert!(!snapshot.models[1].available);
}

#[tokio::test]
async fn chatgpt_web_discovery_probes_each_available_model_and_fails_closed_on_probe_error() {
    for fail_probe in [true, false] {
        let page = FakePage {
            ops: Default::default(),
            fail_probe,
        };
        let result = discover_on(&page).await;
        assert_eq!(*page.ops.lock().unwrap(), ["discover", "probe"]);
        if fail_probe {
            assert!(result.is_err());
        } else {
            assert_eq!(result.unwrap().reasoning["gpt-6[web]"][0].value, "none");
        }
    }
}

fn observed_gpt6() -> Snapshot {
    parse_discovery(json!({"models":[{"label":"GPT-6","available":true,"detail":"","reasoning_options":[{"value":"medium","label":"Medium","available":true}]}]})).unwrap()
}

#[tokio::test]
async fn chatgpt_web_failed_or_running_refresh_keeps_last_observed_availability() {
    let _home = HomeGuard::new();
    record_refresh(async { Ok(observed_gpt6()) }).await.unwrap();
    let error = record_refresh(async {
        // A slow live discovery must not hide routes while it runs.
        assert!(find_model("gpt-6[web]").unwrap().available);
        anyhow::bail!("Evaluate error: ChatGPT did not finish opening the model picker")
    })
    .await
    .unwrap_err();
    assert!(error.to_string().contains("model picker"));
    let model = find_model("gpt-6[web]").unwrap();
    assert!(model.available, "{model:?}");
    assert!(model.detail.contains("last refresh failed"), "{model:?}");
    assert!(cached_reasoning_options("gpt-6[web]")[0].available);
    let routes = super::super::simplified_model_routes_for_picker("OpenAI", "", Vec::new());
    assert!(routes[0].available);
    record_refresh(async { Ok(observed_gpt6()) }).await.unwrap();
    assert!(
        !find_model("gpt-6[web]")
            .unwrap()
            .detail
            .contains("refresh failed")
    );
}

#[tokio::test]
async fn chatgpt_web_picker_fallback_keeps_the_last_full_catalog() {
    let _home = HomeGuard::new();
    let catalog = parse_catalog(catalog_fixture()).unwrap();
    let routes = catalog.models.len();
    record_refresh(async { Ok(catalog) }).await.unwrap();
    let picker = parse_discovery(json!({"models":[
        {"label":"GPT-6","available":true,"detail":"","reasoning_options":[]},
        {"label":"GPT-7","available":true,"detail":"","reasoning_options":[]}
    ]}))
    .unwrap();
    let models = record_refresh(async { Ok(picker) }).await.unwrap();
    assert_eq!(models.len(), routes + 1, "{models:?}");
    assert_eq!(models.iter().filter(|m| m.slug.is_none()).count(), 1);
    assert!(find_model("gpt-7[web]").is_some_and(|m| m.available));
    assert!(
        find_model("gpt-7[web]")
            .unwrap()
            .detail
            .contains("catalog unavailable")
    );
    // Picker-only routes follow the latest picker, not the first one.
    let picker = parse_discovery(json!({"models":[
        {"label":"GPT-7","available":false,"detail":"","reasoning_options":[]}
    ]}))
    .unwrap();
    let models = record_refresh(async { Ok(picker) }).await.unwrap();
    assert_eq!(models.len(), routes + 1, "{models:?}");
    assert!(!find_model("gpt-7[web]").unwrap().available);
}

#[test]
fn chatgpt_web_last_observed_availability_survives_age_and_restart() {
    let _home = HomeGuard::new();
    let mut snapshot = observed_gpt6();
    snapshot.observed_at = now_secs() - 24 * 60 * 60;
    store_cache(snapshot);
    *CACHE.lock().unwrap() = Cache::default();
    assert!(find_model("gpt-6[web]").unwrap().available);
    assert!(cached_reasoning_options("gpt-6[web]")[0].available);
}

#[test]
fn chatgpt_web_discovery_preserves_picker_labels_and_per_model_efforts() {
    let result = parse_discovery(json!({"models":[
        {"label":"GPT-6","available":true,"detail":"", "reasoning_options":[
            {"value":"none","label":"Instant","available":true},
            {"value":"max","label":"Pro","available":true}]},
        {"label":"GPT-5.6 Sol","available":true,"detail":"", "reasoning_options":[
            {"value":"medium","label":"Medium","available":true}]},
        {"label":"GPT-5.5","available":true,"detail":"Leaving on October 14", "reasoning_options":[]}
    ]})).unwrap();
    assert_eq!(
        result
            .models
            .iter()
            .map(|m| m.model.as_str())
            .collect::<Vec<_>>(),
        ["gpt-6[web]", "gpt-5.6-sol[web]", "gpt-5.5[web]"]
    );
    assert_eq!(result.models[2].detail, "Leaving on October 14");
    assert!(
        result
            .models
            .iter()
            .all(|m| m.expected_upstream_models.is_empty())
    );
    assert_eq!(result.reasoning["gpt-6[web]"].len(), 2);
    assert_eq!(result.reasoning["gpt-5.6-sol[web]"].len(), 1);
}

#[test]
fn chatgpt_web_discovery_rejects_malformed_labels_and_efforts() {
    assert!(parse_discovery(json!({"models":[{"label":"GPT-6/unsafe","available":true,"detail":"","reasoning_options":[]}]})).is_err());
    assert!(parse_discovery(json!({"models":[{"label":"GPT-6","available":true,"detail":"","reasoning_options":[{"value":"max","label":"Instant","available":true}]}]})).is_err());
    assert!(parse_discovery(json!({"models":[{"label":"GPT-6","available":true,"detail":"","reasoning_options":[]},{"label":"GPT-6","available":false,"detail":"disabled","reasoning_options":[]}]})).is_err());
}

#[test]
fn chatgpt_web_snapshot_keeps_observed_availability_and_rejects_unknown_versions() {
    let mut snapshot = parse_discovery(json!({"models":[
        {"label":"GPT-6","available":true,"detail":"","reasoning_options":[{"value":"none","label":"Instant","available":true}]},
        {"label":"GPT-5.6 Sol","available":false,"detail":"Locked","reasoning_options":[]}
    ]})).unwrap();
    snapshot.observed_at = 100;
    let models = snapshot_models(&snapshot);
    assert!(models[0].available);
    // Picker-observed locks stay locked; persistence never grants access.
    assert!(!models[1].available);
    assert!(
        snapshot_models(&Snapshot {
            version: 99,
            ..snapshot.clone()
        })
        .is_empty()
    );
    snapshot.last_refresh_error = Some("bridge failed".to_string());
    let models = snapshot_models(&snapshot);
    assert!(models[0].available);
    assert_eq!(models[0].detail, "last refresh failed: bridge failed");
    assert_eq!(
        models[1].detail,
        "Locked · last refresh failed: bridge failed"
    );
    assert!(snapshot.reasoning["gpt-6[web]"][0].available);
}

include!("chatgpt_web_catalog_tests.rs");
