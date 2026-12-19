// Purpose: Verify browser picker label normalization and reject unsafe or noncanonical route IDs.
// Invariants: A browser model suffix cannot create an upstream API inference for bare o-series IDs.
// Outbound module/file tree:
// crates/jcode-provider-core/src/models/chatgpt_web_tests.rs
// ├── crates/jcode-provider-core/src/models.rs
// └── crates/jcode-provider-core/src/models/offline.rs
use super::*;

#[test]
fn chatgpt_web_o_series_routes_require_safe_suffix_without_static_availability() {
    for (label, expected) in [
        ("o3", "o3[web]"),
        ("o4-mini", "o4-mini[web]"),
        ("O4 Mini", "o4-mini[web]"),
    ] {
        assert_eq!(
            normalize_chatgpt_web_model_label(label).as_deref(),
            Some(expected)
        );
        assert!(is_chatgpt_web_model(expected));
        assert_eq!(provider_for_model(expected), Some("openai"));
        assert!(!ALL_OPENAI_MODELS.contains(&expected));
    }
    for invalid in [
        "o3",
        "o4-mini",
        "o[web]",
        "o-3[web]",
        "o3.1[web]",
        "o3--mini[web]",
        "o3-[web]",
        "o3;alert[web]",
        "openai/o3[web]",
        "o3[web][web]",
        "o3[WEB]",
    ] {
        assert!(!is_chatgpt_web_model(invalid), "accepted {invalid:?}");
    }
    assert_eq!(provider_for_model("o3"), None, "do not invent an API route");
    assert_eq!(
        provider_for_model("o4-mini"),
        None,
        "do not invent an API route"
    );
}

#[test]
fn chatgpt_web_labels_normalize_without_assuming_upstream_slugs() {
    for (label, expected) in [
        ("GPT-6", "gpt-6[web]"),
        ("GPT-5.6 Sol", "gpt-5.6-sol[web]"),
        ("GPT-5.5", "gpt-5.5[web]"),
    ] {
        assert_eq!(
            normalize_chatgpt_web_model_label(label).as_deref(),
            Some(expected)
        );
        assert!(is_chatgpt_web_model(expected));
    }
    assert!(is_chatgpt_web_model(CHATGPT_WEB_MODEL));
}

#[test]
fn chatgpt_web_ids_reject_unsafe_or_noncanonical_names() {
    for model in [
        "gpt-6",
        "GPT-6[web]",
        " gpt-6[web]",
        "gpt-6[web] ",
        "openai/gpt-6[web]",
        "gpt-6[web][web]",
        "gpt-6;alert[web]",
        "gpt--6[web]",
        "gpt-6..2[web]",
        "gpt-6-[web]",
        "gpt-x[web]",
        "gpt-6\n[web]",
        "gpt-6_foo[web]",
    ] {
        assert!(!is_chatgpt_web_model(model), "accepted {model:?}");
    }
    assert_eq!(normalize_chatgpt_web_model_label("Thinking effort"), None);
    assert_eq!(normalize_chatgpt_web_model_label("GPT-6/evil"), None);
}
