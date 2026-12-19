// Purpose: Check display aliases, picker actions, emoji overrides, banked resets and failover defaults.
// Invariants: Keep removed settings loadable and restore environment state after display overrides.
// Outbound module/file tree:
// crates/jcode-base/src/config_tests/display.rs
// ├── crates/jcode-base/src/config.rs
// ├── crates/jcode-base/src/config/env_overrides.rs
// ├── crates/jcode-base/src/config_tests.rs
// ├── crates/jcode-base/src/env.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-env/src/lib.rs
// └── external: toml [test]
use super::*;

#[test]
fn test_ambient_visible_defaults_to_true() {
    assert!(AmbientConfig::default().visible);
}

#[test]
fn test_display_auto_server_reload_defaults_to_true() {
    assert!(DisplayConfig::default().auto_server_reload);
}

#[test]
fn test_display_alignment_defaults_to_left() {
    assert!(!DisplayConfig::default().centered);
}

#[test]
fn display_emoji_defaults_on_and_deserializes_off() {
    assert!(DisplayConfig::default().emoji);
    let cfg: Config = toml::from_str("[display]\nemoji = false\n").expect("config parses");
    assert!(!cfg.display.emoji);
}

#[test]
fn test_provider_failover_defaults_match_new_behavior() {
    let provider = Config::default().provider;
    assert_eq!(
        provider.cross_provider_failover,
        crate::config::CrossProviderFailoverMode::Countdown
    );
    assert!(provider.same_provider_account_failover);
    assert!(!provider.openai_auto_banked_reset);
    assert!(!provider.anthropic_auto_fable_reset);
}

#[test]
fn automatic_banked_reset_requires_explicit_opt_in() {
    let cfg: Config = toml::from_str("[provider]\nopenai_auto_banked_reset = true\n").unwrap();
    assert!(cfg.provider.openai_auto_banked_reset);
    let cfg: Config = toml::from_str("[provider]\n").unwrap();
    assert!(!cfg.provider.openai_auto_banked_reset);
    assert!(!cfg.provider.anthropic_auto_fable_reset);
    let cfg: Config = toml::from_str("[provider]\nanthropic_auto_fable_reset = true\n").unwrap();
    assert!(cfg.provider.anthropic_auto_fable_reset);
    assert!(!cfg.provider.openai_auto_banked_reset);
}

#[test]
fn automatic_reset_routes_first_by_default_and_can_be_overridden() {
    let cfg: Config = toml::from_str("[provider]\n").unwrap();
    assert!(cfg.provider.auto_reset_only_when_no_routes);
    assert!(ProviderConfig::default().auto_reset_only_when_no_routes);
    let cfg: Config = toml::from_str(
        "[provider]\nopenai_auto_banked_reset = true\nanthropic_auto_fable_reset = true\nauto_reset_only_when_no_routes = false\n",
    ).unwrap();
    assert!(!cfg.provider.auto_reset_only_when_no_routes);
    assert!(cfg.provider.openai_auto_banked_reset);
    assert!(cfg.provider.anthropic_auto_fable_reset);
}

#[test]
fn test_provider_failover_disabled_aliases_parse_as_manual() {
    for value in ["off", "false", "disabled", "none"] {
        let cfg: Config = toml::from_str(&format!(
            "[provider]\ncross_provider_failover = \"{value}\"\n"
        ))
        .unwrap_or_else(|error| panic!("{value} should parse: {error}"));
        assert_eq!(
            cfg.provider.cross_provider_failover,
            crate::config::CrossProviderFailoverMode::Manual
        );
        assert_eq!(
            crate::config::CrossProviderFailoverMode::parse(value),
            Some(crate::config::CrossProviderFailoverMode::Manual)
        );
    }
}

#[test]
fn test_native_scrollbars_default_to_enabled() {
    let display = DisplayConfig::default();
    assert!(display.native_scrollbars.chat);
    assert!(display.native_scrollbars.side_panel);
}

#[test]
fn test_copy_badge_alt_label_defaults_to_auto_and_deserializes() {
    assert!(DisplayConfig::default().copy_badge_alt_label.is_empty());

    let cfg: Config = toml::from_str(
        r#"
        [display]
        copy_badge_alt_label = "Option"
        "#,
    )
    .expect("config should deserialize");

    assert_eq!(cfg.display.copy_badge_alt_label, "Option");
}

#[test]
fn test_session_picker_resume_action_defaults_to_current_terminal() {
    assert_eq!(
        Config::default().keybindings.session_picker_enter,
        SessionPickerResumeAction::CurrentTerminal
    );
    assert_eq!(
        SessionPickerResumeAction::CurrentTerminal.alternate(),
        SessionPickerResumeAction::NewTerminal
    );
}

#[test]
fn test_session_picker_resume_action_deserializes_kebab_case() {
    let cfg: Config = toml::from_str(
        r#"
        [keybindings]
        session_picker_enter = "current-terminal"
        "#,
    )
    .expect("config should deserialize");

    assert_eq!(
        cfg.keybindings.session_picker_enter,
        SessionPickerResumeAction::CurrentTerminal
    );
}

#[test]
fn test_env_override_auto_server_reload() {
    let _guard = crate::storage::lock_test_env();
    let prev = jcode_env::var_os("JCODE_AUTO_SERVER_RELOAD");
    crate::env::set_var("JCODE_AUTO_SERVER_RELOAD", "false");

    let mut cfg = Config::default();
    cfg.apply_env_overrides();

    assert!(!cfg.display.auto_server_reload);

    if let Some(prev) = prev {
        crate::env::set_var("JCODE_AUTO_SERVER_RELOAD", prev);
    } else {
        crate::env::remove_var("JCODE_AUTO_SERVER_RELOAD");
    }
}

#[test]
fn no_emoji_environment_override_disables_emoji() {
    let _guard = crate::storage::lock_test_env();
    let prev = jcode_env::var_os("JCODE_NO_EMOJI");
    crate::env::set_var("JCODE_NO_EMOJI", "1");
    let mut cfg = Config::default();
    cfg.apply_env_overrides();
    assert!(!cfg.display.emoji);

    crate::env::set_var("JCODE_NO_EMOJI", "false");
    cfg.display.emoji = false;
    cfg.apply_env_overrides();
    assert!(cfg.display.emoji);

    restore_env_var("JCODE_NO_EMOJI", prev);
}

#[test]
fn test_env_override_native_scrollbars() {
    let _guard = crate::storage::lock_test_env();
    let prev_chat = jcode_env::var_os("JCODE_CHAT_NATIVE_SCROLLBAR");
    let prev_side = jcode_env::var_os("JCODE_SIDE_PANEL_NATIVE_SCROLLBAR");
    crate::env::set_var("JCODE_CHAT_NATIVE_SCROLLBAR", "true");
    crate::env::set_var("JCODE_SIDE_PANEL_NATIVE_SCROLLBAR", "false");

    let mut cfg = Config::default();
    cfg.apply_env_overrides();

    assert!(cfg.display.native_scrollbars.chat);
    assert!(!cfg.display.native_scrollbars.side_panel);

    if let Some(prev) = prev_chat {
        crate::env::set_var("JCODE_CHAT_NATIVE_SCROLLBAR", prev);
    } else {
        crate::env::remove_var("JCODE_CHAT_NATIVE_SCROLLBAR");
    }
    if let Some(prev) = prev_side {
        crate::env::set_var("JCODE_SIDE_PANEL_NATIVE_SCROLLBAR", prev);
    } else {
        crate::env::remove_var("JCODE_SIDE_PANEL_NATIVE_SCROLLBAR");
    }
}

#[test]
fn test_removed_pinned_diff_mode_falls_back_inline() {
    let cfg: Config = toml::from_str(
        "[display]\ndiff_mode = 'pinned'\ndiff_line_wrap = false\ncentered = true\n",
    )
    .expect("legacy pinned diff settings must not invalidate the config");
    assert_eq!(cfg.display.diff_mode, DiffDisplayMode::Inline);
    assert!(cfg.display.centered, "unrelated settings must survive");
}

#[test]
fn test_env_override_removed_pinned_diff_mode_is_ignored() {
    let _guard = crate::storage::lock_test_env();
    let prev = jcode_env::var_os("JCODE_DIFF_MODE");
    for removed in ["pinned", "pin"] {
        crate::env::set_var("JCODE_DIFF_MODE", removed);
        let mut cfg = Config::default();
        cfg.apply_env_overrides();
        assert_eq!(cfg.display.diff_mode, DiffDisplayMode::Inline);

        cfg.display.diff_mode = DiffDisplayMode::File;
        cfg.apply_env_overrides();
        assert_eq!(cfg.display.diff_mode, DiffDisplayMode::File);
    }
    restore_env_var("JCODE_DIFF_MODE", prev);
}

#[test]
fn test_env_override_diff_mode_full_inline() {
    let _guard = crate::storage::lock_test_env();
    let prev = jcode_env::var_os("JCODE_DIFF_MODE");
    crate::env::set_var("JCODE_DIFF_MODE", "full-inline");

    let mut cfg = Config::default();
    cfg.apply_env_overrides();

    assert_eq!(cfg.display.diff_mode, DiffDisplayMode::FullInline);

    if let Some(prev) = prev {
        crate::env::set_var("JCODE_DIFF_MODE", prev);
    } else {
        crate::env::remove_var("JCODE_DIFF_MODE");
    }
}

/// `display.overscroll_status` was removed; configs that still set it (users
/// had `"on"` written by older versions) must load without losing settings.
#[test]
fn removed_overscroll_status_key_still_loads_config() {
    let config = toml::from_str::<Config>(
        "[display]\ncentered = true\noverscroll_status = \"on\"\nusage_display = \"used\"\n",
    )
    .expect("legacy key must not break config");
    assert!(config.display.centered);
    assert_eq!(config.display.usage_display, "used");
}
