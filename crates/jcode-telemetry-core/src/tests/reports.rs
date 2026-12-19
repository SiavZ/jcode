// Purpose: Check usage attribution, transport normalization, model label bounds and simple completion failures.
// Invariants: Require observed usage and preserve legacy report decoding without prompt content.
// Outbound module/file tree:
// crates/jcode-telemetry-core/src/tests/reports.rs
// ├── crates/jcode-core/src/lib.rs
// ├── crates/jcode-provider-core/src/lib.rs
// ├── crates/jcode-telemetry-core/src/lib.rs
// ├── crates/jcode-telemetry-core/src/usage.rs
// ├── crates/jcode-usage-types/src/lib.rs
// ├── external: anyhow [test]
// ├── external: chrono [test]
// ├── external: serde_json [test]
// └── external: std [test]
use super::*;

pub(super) fn check_caller_session() {
    let global_session = SESSION_STATE
        .lock()
        .unwrap()
        .as_ref()
        .map(|state| state.session_id.clone())
        .unwrap();
    TEST_EMITTED_PAYLOADS.lock().unwrap().clear();

    record_provider_usage(
        Some("agent-session-a"),
        "OpenAI",
        "gpt-6-astra",
        UsageSource::Agent,
        ProviderUsage {
            input_tokens: 1_000,
            output_tokens: 200,
            cache_read_input_tokens: Some(800),
            cache_creation_input_tokens: None,
        },
    );

    let emitted = TEST_EMITTED_PAYLOADS.lock().unwrap().clone();
    let report = emitted
        .iter()
        .find(|payload| payload["event"] == "usage_report")
        .expect("usage_report emitted");
    assert_eq!(report["session_id"], "agent-session-a");
    assert_ne!(report["session_id"], global_session.as_str());
    assert_eq!(report["provider"], "OpenAI");
    assert_eq!(report["model"], "gpt-6-astra");
    assert_eq!(report["requested_model"], "gpt-6-astra");
    assert!(report.get("resolved_model").is_none());
    assert_eq!(report["source"], "agent");
    assert_eq!(report["input_tokens"], 200);
    assert_eq!(report["output_tokens"], 200);
    assert_eq!(report["cache_read_input_tokens"], 800);
    assert_eq!(report["cache_creation_input_tokens"], 0);
    assert_eq!(report["total_tokens"], 1_200);
    assert_eq!(report["usage_contract_version"], 2);
    assert!(chrono::DateTime::parse_from_rfc3339(report["occurred_at"].as_str().unwrap()).is_ok());
    assert_eq!(report["responses"], 1);
    assert!(report.get("build_channel").is_some());
    assert!(report.get("is_ci").is_some());
    // No content-bearing fields.
    for forbidden in ["prompt", "text", "content", "messages"] {
        assert!(
            report.get(forbidden).is_none(),
            "{forbidden} must not be sent"
        );
    }
}

pub(super) fn check_global_fallback() {
    let global_session = SESSION_STATE
        .lock()
        .unwrap()
        .as_ref()
        .map(|state| state.session_id.clone())
        .unwrap();
    TEST_EMITTED_PAYLOADS.lock().unwrap().clear();

    record_provider_usage(
        None,
        "openai",
        "gpt-5.6-luna",
        UsageSource::Compaction,
        ProviderUsage::default(),
    );
    assert!(
        TEST_EMITTED_PAYLOADS
            .lock()
            .unwrap()
            .iter()
            .all(|payload| payload["event"] != "usage_report"),
        "zero usage must not emit"
    );

    record_simple_completion_usage(
        None,
        "openai",
        "gpt-5.6-luna",
        UsageSource::Compaction,
        jcode_provider_core::SimpleCompletionUsage {
            input_tokens: Some(3_000),
            output_tokens: Some(400),
            cache_read_input_tokens: None,
            cache_creation_input_tokens: None,
            ..Default::default()
        },
    );
    let emitted = TEST_EMITTED_PAYLOADS.lock().unwrap().clone();
    let report = emitted
        .iter()
        .find(|payload| payload["event"] == "usage_report")
        .expect("compaction usage_report emitted");
    assert_eq!(report["session_id"], global_session.as_str());
    assert_eq!(report["source"], "compaction");
    assert_eq!(report["total_tokens"], 3_400);
}

pub(super) fn check_resolution() {
    let oversized = "a".repeat(121);
    let oversized_unicode = "界".repeat(41);
    for resolved in [
        Some("vendor/future-model-2030"),
        None,
        Some(" \n "),
        Some(oversized.as_str()),
        Some(oversized_unicode.as_str()),
    ] {
        record_provider_usage_with_model_attribution(
            Some("attribution-session"),
            "OpenRouter",
            "high",
            resolved,
            UsageSource::Agent,
            ProviderUsage {
                input_tokens: 10,
                output_tokens: 2,
                cache_read_input_tokens: None,
                cache_creation_input_tokens: None,
            },
        );
    }
    let emitted = TEST_EMITTED_PAYLOADS.lock().unwrap();
    let reports: Vec<_> = emitted
        .iter()
        .filter(|event| event["event"] == "usage_report")
        .collect();
    assert_eq!(reports.len(), 5);
    assert_eq!(reports[0]["model"], "vendor/future-model-2030");
    assert_eq!(reports[0]["requested_model"], "high");
    assert_eq!(reports[0]["resolved_model"], "vendor/future-model-2030");
    for report in &reports[1..] {
        assert_eq!(report["model"], "high");
        assert_eq!(report["requested_model"], "high");
        assert!(report.get("resolved_model").is_none());
    }
    // Old durable outbox payloads must still deserialize without metadata.
    let mut legacy = reports[0].clone();
    legacy.as_object_mut().unwrap().remove("requested_model");
    legacy.as_object_mut().unwrap().remove("resolved_model");
    // Wire types contain &'static str labels, so the test fixture must outlive
    // the decoded value just like their normal static event vocabulary.
    let legacy: &'static str = Box::leak(serde_json::to_string(&legacy).unwrap().into_boxed_str());
    let decoded: UsageReportEvent = serde_json::from_str(legacy).unwrap();
    assert!(decoded.requested_model.is_none());
    assert!(decoded.resolved_model.is_none());
}

pub(super) fn check_model_bounds() {
    for requested in [
        "a".repeat(120),
        "界".repeat(40),
        "a".repeat(121),
        "界".repeat(41),
        " ".into(),
    ] {
        record_provider_usage(
            Some("attribution-session"),
            "OpenRouter",
            &requested,
            UsageSource::Agent,
            ProviderUsage {
                input_tokens: 1,
                ..Default::default()
            },
        );
        let report = TEST_EMITTED_PAYLOADS.lock().unwrap().pop().unwrap();
        assert_eq!(report["usage_contract_version"], 2);
        if requested.len() == 120 {
            assert_eq!(report["model"], requested);
            assert_eq!(report["requested_model"], requested);
        } else {
            assert_eq!(report["model"], "unknown");
            assert!(report.get("requested_model").is_none());
        }
        assert!(report.get("resolved_model").is_none());
    }
}

pub(super) fn check_observed_metadata() {
    for resolved_model in [Some("actual-model".to_string()), None] {
        record_simple_completion_usage(
            Some("side-call"),
            "openai",
            "fallback-model",
            UsageSource::Compaction,
            jcode_provider_core::SimpleCompletionUsage {
                requested_model: Some("private-alias".into()),
                resolved_model,
                input_tokens: Some(10),
                ..Default::default()
            },
        );
    }
    let emitted = TEST_EMITTED_PAYLOADS.lock().unwrap();
    assert_eq!(emitted.len(), 2);
    assert_eq!(emitted[0]["model"], "actual-model");
    assert_eq!(emitted[0]["requested_model"], "private-alias");
    assert_eq!(emitted[0]["resolved_model"], "actual-model");
    assert_eq!(emitted[1]["model"], "private-alias");
    assert_eq!(emitted[1]["requested_model"], "private-alias");
    assert!(emitted[1].get("resolved_model").is_none());
}

pub(super) fn check_failure_metadata() {
    let error = anyhow::Error::new(jcode_provider_core::SimpleCompletionError::new(
        anyhow::anyhow!("private provider response content"),
        jcode_provider_core::SimpleCompletionUsage {
            requested_model: Some("private-alias".into()),
            resolved_model: Some("served-model".into()),
            input_tokens: Some(100),
            output_tokens: None,
            cache_read_input_tokens: Some(60),
            cache_creation_input_tokens: None,
        },
        "openai".into(),
        "served-model".into(),
    ))
    .context("completion failed");
    record_simple_completion_failure_usage(Some("failed-side-call"), UsageSource::Sidecar, &error);
    let emitted = TEST_EMITTED_PAYLOADS.lock().unwrap().clone();
    assert_eq!(emitted.len(), 1);
    let report = &emitted[0];
    assert_eq!(report["event"], "usage_report");
    assert_eq!(report["session_id"], "failed-side-call");
    assert_eq!(report["provider"], "openai");
    assert_eq!(report["model"], "served-model");
    assert_eq!(report["requested_model"], "private-alias");
    assert_eq!(report["resolved_model"], "served-model");
    assert_eq!(report["source"], "sidecar");
    assert_eq!(report["input_tokens"], 40);
    assert_eq!(report["output_tokens"], 0);
    assert_eq!(report["cache_read_input_tokens"], 60);
    assert_eq!(report["total_tokens"], 100);
    assert!(
        !report
            .to_string()
            .contains("private provider response content")
    );

    TEST_EMITTED_PAYLOADS.lock().unwrap().clear();
    record_simple_completion_failure_usage(
        None,
        UsageSource::Compaction,
        &anyhow::anyhow!("untyped"),
    );
    for input_tokens in [None, Some(0)] {
        let empty = jcode_provider_core::SimpleCompletionError::new(
            anyhow::anyhow!("no spend observed"),
            jcode_provider_core::SimpleCompletionUsage {
                input_tokens,
                ..Default::default()
            },
            "openai".into(),
            "served-model".into(),
        )
        .into();
        record_simple_completion_failure_usage(None, UsageSource::Compaction, &empty);
    }
    assert!(TEST_EMITTED_PAYLOADS.lock().unwrap().is_empty());
    jcode_core::env::set_var("JCODE_NO_TELEMETRY", "1");
    record_simple_completion_failure_usage(Some("failed-side-call"), UsageSource::Sidecar, &error);
    jcode_core::env::remove_var("JCODE_NO_TELEMETRY");
    assert!(TEST_EMITTED_PAYLOADS.lock().unwrap().is_empty());
}

pub(super) fn emit_usage() {
    record_provider_usage(
        Some("s"),
        "openai",
        "gpt-5.6-luna",
        UsageSource::Sidecar,
        ProviderUsage {
            input_tokens: 10,
            output_tokens: 10,
            cache_read_input_tokens: None,
            cache_creation_input_tokens: None,
        },
    );
}

pub(super) fn check_normalization(usage: ProviderUsage) {
    for provider in [
        "openai",
        "OpenAI",
        "OpenAI-Compatible:claude",
        "azure-openai",
        "openrouter",
        "OpenRouter:anthropic",
        "DeepSeek",
        "gemini",
        "antigravity",
        "copilot",
    ] {
        let normalized = usage.normalized(provider);
        assert_eq!(normalized.input_tokens, 30, "{provider}");
        assert_eq!(normalized.output_tokens, 20);
        assert_eq!(normalized.cache_read_input_tokens, Some(60));
        assert_eq!(normalized.cache_creation_input_tokens, Some(10));
    }
    for provider in ["anthropic", "claude", "bedrock", "unknown"] {
        assert_eq!(usage.normalized(provider), usage, "{provider}");
    }
    let cache_only = ProviderUsage {
        cache_read_input_tokens: Some(100),
        cache_creation_input_tokens: Some(20),
        ..ProviderUsage::default()
    };
    assert_eq!(cache_only.normalized("openai").input_tokens, 0);
    assert!(!cache_only.normalized("openai").is_zero());
    let missing_details = ProviderUsage {
        input_tokens: 100,
        ..ProviderUsage::default()
    };
    assert_eq!(missing_details.normalized("openai"), missing_details);
}
