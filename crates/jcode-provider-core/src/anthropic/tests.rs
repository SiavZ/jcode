// Purpose: Check version and suffix normalization against the Claude capability and OAuth contracts.
// Invariants: Fixtures distinguish mandatory thinking from optional thinking and check output limits across the bundled catalog.
// Outbound module/file tree:
// crates/jcode-provider-core/src/anthropic/tests.rs
// ├── crates/jcode-provider-core/src/anthropic.rs
// └── crates/jcode-provider-core/src/models/offline.rs
use super::*;
use crate::ALL_CLAUDE_MODELS;

#[test]
fn opus_55_and_56_documented_capabilities_and_mandatory_thinking() {
    for model in [
        "claude-opus-5-6",
        "claude-opus-5-5",
        "claude-opus-5.5",
        "CLAUDE-OPUS-5-5-20260922[1m]",
    ] {
        assert!(anthropic_thinking_always_on(model), "{model}");
        assert_eq!(
            anthropic_context_mode(model),
            AnthropicContextMode::Native1M
        );
        assert!(anthropic_context_mode_is_verified(model));
        assert_eq!(anthropic_max_output_tokens(model), 128_000);
        let caps = anthropic_reasoning_caps(model);
        assert!(
            caps.adaptive_thinking && caps.output_effort && caps.xhigh_effort && caps.max_effort
        );
        assert!(!caps.manual_thinking);
    }
    assert!(anthropic_thinking_always_on("claude-sonnet-5-6"));
    assert!(anthropic_thinking_always_on("claude-fable-5-1"));
    assert!(anthropic_thinking_always_on("claude-fable-5.1-20260828"));
    assert!(anthropic_thinking_always_on("claude-fable-5-2"));
    assert!(anthropic_thinking_always_on("claude-fable-5.2"));
    for model in [
        "claude-opus-5",
        "claude-fable-5",
        "claude-opus-4-8",
        "claude-opus-5-50",
        "other-opus-5-5",
    ] {
        assert!(!anthropic_thinking_always_on(model), "{model}");
    }
}

#[test]
fn model_suffix_helpers_require_explicit_1m_suffix() {
    assert!(!anthropic_effectively_1m("claude-opus-4-6"));
    assert!(anthropic_effectively_1m("claude-opus-4-6[1m]"));
    assert_eq!(
        anthropic_strip_1m_suffix("claude-opus-4-6[1m]"),
        "claude-opus-4-6"
    );
}

#[test]
fn oauth_beta_headers_follow_1m_suffix() {
    assert_eq!(
        anthropic_oauth_beta_headers("claude-opus-4-6"),
        ANTHROPIC_OAUTH_BETA_HEADERS
    );
    assert_eq!(
        anthropic_oauth_beta_headers("claude-opus-4-6[1m]"),
        ANTHROPIC_OAUTH_BETA_HEADERS_1M
    );
}

#[test]
fn oauth_tool_names_go_out_unchanged_and_legacy_names_map_back() {
    for (local, legacy) in [
        ("bash", "Bash"),
        ("read", "Read"),
        ("subagent", "Agent"),
        ("schedule", "ScheduleWakeup"),
        ("skill_manage", "Skill"),
    ] {
        assert_eq!(anthropic_map_tool_name_for_oauth(local), local);
        assert_eq!(anthropic_map_tool_name_from_oauth(legacy), local);
        assert_eq!(anthropic_map_tool_name_from_oauth(local), local);
    }
    assert_eq!(anthropic_map_tool_name_for_oauth("custom"), "custom");
}

#[test]
fn oauth_betas_do_not_claim_claude_code() {
    assert!(ANTHROPIC_OAUTH_BETA_HEADERS.contains("oauth-2025-04-20"));
    assert!(!ANTHROPIC_OAUTH_BETA_HEADERS.contains("claude-code-"));
    assert!(!ANTHROPIC_OAUTH_BETA_HEADERS_1M.contains("claude-code-"));
}

#[test]
fn reasoning_caps_match_live_verified_generations() {
    // Full ladder: Fable 5 (live 2026-07-01), Sonnet 5 (live 2026-07-07),
    // Opus 5 (live 2026-07-24), Opus 4.7/4.8.
    for model in [
        "claude-fable-5-1",
        "claude-fable-5",
        "claude-sonnet-5",
        "claude-opus-5",
        "claude-opus-4-8",
        "claude-opus-4-7",
    ] {
        let caps = anthropic_reasoning_caps(model);
        assert!(caps.output_effort, "{model} should support output effort");
        assert!(caps.adaptive_thinking, "{model} should be adaptive");
        assert!(caps.xhigh_effort, "{model} should support xhigh");
        assert!(caps.max_effort, "{model} should support max");
        assert!(!caps.manual_thinking);
    }

    // Effort without xhigh: Opus/Sonnet 4.6, Mythos.
    for model in ["claude-opus-4-6", "claude-sonnet-4-6", "claude-mythos"] {
        let caps = anthropic_reasoning_caps(model);
        assert!(caps.output_effort, "{model} should support output effort");
        assert!(caps.adaptive_thinking);
        assert!(!caps.xhigh_effort, "{model} has no xhigh");
        assert!(caps.max_effort, "{model} still supports max");
    }

    // Manual thinking generations.
    let opus_4_5 = anthropic_reasoning_caps("claude-opus-4-5");
    assert!(opus_4_5.output_effort && opus_4_5.manual_thinking);
    assert!(!opus_4_5.adaptive_thinking && !opus_4_5.xhigh_effort && !opus_4_5.max_effort);
    let sonnet_3_7 = anthropic_reasoning_caps("claude-3-7-sonnet");
    assert!(sonnet_3_7.manual_thinking && !sonnet_3_7.output_effort);
    assert_eq!(
        anthropic_reasoning_caps("claude-sonnet-3-7"),
        sonnet_3_7,
        "version-first and version-last forms must match"
    );

    // No reasoning-effort support.
    for model in [
        "claude-sonnet-4-5",
        "claude-haiku-4-5",
        "claude-opus-4-1",
        "claude-3-5-haiku",
        "gpt-5.5",
    ] {
        assert!(
            !anthropic_reasoning_caps(model).supports_reasoning_effort(),
            "{model} should not support effort"
        );
    }
}

#[test]
fn max_output_tokens_match_published_model_limits() {
    // 128K-output generations, including dotted and [1m]/dated aliases.
    for model in [
        "claude-opus-5",
        "claude-opus-4-8",
        "claude-opus-4.8",
        "claude-opus-4-7",
        "claude-opus-4-6[1m]",
        "claude-sonnet-5",
        "claude-sonnet-4-6",
        "claude-fable-5",
        "Claude-Opus-5-20260724",
    ] {
        assert_eq!(
            anthropic_max_output_tokens(model),
            128_000,
            "{model} should allow 128K output"
        );
    }

    // Haiku 4.5 is a 64K-output model.
    assert_eq!(anthropic_max_output_tokens("claude-haiku-4-5"), 64_000);
    assert_eq!(
        anthropic_max_output_tokens("claude-haiku-4-5-20251001"),
        64_000
    );

    // Older generations keep the conservative legacy budget.
    for model in [
        "claude-opus-4-5",
        "claude-sonnet-4-5",
        "claude-sonnet-4-20250514",
        "claude-instant",
    ] {
        assert_eq!(
            anthropic_max_output_tokens(model),
            32_768,
            "{model} should keep the conservative default"
        );
    }
}

#[test]
fn max_output_tokens_never_undercut_the_legacy_default() {
    // Regression guard: a per-model budget must never be *smaller* than the
    // flat 32K default jcode shipped before, or turns that used to fit would
    // start truncating.
    for model in ALL_CLAUDE_MODELS {
        assert!(
            anthropic_max_output_tokens(model) >= 32_768,
            "{model} regressed below the legacy 32K output budget"
        );
    }
}

#[test]
fn reasoning_caps_normalize_suffixes_and_dots() {
    let base = anthropic_reasoning_caps("claude-sonnet-5");
    assert_eq!(anthropic_reasoning_caps("claude-sonnet-5[1m]"), base);
    assert_eq!(anthropic_reasoning_caps("claude-sonnet-5-20260701"), base);
    assert_eq!(anthropic_reasoning_caps("Claude-Sonnet-5"), base);
    assert_eq!(
        anthropic_reasoning_caps("claude-opus-4.6"),
        anthropic_reasoning_caps("claude-opus-4-6")
    );
}

#[test]
fn reasoning_caps_are_optimistic_for_future_generations() {
    // New 5.x+ models default to the full ladder (the runtime self-heals
    // on 400 by stripping reasoning fields), instead of silently
    // disabling effort until someone probes them.
    for model in [
        "claude-sonnet-5-1",
        "claude-sonnet-6",
        "claude-opus-5",
        "claude-haiku-5",
        "claude-fable-6",
        "claude-nova-5",
    ] {
        let caps = anthropic_reasoning_caps(model);
        assert_eq!(
            caps,
            anthropic_reasoning_caps("claude-fable-5"),
            "{model} should default to the full modern ladder"
        );
    }
    // But old/unversioned ids stay conservative.
    assert!(!anthropic_reasoning_caps("claude-haiku-4-5").supports_reasoning_effort());
    assert!(!anthropic_reasoning_caps("claude-instant").supports_reasoning_effort());
}
