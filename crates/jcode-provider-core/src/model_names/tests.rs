// Purpose: Exercise picker and prose names across snapshots, versioned families and opaque Bedrock IDs.
// Invariants: The manual catalog dump stays ignored. Assertions retain exact unfamiliar IDs where the known-family renderer must decline.
// Outbound module/file tree:
// crates/jcode-provider-core/src/model_names/tests.rs
// ├── crates/jcode-provider-core/src/model_names.rs
// ├── crates/jcode-provider-core/src/model_names/families.rs
// ├── crates/jcode-provider-core/src/models/offline.rs
// └── external: std [test]
use super::{pretty_known_model_family, pretty_model_display_name, pretty_picker_model_name};

#[test]
fn picker_names_are_readable_for_every_catalog_shape() {
    for (raw, pretty) in [
        ("openai-api:gpt-5.5", "GPT-5.5"),
        ("claude-oauth:claude-opus-4-8", "Claude Opus 4.8"),
        ("anthropic/claude-opus-4.6", "Claude Opus 4.6"),
        ("google/gemini-3-pro-preview", "Gemini 3 Pro Preview"),
        ("deepseek/deepseek-v4-pro", "DeepSeek V4 Pro"),
        ("Llama-3.3-70B-Instruct", "Llama 3.3 70B Instruct"),
        ("MiniMax-M2.5-highspeed", "MiniMax M2.5 Highspeed"),
        ("moonshotai/kimi-k2.5:free", "Kimi K2.5 (free)"),
        ("gpt-oss-120b-medium", "GPT-OSS 120B Medium"),
        ("GLM-5.1", "GLM-5.1"),
        ("qwen3-coder-plus", "Qwen3 Coder Plus"),
        ("qwen3-coder-480b-a35b", "Qwen3 Coder 480B A35B"),
        ("o3-mini", "o3 Mini"),
        ("grok-4", "Grok 4"),
        ("composer-2.5", "Composer 2.5"),
        ("sonnet-4.6-thinking", "Sonnet 4.6 Thinking"),
        ("opus-4-6", "Opus 4.6"),
        ("google.gemma-3-27b-it", "Gemma 3 27B IT"),
        ("mixtral-8x7b", "Mixtral 8x7B"),
        (
            "anthropic/claude-fable-5.1:batch",
            "Claude Fable 5.1 (batch)",
        ),
        ("atlas-04", "Atlas 04"),
        ("mistral-large-2407", "Mistral Large 2407"),
    ] {
        assert_eq!(pretty_picker_model_name(raw), pretty, "{raw}");
    }
}

#[test]
fn picker_names_keep_opaque_route_ids_exact() {
    for raw in [
        "arn:aws:bedrock:us-east-1::foundation-model/anthropic.claude-opus-4-20250514-v1:0",
        "meta.llama3-1-405b-instruct-v1:0",
    ] {
        assert_eq!(pretty_picker_model_name(raw), raw);
    }
    assert_eq!(
        pretty_picker_model_name("comtegra:glm-51-nvfp4"),
        "GLM-51 NVFP4"
    );
    assert_eq!(
        pretty_picker_model_name("google:gemini-review"),
        "Gemini Review"
    );
    assert_eq!(pretty_picker_model_name("openai:atlas-04"), "Atlas 04");
    assert_eq!(pretty_picker_model_name("  "), "");
}

#[test]
fn pretty_model_display_name_formats_common_models() {
    assert_eq!(pretty_model_display_name("gpt-5.5"), "GPT-5.5");
    assert_eq!(pretty_model_display_name("gpt-5.1-codex"), "GPT-5.1 Codex");
    assert_eq!(
        pretty_model_display_name("gpt-5.1-codex-max"),
        "GPT-5.1 Codex Max"
    );
    // Bracketed route markers become a parenthetical instead of leaking `[web]`.
    assert_eq!(
        pretty_model_display_name("gpt-5.6-pro[web]"),
        "GPT-5.6 Pro (web)"
    );
    assert_eq!(
        pretty_model_display_name("gpt-6-thinking[web]"),
        "GPT-6 Thinking (web)"
    );
    // Dated snapshots read as a date, not as extra version digits.
    assert_eq!(
        pretty_model_display_name("claude-haiku-4-5-20251001"),
        "Claude Haiku 4.5 (2025-10-01)"
    );
    assert_eq!(
        pretty_model_display_name("claude-sonnet-4-20250514"),
        "Claude Sonnet 4 (2025-05-14)"
    );
    assert_eq!(
        pretty_model_display_name("claude-sonnet-4-5-20250929[1m]"),
        "Claude Sonnet 4.5 (2025-09-29, 1M)"
    );
    assert_eq!(
        pretty_model_display_name("claude-opus-4-8"),
        "Claude Opus 4.8"
    );
    assert_eq!(
        pretty_model_display_name("claude-sonnet-4-5"),
        "Claude Sonnet 4.5"
    );
    assert_eq!(
        pretty_model_display_name("claude-opus-4-8[1m]"),
        "Claude Opus 4.8 (1M)"
    );
    assert_eq!(
        pretty_model_display_name("gemini-2.5-pro"),
        "Gemini 2.5 Pro"
    );
}

#[test]
fn pretty_known_model_family_gates_to_versioned_known_families() {
    // Known families with a version are prettified.
    assert_eq!(
        pretty_known_model_family("claude-opus-4-8").as_deref(),
        Some("Claude Opus 4.8")
    );
    assert_eq!(
        pretty_known_model_family("gemini-3.1-pro-preview").as_deref(),
        Some("Gemini 3.1 Pro Preview")
    );
    assert_eq!(
        pretty_known_model_family("gpt-5.6-pro[web]").as_deref(),
        Some("GPT-5.6 Pro (web)")
    );
    // Open-weights, third-party, namespaced, and profile-scoped ids stay raw so
    // they remain copy-pasteable and unambiguous in the picker.
    for raw in [
        "gpt-oss-120b-medium",
        "composer-2.5",
        "sonnet-4.6-thinking",
        "opus-4.6",
        "GLM-5.1",
        "Llama-3.3-70B-Instruct",
        "MiniMax-M2.5-highspeed",
        "qwen3-coder-plus",
        "o3-mini",
        "grok-4",
        "deepseek/deepseek-v4-pro",
        "anthropic/claude-opus-4.6",
        "google/gemini-3-pro-preview",
        "comtegra:glm-51-nvfp4",
    ] {
        assert!(
            pretty_known_model_family(raw).is_none(),
            "{raw} should stay verbatim"
        );
    }
}

#[test]
fn pretty_model_display_name_collapses_dashed_snapshot_dates() {
    // OpenAI snapshot ids use a dashed date, which previously leaked into
    // the name as three separate words (`GPT-4.1 Mini 2025 04 14`).
    assert_eq!(
        pretty_model_display_name("gpt-4.1-mini-2025-04-14"),
        "GPT-4.1 Mini (2025-04-14)"
    );
    assert_eq!(
        pretty_model_display_name("gpt-4-turbo-2024-04-09"),
        "GPT-4 Turbo (2024-04-09)"
    );
    assert_eq!(
        pretty_model_display_name("gpt-5-pro-2025-10-06"),
        "GPT-5 Pro (2025-10-06)"
    );
    // A bare version segment must not be mistaken for a date.
    assert_eq!(pretty_model_display_name("gpt-5.4"), "GPT-5.4");
    assert_eq!(
        pretty_model_display_name("gemini-2.5-flash-lite"),
        "Gemini 2.5 Flash Lite"
    );
}

#[test]
fn pretty_model_display_name_uppercases_known_acronyms() {
    assert_eq!(
        pretty_model_display_name("gpt-4o-mini-tts"),
        "GPT-4o Mini TTS"
    );
    assert_eq!(
        pretty_model_display_name("gpt-5-search-api"),
        "GPT-5 Search API"
    );
}

#[test]
fn pretty_known_model_family_renders_aws_bedrock_ids() {
    // Region-routed cross-region inference profiles keep the region and the
    // Bedrock API revision visible, since both distinguish real routes.
    assert_eq!(
        pretty_known_model_family("us.anthropic.claude-opus-4-20250514-v1:0").as_deref(),
        Some("Claude Opus 4 (2025-05-14, us, v1:0)")
    );
    assert_eq!(
        pretty_known_model_family("eu.anthropic.claude-3-5-sonnet-20241022-v2:0").as_deref(),
        Some("Claude 3.5 Sonnet (2024-10-22, eu, v2:0)")
    );
    // Plain foundation-model ids have no region segment.
    assert_eq!(
        pretty_known_model_family("anthropic.claude-3-haiku-20240307-v1:0").as_deref(),
        Some("Claude 3 Haiku (2024-03-07, v1:0)")
    );
    // Undated ids stay clean rather than gaining an empty group.
    assert_eq!(
        pretty_known_model_family("anthropic.claude-sonnet-4-6").as_deref(),
        Some("Claude Sonnet 4.6")
    );
    assert_eq!(
        pretty_known_model_family("us.anthropic.claude-sonnet-4-6").as_deref(),
        Some("Claude Sonnet 4.6 (us)")
    );
    // Bare `-v1` revisions (no minor) and `-v1:0:200k` context variants are
    // both real Bedrock shapes seen in a live catalog.
    assert_eq!(
        pretty_known_model_family("us.anthropic.claude-opus-4-6-v1").as_deref(),
        Some("Claude Opus 4.6 (us, v1)")
    );
    assert_eq!(
        pretty_known_model_family("anthropic.claude-3-haiku-20240307-v1:0:200k").as_deref(),
        Some("Claude 3 Haiku (2024-03-07, v1:0:200k)")
    );
    assert_eq!(
        pretty_known_model_family("amazon.nova-premier-v1:0:mm").as_deref(),
        Some("Amazon Nova Premier (v1:0:mm)")
    );
    // Amazon's first-party Nova family keeps its vendor word.
    assert_eq!(
        pretty_known_model_family("amazon.nova-pro-v1:0").as_deref(),
        Some("Amazon Nova Pro (v1:0)")
    );
    assert_eq!(
        pretty_known_model_family("global.amazon.nova-2-lite-v1:0").as_deref(),
        Some("Amazon Nova 2 Lite (global, v1:0)")
    );
}

#[test]
fn pretty_known_model_family_keeps_opaque_bedrock_ids_verbatim() {
    for raw in [
        // Full ARNs carry account/region routing that must not be hidden.
        "arn:aws:bedrock:us-east-1::foundation-model/anthropic.claude-opus-4-20250514-v1:0",
        // Third-party Bedrock vendors encode parameter counts and
        // quantization detail that only reads correctly byte-exact.
        "meta.llama3-1-405b-instruct-v1:0",
        "qwen.qwen3-coder-480b-a35b-v1:0",
        // `-vl` is a family word, not a `-v<major>` revision, so the
        // revision split must not fire here.
        "qwen.qwen3-vl-235b-a22b",
        "meta.llama3-1-70b-instruct-v1:0:128k",
        "google.gemma-3-27b-it",
        "zai.glm-4.7-flash",
        "mistral.devstral-2-123b",
        "mistral.mistral-large-2407-v1:0",
        "cohere.command-r-plus-v1:0",
        "ai21.jamba-1-5-large-v1:0",
        "writer.palmyra-x5-v1:0",
        "stability.sd3-5-large-v1:0",
        "deepseek.r1-v1:0",
        "us.deepseek.r1-v1:0",
        "openai.gpt-oss-120b-1:0",
        "moonshotai.kimi-k2-instruct-v1:0",
        "minimax.m2-v1:0",
        "zai.glm-4-6-v1:0",
        "nvidia.nemotron-super-v1:0",
        "google.gemini-2-5-pro-v1:0",
    ] {
        assert!(
            pretty_known_model_family(raw).is_none(),
            "{raw} should stay verbatim"
        );
    }
}

#[test]
fn pretty_model_display_name_handles_empty_and_unknown() {
    assert_eq!(pretty_model_display_name(""), "your default model");
    assert_eq!(pretty_model_display_name("   "), "your default model");
    // Unknown shapes fall back to a title-cased dashed rendering.
    assert_eq!(
        pretty_model_display_name("some-new-model"),
        "Some New Model"
    );
}

#[test]
#[ignore = "developer review: dumps raw -> pretty model name mapping for manual audit"]
fn dump_pretty_model_names_for_manual_audit() {
    let mut names: Vec<String> = Vec::new();
    for list in [
        crate::ALL_CLAUDE_MODELS,
        crate::ALL_OPENAI_MODELS,
        crate::OPENAI_API_ONLY_PRO_MODELS,
    ] {
        names.extend(list.iter().map(|m| m.to_string()));
    }
    if let Ok(extra) = std::fs::read_to_string("/tmp/audit_names.txt") {
        names.extend(
            extra
                .lines()
                .map(|l| l.trim().to_string())
                .filter(|l| !l.is_empty()),
        );
    }
    names.sort();
    names.dedup();
    for name in names {
        let pretty = pretty_known_model_family(&name);
        println!(
            "{:<42} => {}",
            name,
            pretty.unwrap_or_else(|| format!("(verbatim) {name}"))
        );
    }
}
