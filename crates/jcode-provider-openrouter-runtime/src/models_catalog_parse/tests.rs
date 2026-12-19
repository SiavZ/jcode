// Purpose: Exercise vendor pricing and context fields and native Muse metadata.
// Invariants: Only native Muse metadata can suppress hidden or non-text models.
// Outbound module/file tree:
// crates/jcode-provider-openrouter-runtime/src/models_catalog_parse/tests.rs
// └── crates/jcode-provider-openrouter-runtime/src/models_catalog_parse.rs
use super::*;

#[test]
fn novita_model_catalog_preserves_names_and_context_limits() {
    let models = parse_openai_compatible_models_response(
            r#"{"data":[{"id":"zai-org/glm-5.3","object":"model","owned_by":"novita","display_name":"GLM 5.3","context_size":1048576,"created":1787105676}]}"#,
        )
        .expect("Novita catalog response should parse");
    assert_eq!(models[0].id, "zai-org/glm-5.3");
    assert_eq!(models[0].name, "GLM 5.3");
    assert_eq!(models[0].context_length, Some(1_048_576));
    assert_eq!(models[0].created, Some(1_787_105_676));
}

#[test]
fn conifer_context_window_and_pricing_are_parsed() {
    let models = parse_openai_compatible_models_response(
            r#"{"data":[{"id":"gpt-5.6-sol","context_window":1000000,"pricing":{"input":"0.1","output":"0.2","cached_input":"0.01"}}]}"#,
        )
        .expect("Conifer catalog response should parse");

    assert_eq!(models[0].context_length, Some(1_000_000));
    assert_eq!(models[0].pricing.prompt.as_deref(), Some("0.1"));
    assert_eq!(models[0].pricing.completion.as_deref(), Some("0.2"));
    assert_eq!(models[0].pricing.input_cache_read.as_deref(), Some("0.01"));
}

#[test]
fn muse_native_shape_preserves_nested_context_and_filters_hidden() {
    // Source: GH api repos/danzilberdan/opencode-muse/contents/src/oauth.ts
    // data[] { id, metadata: { "muse-code": { name, is_hidden, modalities:{input,output}, limit:{context,output}, tool_call, ... } } }
    let models = parse_openai_compatible_models_response(
            r#"{
                "data": [
                    {"id":"muse-spark-1.3","metadata":{"muse-code":{"name":"Muse Spark 1.3","is_hidden":false,"modalities":{"input":["text","image"],"output":["text"]},"limit":{"context":1048576,"output":65536},"tool_call":true}}},
                    {"id":"muse-spark-contrib","metadata":{"muse-code":{"name":"Hidden","is_hidden":true,"modalities":{"input":["text"],"output":["text"]},"limit":{"context":1048576,"output":65536}}}},
                    {"id":"muse-wonder-1.0","metadata":{"muse-code":{"name":"Muse Wonder 1.0","is_hidden":false,"modalities":{"input":["text"],"output":["text"]},"limit":{"context":1007997,"output":65536}}}}
                ]
            }"#,
        )
        .expect("Muse native catalog should parse");
    // Hidden entry filtered.
    assert_eq!(models.len(), 2, "is_hidden models must be dropped");
    assert!(!models.iter().any(|m| m.id == "muse-spark-contrib"));
    // Nested limit.context preserved verbatim, not guessed Wonder Full 1_007_997.
    let spark = models.iter().find(|m| m.id == "muse-spark-1.3").unwrap();
    assert_eq!(spark.name, "Muse Spark 1.3");
    assert_eq!(spark.context_length, Some(1_048_576));
    assert!(spark.input.contains(&"text".to_string()));
    assert!(spark.input.contains(&"image".to_string()));
    let wonder = models.iter().find(|m| m.id == "muse-wonder-1.0").unwrap();
    assert_eq!(wonder.context_length, Some(1_007_997));
    // Top-level context_length would win over nested one; no synthesis when absent.
}

#[test]
fn muse_native_missing_context_is_none_not_synthesized() {
    let models = parse_openai_compatible_models_response(
            r#"{"data":[{"id":"muse-wonder-1.0","metadata":{"muse-code":{"name":"Muse Wonder","is_hidden":false,"modalities":{"input":["text"],"output":["text"]},"limit":{"output":65536}}}}]}"#,
        )
        .unwrap();
    assert_eq!(
        models[0].context_length, None,
        "must not synthesize a Wonder Full id when context absent"
    );
}

#[test]
fn ordinary_provider_without_muse_metadata_not_filtered() {
    // Regression guard: providers without metadata["muse-code"] must not be dropped.
    let models = parse_openai_compatible_models_response(
        r#"{"data":[{"id":"novita/zai-org-glm-5.3","context_size":1048576}]}"#,
    )
    .unwrap();
    assert_eq!(models.len(), 1);
    assert_eq!(models[0].context_length, Some(1_048_576));
}

#[test]
fn muse_native_non_text_output_is_filtered() {
    // Image-only or other non-text output entries are not chat
    // completable and must be dropped; ordinary providers without
    // muse-code metadata must not be affected (regression guard below).
    let models = parse_openai_compatible_models_response(
            r#"{
                "data": [
                    {"id":"muse-text","metadata":{"muse-code":{"name":"Text","is_hidden":false,"modalities":{"input":["text"],"output":["text"]},"limit":{"context":1024,"output":256}}}},
                    {"id":"muse-image-only","metadata":{"muse-code":{"name":"Image","is_hidden":false,"modalities":{"input":["text"],"output":["image"]},"limit":{"context":1024,"output":256}}}},
                    {"id":"muse-mixed","metadata":{"muse-code":{"name":"Mixed","is_hidden":false,"modalities":{"input":["text"],"output":["text","image"]},"limit":{"context":1024,"output":256}}}}
                ]
            }"#,
        )
        .unwrap();
    assert_eq!(models.len(), 2, "image-only output must be filtered");
    assert!(models.iter().any(|m| m.id == "muse-text"));
    assert!(models.iter().any(|m| m.id == "muse-mixed"));
    assert!(!models.iter().any(|m| m.id == "muse-image-only"));
}

#[test]
fn muse_native_no_output_field_means_not_filtered() {
    let models = parse_openai_compatible_models_response(
            r#"{"data":[{"id":"muse-no-output","metadata":{"muse-code":{"name":"No output","is_hidden":false,"modalities":{"input":["text"]},"limit":{"context":1024,"output":256}}}}]}"#,
        )
        .unwrap();
    assert_eq!(models.len(), 1);
    assert_eq!(models[0].id, "muse-no-output");
}

#[test]
fn ordinary_provider_image_without_native_metadata_not_filtered() {
    // Ordinary catalogs never carry muse-code; they must not be dropped
    // even if they look image-ish. The native filter is scoped to
    // metadata["muse-code"].modalities.output only.
    let models = parse_openai_compatible_models_response(
        r#"{"data":[
                {"id":"openai/dall-e-3","name":"DALL-E 3"},
                {"id":"novita/zai-org-glm-5.3","context_size":1048576}
            ]}"#,
    )
    .unwrap();
    assert_eq!(models.len(), 2);
}

#[test]
fn muse_native_human_name_prefers_metadata_name() {
    // Native name lives in metadata; top-level display_name must not win.
    let models = parse_openai_compatible_models_response(
            r#"{"data":[{"id":"muse-spark-1.3","display_name":"Wrong","metadata":{"muse-code":{"name":"Muse Spark 1.3","is_hidden":false,"modalities":{"input":["text"],"output":["text"]},"limit":{"context":1024,"output":256}}}}]}"#,
        )
        .unwrap();
    assert_eq!(models[0].name, "Muse Spark 1.3");
}

#[test]
fn muse_native_top_level_context_wins_over_nested() {
    // When both exist, the generic top-level window is preserved first.
    let models = parse_openai_compatible_models_response(
            r#"{"data":[{"id":"muse-spark-1.3","context_length":999,"metadata":{"muse-code":{"name":"Muse Spark","is_hidden":false,"modalities":{"input":["text"],"output":["text"]},"limit":{"context":1048576,"output":256}}}}]}"#,
        )
        .unwrap();
    assert_eq!(models[0].context_length, Some(999));
}

#[test]
fn muse_catalog_fixture_matches_observed_schema() {
    // Local fixture approximating the observed opencode-muse oauth.ts shape;
    // exercises hidden + text-only + nested limit + name in one pass.
    // No network, no credentials.
    let fixture = r#"{
            "data": [
                {"id":"muse-spark-1.3","metadata":{"muse-code":{"name":"Muse Spark 1.3","is_hidden":false,"modalities":{"input":["text","image"],"output":["text"]},"limit":{"context":1048576,"output":65536},"tool_call":true}}},
                {"id":"muse-spark-internal","metadata":{"muse-code":{"name":"Internal","is_hidden":true,"modalities":{"input":["text"],"output":["text"]},"limit":{"context":1048576,"output":65536}}}},
                {"id":"muse-image-gen","metadata":{"muse-code":{"name":"ImageGen","is_hidden":false,"modalities":{"input":["text"],"output":["image"]},"limit":{"context":1048576,"output":65536}}}},
                {"id":"muse-wonder-1.0","metadata":{"muse-code":{"name":"Muse Wonder 1.0","is_hidden":false,"modalities":{"input":["text"],"output":["text"]},"limit":{"context":1007997,"output":65536}}}}
            ]
        }"#;
    let models = parse_openai_compatible_models_response(fixture).unwrap();
    // hidden + non-text filtered -> 2 chat models
    assert_eq!(models.len(), 2);
    assert!(models.iter().any(|m| m.id == "muse-spark-1.3"));
    assert!(models.iter().any(|m| m.id == "muse-wonder-1.0"));
    // Wonder context is verbatim 1_007_997, not a guessed Wonder Full id.
    assert_eq!(
        models
            .iter()
            .find(|m| m.id == "muse-wonder-1.0")
            .unwrap()
            .context_length,
        Some(1_007_997)
    );
}
