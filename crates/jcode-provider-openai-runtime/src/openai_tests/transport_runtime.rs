// Purpose: Exercise automatic transport preference and cooldown scaling alongside opt-in live catalog checks.
// Invariants: Failure streaks change cooldowns by reason and model. Live checks stay ignored by default.
// Outbound module/file tree:
// crates/jcode-provider-openai-runtime/src/openai_tests/transport_runtime.rs
// ├── crates/jcode-base/src/provider/models.rs
// ├── crates/jcode-base/src/provider/models/model_catalog_state.rs
// ├── crates/jcode-provider-openai-runtime/src/lib.rs
// ├── crates/jcode-provider-openai-runtime/src/openai/websocket_health.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_tests.rs
// ├── crates/jcode-provider-openai-runtime/src/request_modes.rs
// ├── external: anyhow [test]
// ├── external: std [test]
// └── external: tokio [test]

#[tokio::test]
#[ignore = "requires real OpenAI OAuth credentials"]
async fn live_openai_catalog_lists_gpt_5_4_family() -> Result<()> {
    let Some(catalog) = live_openai_catalog().await? else {
        eprintln!("skipping live OpenAI catalog test: no real OAuth credentials");
        return Ok(());
    };

    jcode_base::provider::populate_context_limits(catalog.context_limits.clone());
    jcode_base::provider::populate_account_models(catalog.available_models.clone());

    assert!(
        catalog
            .available_models
            .iter()
            .any(|model| model.starts_with("gpt-5.4")),
        "expected GPT-5.4 family in live catalog, got {:?}",
        catalog.available_models
    );
    assert!(
        jcode_base::provider::known_openai_model_ids()
            .iter()
            .any(|model| model == "gpt-5.4"),
        "expected GPT-5.4 in display model list"
    );

    let reports_long_context = catalog
        .context_limits
        .get("gpt-5.4")
        .copied()
        .unwrap_or_default()
        >= 1_000_000;
    assert_eq!(
        jcode_base::provider::known_openai_model_ids()
            .iter()
            .any(|model| model == "gpt-5.4[1m]"),
        reports_long_context,
        "displayed 1m alias should follow the live catalog"
    );

    Ok(())
}

#[tokio::test]
#[ignore = "requires real OpenAI OAuth credentials"]
async fn live_openai_gpt_5_4_and_fast_requests_succeed() -> Result<()> {
    let Some(catalog) = live_openai_catalog().await? else {
        eprintln!("skipping live OpenAI response test: no real OAuth credentials");
        return Ok(());
    };
    jcode_base::provider::populate_context_limits(catalog.context_limits.clone());
    jcode_base::provider::populate_account_models(catalog.available_models.clone());

    let Some(plain_response) = live_openai_smoke("gpt-5.4", "JCODE_GPT54_OK").await? else {
        eprintln!("skipping live OpenAI response test: no real OAuth credentials");
        return Ok(());
    };
    assert!(
        plain_response.contains("JCODE_GPT54_OK"),
        "unexpected GPT-5.4 response: {}",
        plain_response
    );

    if catalog
        .available_models
        .iter()
        .any(|model| model == "gpt-5.3-codex-spark")
    {
        let Some(fast_response) =
            live_openai_smoke("gpt-5.3-codex-spark", "JCODE_GPT53_SPARK_OK").await?
        else {
            eprintln!("skipping live OpenAI fast-model test: no real OAuth credentials");
            return Ok(());
        };
        assert!(
            fast_response.contains("JCODE_GPT53_SPARK_OK"),
            "unexpected gpt-5.3-codex-spark response: {}",
            fast_response
        );
    }

    if jcode_base::provider::known_openai_model_ids()
        .iter()
        .any(|model| model == "gpt-5.4[1m]")
    {
        let Some(long_context_response) =
            live_openai_smoke("gpt-5.4[1m]", "JCODE_GPT54_1M_OK").await?
        else {
            eprintln!("skipping live OpenAI 1m test: no real OAuth credentials");
            return Ok(());
        };
        assert!(
            long_context_response.contains("JCODE_GPT54_1M_OK"),
            "unexpected GPT-5.4[1m] response: {}",
            long_context_response
        );
    }

    Ok(())
}

#[test]
fn test_should_prefer_websocket_enabled_for_named_models() {
    assert!(OpenAIProvider::should_prefer_websocket(
        "gpt-5.3-codex-spark"
    ));
    assert!(OpenAIProvider::should_prefer_websocket("gpt-5.3-codex"));
    assert!(OpenAIProvider::should_prefer_websocket("gpt-5"));
    assert!(OpenAIProvider::should_prefer_websocket("codex-mini"));
    assert!(!OpenAIProvider::should_prefer_websocket(""));
}

#[test]
fn test_openai_transport_mode_defaults_to_auto() {
    let mode = OpenAITransportMode::from_config(None);
    assert_eq!(mode.as_str(), "auto");
}

#[test]
fn test_openai_transport_mode_auto_prefers_websocket_for_openai_models() {
    let mode = OpenAITransportMode::from_config(Some("auto"));
    assert_eq!(mode.as_str(), "auto");
    assert!(OpenAIProvider::should_prefer_websocket("gpt-5.4"));
}

#[tokio::test]
async fn test_record_websocket_fallback_sets_cooldown_for_auto_default_models() {
    let cooldowns = Arc::new(RwLock::new(HashMap::new()));
    let streaks = Arc::new(RwLock::new(HashMap::new()));
    let model = "gpt-5.4";

    let (streak, cooldown) = record_websocket_fallback(
        &cooldowns,
        &streaks,
        model,
        WebsocketFallbackReason::StreamTimeout,
    )
    .await;
    assert_eq!(streak, 1);
    assert_eq!(
        cooldown,
        Duration::from_secs(WEBSOCKET_MODEL_COOLDOWN_BASE_SECS)
    );
    assert!(
        websocket_cooldown_remaining(&cooldowns, model)
            .await
            .is_some(),
        "auto websocket default must still be guarded by cooldown after fallback"
    );
}

#[tokio::test]
async fn test_websocket_cooldown_helpers_set_clear_and_expire() {
    let cooldowns = Arc::new(RwLock::new(HashMap::new()));
    let model = "gpt-5.3-codex";

    assert!(
        websocket_cooldown_remaining(&cooldowns, model)
            .await
            .is_none()
    );

    set_websocket_cooldown(&cooldowns, model).await;
    let remaining = websocket_cooldown_remaining(&cooldowns, model).await;
    assert!(remaining.is_some());

    clear_websocket_cooldown(&cooldowns, model).await;
    assert!(
        websocket_cooldown_remaining(&cooldowns, model)
            .await
            .is_none()
    );

    {
        let mut guard = cooldowns.write().await;
        guard.insert(model.to_string(), Instant::now() - Duration::from_secs(1));
    }
    assert!(
        websocket_cooldown_remaining(&cooldowns, model)
            .await
            .is_none()
    );
    assert!(!cooldowns.read().await.contains_key(model));
}

#[test]
fn test_websocket_cooldown_for_streak_scales_and_caps() {
    assert_eq!(
        websocket_cooldown_for_streak(1, WebsocketFallbackReason::StreamTimeout),
        Duration::from_secs(WEBSOCKET_MODEL_COOLDOWN_BASE_SECS)
    );
    assert_eq!(
        websocket_cooldown_for_streak(2, WebsocketFallbackReason::StreamTimeout),
        Duration::from_secs(WEBSOCKET_MODEL_COOLDOWN_BASE_SECS * 2)
    );
    assert_eq!(
        websocket_cooldown_for_streak(3, WebsocketFallbackReason::StreamTimeout),
        Duration::from_secs(WEBSOCKET_MODEL_COOLDOWN_BASE_SECS * 4)
    );
    assert_eq!(
        websocket_cooldown_for_streak(32, WebsocketFallbackReason::StreamTimeout),
        Duration::from_secs(WEBSOCKET_MODEL_COOLDOWN_MAX_SECS)
    );
}

#[test]
fn test_websocket_cooldown_for_reason_adjusts_by_failure_type() {
    assert_eq!(
        websocket_cooldown_for_streak(1, WebsocketFallbackReason::ConnectTimeout),
        Duration::from_secs((WEBSOCKET_MODEL_COOLDOWN_BASE_SECS / 2).max(1))
    );
    assert_eq!(
        websocket_cooldown_for_streak(1, WebsocketFallbackReason::ServerRequestedHttps),
        Duration::from_secs(WEBSOCKET_MODEL_COOLDOWN_BASE_SECS * 5)
    );
    assert_eq!(
        websocket_cooldown_for_streak(32, WebsocketFallbackReason::ServerRequestedHttps),
        Duration::from_secs(WEBSOCKET_MODEL_COOLDOWN_MAX_SECS * 3)
    );
}

#[tokio::test]
async fn test_record_websocket_fallback_tracks_streak_and_cooldown() {
    let cooldowns = Arc::new(RwLock::new(HashMap::new()));
    let streaks = Arc::new(RwLock::new(HashMap::new()));
    let model = "gpt-5.3-codex-spark";

    let (streak1, cooldown1) = record_websocket_fallback(
        &cooldowns,
        &streaks,
        model,
        WebsocketFallbackReason::StreamTimeout,
    )
    .await;
    assert_eq!(streak1, 1);
    assert_eq!(
        cooldown1,
        Duration::from_secs(WEBSOCKET_MODEL_COOLDOWN_BASE_SECS)
    );
    let remaining1 = websocket_cooldown_remaining(&cooldowns, model)
        .await
        .expect("cooldown should be set");
    assert!(remaining1 <= cooldown1);

    let (streak2, cooldown2) = record_websocket_fallback(
        &cooldowns,
        &streaks,
        model,
        WebsocketFallbackReason::StreamTimeout,
    )
    .await;
    assert_eq!(streak2, 2);
    assert_eq!(
        cooldown2,
        Duration::from_secs(WEBSOCKET_MODEL_COOLDOWN_BASE_SECS * 2)
    );
    let remaining2 = websocket_cooldown_remaining(&cooldowns, model)
        .await
        .expect("cooldown should be set");
    assert!(remaining2 <= cooldown2);

    record_websocket_success(&cooldowns, &streaks, model).await;
    assert!(
        websocket_cooldown_remaining(&cooldowns, model)
            .await
            .is_none()
    );
    let normalized = normalize_transport_model(model).expect("normalized model");
    assert!(!streaks.read().await.contains_key(&normalized));
}
