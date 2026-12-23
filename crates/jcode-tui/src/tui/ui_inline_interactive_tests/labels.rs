// Purpose: Check model, route, method and warning labels.
// Invariants: Compare the exact label text for each entry state.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/ui_inline_interactive_tests/labels.rs
// └── crates/jcode-tui/src/tui/ui_inline_interactive_tests.rs
use super::*;

#[test]
fn fallback_route_details_are_warning_limited() {
    assert!(route_detail_is_limited(
        "https://mkp-api.fptcloud.com; fallback: static provider model list"
    ));
    assert_eq!(picker_row_marker(true, false, true), "⚠");
    assert_eq!(picker_row_marker(false, false, true), "⚠");
}

#[test]
fn picker_row_marker_uses_explicit_unavailable_marker() {
    assert_eq!(picker_row_marker(true, true, false), "×");
    assert_eq!(picker_row_marker(false, true, false), "×");
    // Limited routes keep their warning marker even when selected, so the
    // fallback/limited signal never disappears while navigating.
    assert_eq!(picker_row_marker(true, false, true), "⚠");
    assert_eq!(picker_row_marker(false, false, true), "⚠");
    assert_eq!(picker_row_marker(true, false, false), "▸");
    assert_eq!(picker_row_marker(false, false, false), " ");
}

#[test]
fn route_detail_display_text_prefixes_unavailable_reason() {
    assert_eq!(
        route_detail_display_text("credentials expired", true).as_deref(),
        Some("unavailable · credentials expired")
    );
    assert_eq!(
        route_detail_display_text("no matching configured provider route", true).as_deref(),
        Some("unavailable · no matching configured provider route")
    );
    assert_eq!(
        route_detail_display_text("", true).as_deref(),
        Some("unavailable")
    );
    assert_eq!(route_detail_display_text("", false), None);
    assert_eq!(
        route_detail_display_text("catalog still loading", false).as_deref(),
        Some("catalog still loading")
    );
}

#[test]
fn model_picker_method_display_uses_user_friendly_labels() {
    assert_eq!(api_method_display("openai-oauth@work"), "oauth");
    assert_eq!(api_method_display("claude-oauth@personal"), "oauth");
    assert_eq!(api_method_display("openai-oauth"), "oauth");
    assert_eq!(api_method_display("openai-api-key"), "api key");
    assert_eq!(api_method_display("openai-compatible:comtegra"), "api key");
}

#[test]
fn oauth_row_displays_email_instead_of_account_label() {
    let mut picker = sample_picker();
    let route = &mut picker.entries[0].options[0];
    route.api_method = "openai-oauth@work".into();
    route.detail = "account f***n@example.com · expired".into();
    assert_eq!(route_method_display(route), "oauth · f***n@example.com");
    route.detail = "account work · quota reached, contact support@example.com".into();
    assert_eq!(route_method_display(route), "oauth · Email unavailable");
    route.detail = "[global] account f***n@example.com".into();
    assert!(route_method_display(route).contains("f***n@example.com"));
    route.api_method = "openai-api-key".into();
    assert_eq!(route_method_display(route), "api key");
}

#[test]
fn picker_entry_display_name_labels_recently_added_models_as_new() {
    let mut picker = sample_picker();
    let entry = &mut picker.entries[0];
    entry.is_current = false;
    entry.options[0].detail = "recently added · https://llm.comtegra.cloud/v1".to_string();

    assert!(picker_entry_display_name(entry).contains(" new"));
}

#[test]
fn picker_entry_display_name_labels_recommended_even_when_current() {
    let mut picker = sample_picker();
    let entry = &mut picker.entries[0];
    entry.is_current = true;
    entry.recommended = true;

    assert!(picker_entry_display_name(entry).contains("★"));
}

#[test]
fn picker_entry_display_name_labels_default_models_explicitly() {
    let mut picker = sample_picker();
    let entry = &mut picker.entries[0];
    entry.is_default = true;

    assert!(picker_entry_display_name(entry).contains(" default"));
}

#[test]
fn picker_entry_display_name_prettifies_known_model_families() {
    let mut picker = sample_picker();
    let entry = &mut picker.entries[0];
    entry.recommended = false;
    entry.is_current = false;
    entry.name = "claude-opus-4-8".to_string();
    assert_eq!(picker_entry_display_name(entry), "Claude Opus 4.8");

    entry.name = "gpt-5.5".to_string();
    assert_eq!(picker_entry_display_name(entry), "GPT-5.5");
}

#[test]
fn picker_entry_display_name_keeps_unknown_and_namespaced_ids_verbatim() {
    let mut picker = sample_picker();
    let entry = &mut picker.entries[0];
    entry.recommended = false;
    entry.is_current = false;
    for raw in [
        "deepseek-ai/DeepSeek-V3",
        "qwen3-coder-plus",
        "openai/gpt-5.5",
        "gpt-oss-120b",
        "GLM-5.1",
    ] {
        entry.name = raw.to_string();
        assert_eq!(picker_entry_display_name(entry), raw);
    }
}

#[test]
fn picker_entry_display_name_labels_favorites() {
    let mut picker = sample_picker();
    let entry = &mut picker.entries[0];
    entry.is_favorite = true;
    entry.recommended = true;

    assert!(picker_entry_display_name(entry).contains("♥"));
}
