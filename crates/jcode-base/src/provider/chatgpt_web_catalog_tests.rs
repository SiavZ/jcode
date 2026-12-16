// Purpose: Check ChatGPT Web catalogs, effort routing, and session serialization.
// Invariants: Fixtures cover unsafe slugs, per-model thinking levels, picker fallback and mutual exclusion between discovery and requests.
// Outbound module/file tree:
// crates/jcode-base/src/provider/chatgpt_web_catalog_tests.rs
// ├── crates/jcode-base/src/provider/chatgpt_web.rs
// ├── crates/jcode-base/src/provider/chatgpt_web_tests.rs
// ├── crates/jcode-base/src/provider/models.rs
// ├── external: anyhow [test]
// ├── external: async_trait [test]
// ├── external: serde_json [test]
// ├── external: std [test]
// └── external: tokio [test]

fn catalog_fixture() -> serde_json::Value {
    let thinking = |slug: &str, title: &str, ctx: usize| {
        json!({"slug":slug,"title":title,"reasoningType":"reasoning","contextTokens":ctx,"workMode":false,
        "efforts":[{"value":"min"},{"value":"standard"},{"value":"extended"},{"value":"max"}],"tools":["tools","search","canvas"],"imageInput":true})
    };
    let plain = |slug: &str, title: &str, kind: &str, ctx: usize| json!({"slug":slug,"title":title,"reasoningType":kind,"contextTokens":ctx,"workMode":false,"efforts":[],"tools":["search"],"imageInput":true});
    json!({
        "versions":[
            {"id":"latest","title":"GPT-6","presets":[
                {"title":"Instant","slug":"gpt-6-instant","effort":null,"lane":"instant"},
                {"title":"Medium","slug":"gpt-6-thinking","effort":"standard","lane":"thinking"},
                {"title":"High","slug":"gpt-6-thinking","effort":"extended","lane":"thinking"},
                {"title":"Extra High","slug":"gpt-6-thinking","effort":"max","lane":"thinking"},
                {"title":"Pro","slug":"gpt-6-pro","effort":null,"lane":"pro"}]},
            {"id":"5.6","title":"GPT-5.6 Sol","presets":[
                {"title":"Instant","slug":"gpt-5-6-instant","effort":null,"lane":"instant"},
                {"title":"Medium","slug":"gpt-5-6-thinking","effort":"standard","lane":"thinking"}]}],
        "models":[
            plain("gpt-6","GPT-6","auto",52815),
            plain("gpt-6-instant","GPT-6","none",52815),
            thinking("gpt-6-thinking","GPT-6",262144),
            {"slug":"gpt-6-pro","title":"GPT-6 Pro","reasoningType":"pro","contextTokens":410000,"workMode":false,"efforts":[{"value":"standard"}],"tools":["search"],"imageInput":true},
            plain("gpt-6-mini","GPT-6","none",137000),
            plain("gpt-6-t-mini","GPT-6","reasoning",262144),
            plain("gpt-5-6-instant","GPT-5.6 Sol","none",52815),
            thinking("gpt-5-6-thinking","GPT-5.6 Sol",262144),
            plain("gpt-5-3-mini","GPT-5.3 Mini","none",52815),
            {"slug":"gpt-6.1-sol-wm","title":"GPT-6.1 Sol","reasoningType":"reasoning","contextTokens":262144,"workMode":true,"efforts":[{"value":"min"}],"tools":[],"imageInput":true},
            plain("research","Deep Research","none",34815)
        ]
    })
}

#[test]
fn catalog_routes_cover_every_served_model_and_thinking_level() {
    let snapshot = parse_catalog(catalog_fixture()).unwrap();
    let routes: Vec<_> = snapshot.models.iter().map(|m| m.model.as_str()).collect();
    // Existing route IDs stay stable; minis appear; work-mode, auto,
    // research and models that fail in Temporary Chat do not.
    assert_eq!(
        routes,
        [
            "gpt-6[web]",
            "gpt-5.6-sol[web]",
            "gpt-6-mini[web]",
            "gpt-6-thinking-mini[web]",
        ]
    );
    let gpt6: Vec<_> = snapshot.reasoning["gpt-6[web]"]
        .iter()
        .map(|o| {
            (
                o.value.as_str(),
                o.label.as_str(),
                o.upstream.as_deref().unwrap(),
                o.context_tokens.unwrap(),
            )
        })
        .collect();
    assert_eq!(
        gpt6,
        [
            ("none", "Instant", "gpt-6-instant", 52815),
            ("low", "Light", "gpt-6-thinking:min", 262144),
            ("medium", "Medium", "gpt-6-thinking:standard", 262144),
            ("high", "High", "gpt-6-thinking:extended", 262144),
            ("xhigh", "Extra High", "gpt-6-thinking:max", 262144),
            ("max", "Pro", "gpt-6-pro:standard", 410000),
        ]
    );
    let gpt6_model = &snapshot.models[0];
    assert_eq!(gpt6_model.slug.as_deref(), Some("gpt-6-thinking"));
    assert_eq!(gpt6_model.context_tokens, Some(262144));
    assert_eq!(
        gpt6_model.detail,
        "52K-410K context · Pro runs in the background"
    );
    assert_eq!(
        snapshot.models[2].detail,
        "ChatGPT model gpt-6-mini · 137K context"
    );
    assert!(gpt6_model.image_input);
    assert!(gpt6_model.capabilities.contains(&"web search".to_string()));
    // A family without Pro in its presets does not invent one.
    assert!(
        !snapshot.reasoning["gpt-5.6-sol[web]"]
            .iter()
            .any(|o| o.value == "max")
    );
    assert!(
        snapshot.reasoning["gpt-5.6-sol[web]"]
            .iter()
            .any(|o| o.value == "low" && o.upstream.as_deref() == Some("gpt-5-6-thinking:min"))
    );
}

#[test]
fn catalog_request_routes_and_context_follow_the_selected_effort() {
    let _home = HomeGuard::new();
    store_cache(parse_catalog(catalog_fixture()).unwrap());
    assert_eq!(
        request_route("gpt-6[web]", Some("low")),
        Some(("gpt-6-thinking".to_string(), Some("min".to_string())))
    );
    assert_eq!(
        request_route("gpt-6[web]", Some("none")),
        Some(("gpt-6-instant".to_string(), None))
    );
    assert_eq!(
        request_route("gpt-6[web]", Some("max")),
        Some(("gpt-6-pro".to_string(), Some("standard".to_string())))
    );
    // Unknown or missing efforts fall back to Medium, never to Pro.
    assert_eq!(
        request_route("gpt-6[web]", None),
        Some(("gpt-6-thinking".to_string(), Some("standard".to_string())))
    );
    assert_eq!(
        request_route("gpt-6-mini[web]", Some("high")),
        Some(("gpt-6-mini".to_string(), None))
    );
    assert_eq!(context_tokens("gpt-6[web]", Some("none")), Some(52815));
    assert_eq!(context_tokens("gpt-6[web]", Some("high")), Some(262144));
    assert_eq!(context_tokens("gpt-6[web]", Some("max")), Some(410000));
    // The shared resolver (remote panels, compaction) uses the catalog,
    // not the GPT-6 API family's 1M fallback.
    assert_eq!(
        crate::provider::context_limit_for_model_with_provider("gpt-6[web]", Some("OpenAI")),
        Some(262144)
    );
    assert_eq!(
        crate::provider::context_limit_for_model_with_provider("gpt-6-mini[web]", Some("OpenAI")),
        Some(137000)
    );
    assert_eq!(request_route("gpt-9[web]", None), None);
    // Picker-only snapshots (old caches) have no request routes.
    store_cache(observed_gpt6());
    assert_eq!(request_route("gpt-6[web]", Some("medium")), None);
}

#[test]
fn catalog_rejects_unsafe_slugs_and_empty_catalogs() {
    let mut bad = catalog_fixture();
    bad["models"][2]["slug"] = json!("gpt-6-thinking\"; drop");
    bad["versions"][0]["presets"][1]["slug"] = json!("gpt-6-thinking\"; drop");
    let snapshot = parse_catalog(bad).unwrap();
    assert!(
        snapshot.reasoning["gpt-6[web]"].iter().all(|o| !o
            .upstream
            .as_deref()
            .unwrap()
            .contains('"'))
    );
    assert!(parse_catalog(json!({"versions":[],"models":[]})).is_err());
}

#[tokio::test]
async fn discovery_prefers_the_catalog_and_falls_back_to_the_picker() {
    struct CatalogPage {
        catalog_ok: bool,
        ops: std::sync::Mutex<Vec<String>>,
    }
    #[async_trait::async_trait]
    impl DiscoveryPage for CatalogPage {
        async fn ui(&self, request: serde_json::Value) -> Result<serde_json::Value> {
            let op = request["op"].as_str().unwrap().to_string();
            self.ops.lock().unwrap().push(op.clone());
            match op.as_str() {
                "catalog" if self.catalog_ok => Ok(catalog_fixture()),
                "catalog" => anyhow::bail!("HTTP 403"),
                "discover" => Ok(
                    json!({"models":[{"label":"GPT-6","available":true,"detail":"","reasoning_options":[]}]}),
                ),
                "probe" => Ok(
                    json!({"reasoning_options":[{"value":"none","label":"Instant","available":true}]}),
                ),
                other => panic!("unexpected {other}"),
            }
        }
    }
    let page = CatalogPage {
        catalog_ok: true,
        ops: Default::default(),
    };
    let snapshot = discover_on(&page).await.unwrap();
    assert_eq!(
        *page.ops.lock().unwrap(),
        ["catalog"],
        "no picker clicks when the catalog works"
    );
    assert_eq!(snapshot.models.len(), 4);
    let page = CatalogPage {
        catalog_ok: false,
        ops: Default::default(),
    };
    let snapshot = discover_on(&page).await.unwrap();
    assert_eq!(*page.ops.lock().unwrap(), ["catalog", "discover", "probe"]);
    assert_eq!(snapshot.models[0].model, "gpt-6[web]");
}

#[tokio::test]
async fn chatgpt_web_session_lock_serializes_runtime_and_discovery() {
    let guard = lock_session().await;
    assert!(
        tokio::time::timeout(std::time::Duration::from_millis(10), lock_session())
            .await
            .is_err()
    );
    drop(guard);
    assert!(
        tokio::time::timeout(std::time::Duration::from_millis(100), lock_session())
            .await
            .is_ok()
    );
}
