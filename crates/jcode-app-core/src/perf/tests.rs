// Purpose: Exercise resource thresholds, terminal penalties and synthetic rendering policies.
// Invariants: Check tier effects on both animation gates and independent refresh intervals.
// Outbound module/file tree:
// crates/jcode-app-core/src/perf/tests.rs
// ├── crates/jcode-app-core/src/perf.rs
// ├── crates/jcode-base/src/config.rs
// ├── crates/jcode-env/src/lib.rs
// └── external: std [test]
use super::*;

#[test]
fn test_ssh_is_minimal() {
    let tier = compute_tier(
        Some(0.1),
        Some(8),
        Some(8000),
        Some(16000),
        true,
        false,
        "kitty",
    );
    assert_eq!(tier, PerformanceTier::Minimal);
}

#[test]
fn test_healthy_system_is_full() {
    let tier = compute_tier(
        Some(0.5),
        Some(8),
        Some(8000),
        Some(16000),
        false,
        false,
        "kitty",
    );
    assert_eq!(tier, PerformanceTier::Full);
}

#[test]
fn test_high_load_reduces() {
    let tier = compute_tier(
        Some(12.0),
        Some(4),
        Some(8000),
        Some(16000),
        false,
        false,
        "kitty",
    );
    assert!(matches!(
        tier,
        PerformanceTier::Reduced | PerformanceTier::Minimal
    ));
}

#[test]
fn test_low_memory_reduces() {
    let tier = compute_tier(
        Some(0.5),
        Some(8),
        Some(400),
        Some(16000),
        false,
        false,
        "kitty",
    );
    assert!(matches!(
        tier,
        PerformanceTier::Reduced | PerformanceTier::Minimal
    ));
}

#[test]
fn test_wsl_penalty() {
    let tier_no_wsl = compute_tier(
        Some(0.5),
        Some(4),
        Some(3000),
        Some(8000),
        false,
        false,
        "wezterm",
    );
    let tier_wsl = compute_tier(
        Some(0.5),
        Some(4),
        Some(3000),
        Some(8000),
        false,
        true,
        "wezterm",
    );
    assert!(tier_wsl as i32 >= tier_no_wsl as i32);
}

#[test]
fn test_windows_terminal_penalty() {
    let tier_kitty = compute_tier(
        Some(0.7),
        Some(4),
        Some(2500),
        Some(8000),
        false,
        false,
        "kitty",
    );
    let tier_wt = compute_tier(
        Some(0.7),
        Some(4),
        Some(2500),
        Some(8000),
        false,
        false,
        "windows-terminal",
    );
    assert!(tier_wt as i32 >= tier_kitty as i32);
}

#[test]
fn test_profile_accessors() {
    let p = SystemProfile {
        load_avg_1m: Some(4.0),
        cpu_count: Some(8),
        available_memory_mb: Some(4000),
        total_memory_mb: Some(16000),
        is_ssh: false,
        is_wsl: false,
        terminal: "kitty".to_string(),
        tier: PerformanceTier::Full,
        fragile_glyph_cache: false,
    };
    assert!((p.load_ratio().unwrap() - 0.5).abs() < 0.01);
    assert!((p.memory_pressure().unwrap() - 0.75).abs() < 0.01);
}

#[test]
fn test_tier_display() {
    assert_eq!(PerformanceTier::Full.label(), "full");
    assert_eq!(PerformanceTier::Reduced.label(), "reduced");
    assert_eq!(PerformanceTier::Minimal.label(), "minimal");
}

#[test]
fn test_badge() {
    assert!(PerformanceTier::Full.badge().is_none());
    assert!(PerformanceTier::Reduced.badge().is_some());
    assert!(PerformanceTier::Minimal.badge().is_some());
}

#[test]
fn test_animation_gates() {
    assert!(PerformanceTier::Full.animations_enabled());
    assert!(PerformanceTier::Full.idle_animation_enabled());
    assert!(PerformanceTier::Full.prompt_entry_animation_enabled());

    assert!(PerformanceTier::Reduced.animations_enabled());
    assert!(!PerformanceTier::Reduced.idle_animation_enabled());
    assert!(PerformanceTier::Reduced.prompt_entry_animation_enabled());

    assert!(!PerformanceTier::Minimal.animations_enabled());
    assert!(!PerformanceTier::Minimal.idle_animation_enabled());
    assert!(!PerformanceTier::Minimal.prompt_entry_animation_enabled());
}

#[test]
fn test_tui_policy_caps_wsl_windows_terminal() {
    let profile = synthetic_profile(SyntheticSystemProfile::WslWindowsTerminal);
    let mut display = crate::config::DisplayConfig::default();
    display.mouse_capture = true;
    display.redraw_fps = 60;
    display.animation_fps = 60;
    let policy = tui_policy_for(&profile, &display);
    assert_eq!(policy.tier, PerformanceTier::Reduced);
    assert_eq!(policy.redraw_fps, 20);
    assert_eq!(policy.animation_fps, 1);
    assert!(!policy.enable_decorative_animations);
    assert!(!policy.enable_focus_change);
    assert!(!policy.enable_keyboard_enhancement);
    assert!(policy.simplified_model_picker);
    assert!(policy.enable_mouse_capture);
    assert_eq!(
        policy.linked_side_panel_refresh_interval,
        std::time::Duration::from_millis(1000)
    );
}

#[test]
fn test_tui_policy_keeps_native_defaults() {
    let profile = synthetic_profile(SyntheticSystemProfile::Native);
    let mut display = crate::config::DisplayConfig::default();
    display.mouse_capture = true;
    display.redraw_fps = 48;
    display.animation_fps = 50;
    let policy = tui_policy_for(&profile, &display);
    assert_eq!(policy.tier, PerformanceTier::Full);
    assert_eq!(policy.redraw_fps, 48);
    assert_eq!(policy.animation_fps, 50);
    assert!(policy.enable_decorative_animations);
    assert!(policy.enable_focus_change);
    assert_eq!(policy.enable_keyboard_enhancement, !cfg!(windows));
    assert!(!policy.simplified_model_picker);
    assert!(policy.enable_mouse_capture);
    assert_eq!(
        policy.linked_side_panel_refresh_interval,
        std::time::Duration::from_millis(250)
    );
}

#[test]
fn test_tui_policy_caps_generic_wsl_without_disabling_terminal_features() {
    let profile = synthetic_profile(SyntheticSystemProfile::Wsl);
    let mut display = crate::config::DisplayConfig::default();
    display.mouse_capture = false;
    display.redraw_fps = 60;
    display.animation_fps = 60;
    let policy = tui_policy_for(&profile, &display);
    assert_eq!(policy.redraw_fps, 30);
    assert_eq!(policy.animation_fps, 1);
    assert!(!policy.enable_decorative_animations);
    assert!(policy.enable_focus_change);
    assert_eq!(policy.enable_keyboard_enhancement, !cfg!(windows));
    assert!(!policy.simplified_model_picker);
    assert!(!policy.enable_mouse_capture);
    assert_eq!(
        policy.linked_side_panel_refresh_interval,
        std::time::Duration::from_millis(500)
    );
}

#[test]
fn test_tui_policy_disables_decorative_animation_on_windows_terminal_family() {
    let profile = SystemProfile {
        load_avg_1m: Some(0.2),
        cpu_count: Some(8),
        available_memory_mb: Some(8192),
        total_memory_mb: Some(16384),
        is_ssh: false,
        is_wsl: false,
        terminal: "windows-terminal".to_string(),
        tier: PerformanceTier::Full,
        fragile_glyph_cache: false,
    };
    let mut display = crate::config::DisplayConfig::default();
    display.redraw_fps = 60;
    display.animation_fps = 60;
    let policy = tui_policy_for(&profile, &display);
    assert_eq!(policy.redraw_fps, 60);
    assert_eq!(policy.animation_fps, 1);
    assert!(!policy.enable_decorative_animations);
}

#[test]
fn test_detect_runs() {
    let p = detect();
    assert!(!p.terminal.is_empty());
}

fn glyph_safe_profile(terminal: &str) -> SystemProfile {
    SystemProfile {
        load_avg_1m: Some(0.2),
        cpu_count: Some(8),
        available_memory_mb: Some(8192),
        total_memory_mb: Some(16384),
        is_ssh: false,
        is_wsl: false,
        terminal: terminal.to_string(),
        tier: PerformanceTier::Full,
        fragile_glyph_cache: true,
    }
}

#[test]
fn test_glyph_safe_mode_keeps_animations_and_caps_redraw() {
    // VS Code integrated terminal / Apple Terminal on macOS 26 corrupt the
    // GPU glyph atlas under truecolor color churn (#330). The root-cause fix
    // is color quantization in jcode-tui-style, so the perf policy keeps
    // decorative animations ON and only trims full-frame repaint pressure.
    let profile = glyph_safe_profile("vscode");
    let mut display = crate::config::DisplayConfig::default();
    display.redraw_fps = 60;
    display.animation_fps = 60;
    let policy = tui_policy_for(&profile, &display);
    assert_eq!(policy.tier, PerformanceTier::Full);
    assert!(policy.enable_decorative_animations);
    assert_eq!(policy.redraw_fps, 30);
    // Interactive features stay on; this is purely a rendering mitigation.
    assert!(policy.enable_focus_change);
    assert_eq!(policy.enable_keyboard_enhancement, !cfg!(windows));
}

#[test]
fn test_non_fragile_terminal_keeps_decorative_animations() {
    let profile = SystemProfile {
        fragile_glyph_cache: false,
        ..glyph_safe_profile("ghostty")
    };
    let mut display = crate::config::DisplayConfig::default();
    display.redraw_fps = 60;
    display.animation_fps = 60;
    let policy = tui_policy_for(&profile, &display);
    assert!(policy.enable_decorative_animations);
    assert_eq!(policy.redraw_fps, 60);
}

#[cfg(target_os = "macos")]
#[test]
fn test_detect_fragile_glyph_cache_targets_macos_terminals() {
    // Env override must not leak between cases.
    let prev = jcode_env::var("JCODE_GLYPH_SAFE_MODE").ok();
    jcode_env::remove_var("JCODE_GLYPH_SAFE_MODE");
    assert!(detect_fragile_glyph_cache("vscode"));
    assert!(detect_fragile_glyph_cache("apple_terminal"));
    assert!(!detect_fragile_glyph_cache("ghostty"));
    assert!(!detect_fragile_glyph_cache("iterm.app"));
    assert!(!detect_fragile_glyph_cache("kitty"));
    if let Some(prev) = prev {
        jcode_env::set_var("JCODE_GLYPH_SAFE_MODE", prev);
    }
}
