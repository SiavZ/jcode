// Purpose: Exercise Fable support, error classification, fallback ordering and scoped usage.
// Invariants: Keep unrelated HTTP errors out of automatic recovery and exclude retired models.
// Outbound module/file tree:
// crates/jcode-provider-anthropic-runtime/src/anthropic_tests/models.rs
// ├── crates/jcode-base/src/lib.rs
// ├── crates/jcode-provider-anthropic-runtime/src/effort.rs
// ├── crates/jcode-provider-anthropic-runtime/src/error_classification.rs
// ├── crates/jcode-provider-anthropic-runtime/src/instance.rs
// ├── crates/jcode-provider-anthropic-runtime/src/lib.rs
// ├── crates/jcode-provider-anthropic-runtime/src/provider.rs
// ├── crates/jcode-provider-anthropic-runtime/src/reasoning_request.rs
// ├── crates/jcode-provider-anthropic/src/lib.rs
// ├── external: chrono [test]
// └── external: std [test]
use super::*;

pub(super) fn assert_fable_effort(model: &str) {
    // `claude-fable-5` rejected reasoning fields during its preview, but the
    // released model accepts an adaptive `thinking` block and an
    // `output_config` effort (verified live 2026-07-01). The request builder
    // must send both when an effort is configured.
    let provider = AnthropicProvider::new();
    *provider.reasoning_effort.write().unwrap() = Some("high".to_string());

    let (thinking, output_config, temperature) =
        provider.build_reasoning_request_parts_inner(model, true, false);
    assert!(
        matches!(thinking, Some(ApiThinking::Adaptive { .. })),
        "Fable 5 should send an adaptive thinking block"
    );
    assert_eq!(
        output_config.as_ref().map(|c| c.effort.as_str()),
        Some("high"),
        "Fable 5 should send the configured output_config effort"
    );
    assert_eq!(temperature, None);

    // Fable 5 supports the real `max` API level, so `max` is sent verbatim.
    *provider.reasoning_effort.write().unwrap() = Some("max".to_string());
    let (_thinking, output_config, _temp) =
        provider.build_reasoning_request_parts_inner(model, true, false);
    assert_eq!(
        output_config.as_ref().map(|c| c.effort.as_str()),
        Some("max")
    );
    // The effort picker surfaces levels for Fable 5.
    assert!(AnthropicProvider::model_supports_reasoning_effort(
        "claude-fable-5"
    ));
}

pub(super) fn assert_other_errors_ignored() {
    // Unrelated 400s must not trigger the reasoning self-heal path.
    assert!(!is_reasoning_unsupported_error(
        "anthropic api error (400 bad request): {\"type\":\"invalid_request_error\",\"message\":\"max_tokens too large\"}"
    ));
    // A thinking-mentioning error that is not a 400 must not match either.
    assert!(!is_reasoning_unsupported_error(
        "anthropic api error (429 too many requests): rate_limit on thinking budget"
    ));
    // Model-not-found is a different recovery path.
    assert!(!is_reasoning_unsupported_error(
        "anthropic api error (404 not found): {\"type\":\"not_found_error\",\"message\":\"model not found\"}"
    ));
}

pub(super) fn assert_missing_model_errors() {
    // Structural marker alone (lowercased error chain).
    assert!(is_model_not_found_error(
        "model claude-foo not found (not_found_error)"
    ));

    // Unrelated failures must not trigger the model fallback path.
    assert!(!is_model_not_found_error(
        "anthropic api error (401 unauthorized): invalid authentication credentials"
    ));
    assert!(!is_model_not_found_error(
        "anthropic api error (429 too many requests): rate_limit"
    ));
    assert!(!is_model_not_found_error(
        "anthropic api error (404 not found): resource missing"
    ));
}

// The fallback logic reads the process-global model catalog; lock and
// reset it so fixture models hydrated by other tests cannot leak in.

pub(super) fn assert_ranked_fallback(known: &[String]) {
    assert!(
        !known.is_empty(),
        "expected a non-empty Anthropic model catalog"
    );

    // With nothing tried, the fallback offers the highest-quality (flagship)
    // model, NOT merely the first catalog entry. The curated order ranks Opus
    // ahead of Haiku, so the chosen model must not be a Haiku/retired tier when
    // a stronger one exists.
    let first = anthropic_fallback_model(&[], "").expect("a fallback should exist");
    let first_key = AnthropicProvider::normalized_model_key(&first);
    assert!(
        !first_key.contains("haiku"),
        "fallback must not downgrade to Haiku when a flagship is available, got {first}"
    );
    assert!(
        !anthropic_model_is_retired(&first),
        "fallback must never pick a retired model, got {first}"
    );

    // A retired model in `tried` must never be re-offered, and the result must
    // skip retired families entirely.
    let next = anthropic_fallback_model(&["claude-mythos-1".to_string()], "")
        .expect("another fallback should exist");
    assert!(!anthropic_model_is_retired(&next));

    // Exhausting every viable known model yields None.
    let exhausted = anthropic_fallback_model(known, "");
    assert!(
        exhausted.is_none(),
        "no fallback should remain once all known models are tried, got {exhausted:?}"
    );
}

// The recommendation matcher scores hints against the process-global model
// catalog; lock and reset it so fixture models hydrated by other tests
// (e.g. claude-opus-5-preview) cannot outrank the real catalog entries.

// The real 404 body recommends a specific replacement model. We must honor
// it over the generic quality ranking.

pub(super) fn assert_recommendation(body: &str) {
    let recommended =
        anthropic_recommended_model_from_error(body).expect("should parse a recommendation");
    assert_eq!(
        AnthropicProvider::normalized_model_key(&recommended),
        "claude-opus-4-8",
        "server recommendation 'Opus 4.8' should map to claude-opus-4-8"
    );

    // The full fallback also returns the recommended model.
    let fallback = anthropic_fallback_model(&["claude-mythos-1".to_string()], body)
        .expect("a fallback should exist");
    assert_eq!(
        AnthropicProvider::normalized_model_key(&fallback),
        "claude-opus-4-8"
    );

    let opus_55 = anthropic_recommended_model_from_error("please use opus 5.5. learn more")
        .expect("decimal release recommendation should resolve");
    assert_eq!(
        AnthropicProvider::normalized_model_key(&opus_55),
        "claude-opus-5-5"
    );

    // A recommendation pointing at a retired model is ignored (falls through to
    // quality ranking).
    let retired_rec = "model x not available. please use mythos 1.";
    assert!(
        anthropic_recommended_model_from_error(retired_rec).is_none()
            || !anthropic_model_is_retired(
                &anthropic_recommended_model_from_error(retired_rec).unwrap()
            )
    );

    // No recommendation phrase -> None.
    assert!(anthropic_recommended_model_from_error("429 too many requests").is_none());
}

pub(super) fn assert_quality_order(opus: usize, sonnet: usize, haiku: usize) {
    let retired = anthropic_model_quality_rank("claude-mythos-1");
    // Fable 5 is live again and curated as the flagship, so it ranks first.
    let fable = anthropic_model_quality_rank("claude-fable-5");
    assert!(
        fable <= opus,
        "Fable 5 should rank at or ahead of Opus ({fable} vs {opus})"
    );
    assert!(
        opus < sonnet,
        "Opus should outrank Sonnet ({opus} vs {sonnet})"
    );
    assert!(
        sonnet < haiku,
        "Sonnet should outrank Haiku ({sonnet} vs {haiku})"
    );
    assert!(
        haiku < retired,
        "retired models must sort last ({haiku} vs {retired})"
    );
    assert_eq!(retired, usize::MAX);
    // Dated live ids must rank like their canonical base.
    assert_eq!(
        anthropic_model_quality_rank("claude-haiku-4-5-20251001"),
        haiku
    );
}

pub(super) fn best_opus_rank(fallback: &str) -> usize {
    assert!(
        fallback.contains("claude-opus"),
        "unexpected fallback: {fallback}"
    );

    let candidates = jcode_base::provider::cached_anthropic_model_ids()
        .unwrap_or_else(jcode_base::provider::known_anthropic_model_ids);
    candidates
        .iter()
        .filter(|model| model.to_ascii_lowercase().contains("claude-opus"))
        .filter(|model| !anthropic_model_is_retired(model))
        .map(|model| anthropic_model_quality_rank(model))
        .min()
        .expect("available Opus model")
}

pub(super) fn assert_scoped_routing(utilization: f32) {
    let usage = jcode_base::usage::UsageData {
        model_scoped: vec![jcode_base::usage::ModelScopedUsageWindow {
            model_name: "Fable".to_string(),
            utilization,
            resets_at: Some((chrono::Utc::now() + chrono::Duration::hours(1)).to_rfc3339()),
        }],
        ..Default::default()
    };
    let fallback = AnthropicProvider::fallback_for_model_scoped_usage("claude-fable-5", &usage)
        .expect("exhausted Fable should route to Opus");
    assert!(
        fallback.contains("claude-opus"),
        "unexpected fallback: {fallback}"
    );
    assert!(
        AnthropicProvider::fallback_for_model_scoped_usage("claude-opus-5", &usage).is_none(),
        "an exhausted Fable scope must not reroute an explicitly selected Opus"
    );

    let available = jcode_base::usage::UsageData {
        model_scoped: vec![jcode_base::usage::ModelScopedUsageWindow {
            model_name: "Fable".to_string(),
            utilization: 0.98,
            resets_at: None,
        }],
        ..Default::default()
    };
    assert!(
        AnthropicProvider::fallback_for_model_scoped_usage("claude-fable-5", &available).is_none(),
        "Fable must remain selected while its scoped quota is available"
    );
}

pub(super) fn assert_scoped_limits(fable: &str, opus: &str) {
    assert!(is_fable_scoped_limit_error(
        fable,
        r#"429 {"type":"rate_limit_error","message":"You have reached your weekly Fable limit"}"#,
    ));
    assert!(is_fable_scoped_limit_error(
        fable,
        "usage limit reached for the 7-day model window",
    ));
    assert!(!is_fable_scoped_limit_error(
        opus,
        "weekly Fable rate limit reached",
    ));
    assert!(!is_fable_scoped_limit_error(
        fable,
        "429 overloaded_error: service temporarily overloaded",
    ));
    assert!(!is_fable_scoped_limit_error(
        fable,
        "global 5-hour rate limit reached",
    ));
}

pub(super) fn assert_available(models: &[&str]) {
    assert!(models.contains(&"claude-opus-4-8"));
    // Opus 4.8 is native-1M, so there is no redundant `[1m]` alias.
    assert!(!models.contains(&"claude-opus-4-8[1m]"));
    assert!(models.contains(&"claude-opus-4-6"));
    assert!(models.contains(&"claude-opus-4-6[1m]"));
    assert!(models.contains(&"claude-sonnet-4-6"));
    assert!(models.contains(&"claude-sonnet-4-6[1m]"));
    assert!(models.contains(&"claude-haiku-4-5"));
}
