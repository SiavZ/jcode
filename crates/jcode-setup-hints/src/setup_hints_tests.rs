// Purpose: Check startup behavior, persistence recovery, migration choices and learned shortcut notices.
// Invariants: Preserve per-platform guards and exercise state transitions with controlled fixtures.
// Outbound module/file tree:
// crates/jcode-setup-hints/src/setup_hints_tests.rs
// ├── crates/jcode-config-types/src/lib.rs
// ├── crates/jcode-setup-hints/src/launch_hotkeys.rs
// ├── crates/jcode-setup-hints/src/lib.rs
// ├── crates/jcode-setup-hints/src/linux.rs
// ├── crates/jcode-setup-hints/src/macos_install.rs
// ├── crates/jcode-setup-hints/src/macos_terminal.rs
// ├── crates/jcode-setup-hints/src/notices.rs
// ├── crates/jcode-setup-hints/src/setup_hints_tests/fixtures.rs
// ├── crates/jcode-setup-hints/src/setup_hints_tests/launch_agent.rs
// ├── crates/jcode-setup-hints/src/startup.rs
// ├── external: serde_json [test]
// └── external: tempfile [test]
use super::*;
use linux::{LinuxHotkeySetupAction, linux_hotkey_setup_action};
use macos_install::{mac_hotkey_action_for_state, mac_hotkey_launch_agent_plist};
use macos_terminal::{MacTerminalKind, paused_jcode_shell_command};
use notices::*;
use startup::{startup_hints_for_launch, windows_optional_setup_notice};
#[path = "setup_hints_tests/fixtures.rs"]
mod fixtures;
use fixtures::*;
#[cfg(target_os = "macos")]
#[path = "setup_hints_tests/launch_agent.rs"]
mod launch_agent;

#[test]
fn first_three_launches_do_not_show_alignment_tips() {
    for launch_count in 1..=3 {
        let state = SetupHintsState {
            launch_count,
            ..SetupHintsState::default()
        };
        assert!(
            startup_hints_for_launch(&state).is_none(),
            "launch {launch_count} should not show a generic alignment tip"
        );
    }
}

#[test]
fn launches_after_third_do_not_show_generic_alignment_tip() {
    let state = SetupHintsState {
        launch_count: 4,
        ..SetupHintsState::default()
    };

    assert!(startup_hints_for_launch(&state).is_none());
}

// Asserts the macOS-specific spawn notice text (`Cmd+;` etc.), so it only makes
// sense on macOS. On other platforms the notice uses different chords/wording.
#[cfg(target_os = "macos")]
#[test]
fn first_three_launches_can_include_hotkey_notice_too() {
    let message = spawn_message();
    assert!(!message.contains("Alt+C"));
    assert!(message.contains("Cmd+;"));
    assert_spawn_shortcuts(&message);
}

#[test]
fn default_resolved_hotkeys_match_legacy_three() {
    // With no config, the resolver reproduces the historical three hotkeys.
    let resolved = default_hotkeys();
    let chords: Vec<&str> = resolved.iter().map(|r| r.chord.as_str()).collect();
    assert_eq!(chords, vec!["cmd+;", "cmd+'", "cmd+shift+'"]);

    check_default_commands(&resolved);
}

#[test]
fn linux_hotkeys_install_automatically_and_respect_opt_out() {
    assert_eq!(
        linux_hotkey_setup_action(None, false, 0),
        LinuxHotkeySetupAction::Install,
        "a fresh install should configure compositor hotkeys automatically"
    );
    assert_eq!(
        linux_hotkey_setup_action(Some(true), true, 0),
        LinuxHotkeySetupAction::Refresh,
        "an older managed block should refresh automatically"
    );
    assert_eq!(
        linux_hotkey_setup_action(Some(true), true, LAUNCH_HOTKEY_TRACKING_VERSION),
        LinuxHotkeySetupAction::None,
        "an up-to-date install should remain idempotent"
    );
    assert_eq!(
        linux_hotkey_setup_action(Some(false), false, 0),
        LinuxHotkeySetupAction::None,
        "an explicit launch-hotkey opt-out must be honored"
    );
}

#[test]
fn baked_repo_hotkey_cds_into_fixed_dir() {
    let resolved = repo_hotkeys();
    assert_eq!(resolved.len(), 1);
    assert_eq!(resolved[0].chord, "cmd+[");
    let cmd = launch_hotkeys::shell_command_for(&resolved[0], "/usr/local/bin/jcode");
    assert!(cmd.contains("/Users/jeremy/jcode-github"));
    assert!(cmd.contains("cd \"$HOME\""), "must keep a home fallback");
    assert!(!cmd.contains("self-dev"));
}

#[test]
fn should_record_last_dir_skips_home_only() {
    use std::path::Path;
    let home = Path::new("/Users/jeremy");
    // Home itself is skipped (Cmd+; already covers home).
    assert!(!super::should_record_last_dir(home, Some(home)));
    // Any other project dir is recorded for Cmd+'.
    assert!(super::should_record_last_dir(
        Path::new("/Users/jeremy/projects/foo"),
        Some(home)
    ));
    // With no known home, always record.
    assert!(super::should_record_last_dir(home, None));
}

#[cfg(target_os = "macos")]
#[test]
fn install_writes_executable_scripts_and_plan() {
    let dir = tempfile::tempdir().expect("tempdir");
    let resolved = default_hotkeys();
    let plan = install_plan(dir.path(), &resolved);
    assert_eq!(plan.len(), resolved.len());
    executable_scripts(&plan);

    // Only the self-dev (3rd) script invokes the self-dev subcommand.
    let selfdev = std::fs::read_to_string(&plan[2].script).unwrap();
    assert!(selfdev.contains("self-dev"));
    let home = std::fs::read_to_string(&plan[0].script).unwrap();
    assert!(!home.contains("self-dev"));
}

#[test]
fn mac_hotkey_launch_agent_plist_uses_valid_xml_quotes() {
    let plist = launch_plist();

    assert!(plist.contains("<?xml version=\"1.0\" encoding=\"UTF-8\"?>"));
    assert!(plist.contains("<plist version=\"1.0\">"));
    assert!(!plist.contains("\\\""));
    assert!(plist.contains("<string>setup-hotkey</string>"));
    assert!(plist.contains("<string>--listen-macos-hotkey</string>"));
    // The listener must load into the GUI (Aqua) session so it has a
    // window-server connection and can receive Carbon hotkey events.
    assert!(plist.contains("<key>LimitLoadToSessionType</key>"));
    assert!(plist.contains("<string>Aqua</string>"));
}

#[test]
fn paused_jcode_shell_command_keeps_failures_visible() {
    let command = paused_jcode_shell_command("/tmp/jcode");
    assert!(command.contains("Press Enter to close"));
    assert!(command.contains("Jcode exited with status"));
    assert!(command.contains("jcode executable not found"));
}

#[test]
fn fresh_user_gets_hotkey_install() {
    let state = SetupHintsState::default();
    assert_eq!(
        mac_hotkey_action_for_state(&state, None),
        MacHotkeyAction::Install
    );
}

#[test]
fn legacy_configured_user_gets_migrated_on_update() {
    // Configured before the version field existed -> version defaults to 0.
    let state = installed(0);
    assert_eq!(
        mac_hotkey_action_for_state(&state, None),
        MacHotkeyAction::Migrate
    );
}

#[test]
fn current_version_user_is_left_alone() {
    let state = installed(HOTKEY_LISTENER_VERSION);
    assert_eq!(
        mac_hotkey_action_for_state(&state, None),
        MacHotkeyAction::None
    );
}

#[test]
fn previous_listener_version_user_gets_migrated_on_update() {
    // A user who already installed an earlier listener version (e.g. the v1
    // run-loop-only listener that still never fired) must be re-migrated to the
    // current listener on update.
    for old_version in 0..HOTKEY_LISTENER_VERSION {
        let state = installed(old_version);
        assert_eq!(
            mac_hotkey_action_for_state(&state, None),
            MacHotkeyAction::Migrate,
            "listener version {old_version} should be migrated"
        );
    }
}

#[test]
fn macos_terminal_notice_only_fires_for_default_terminal_app() {
    let mut state = SetupHintsState::default();
    let hints = macos_terminal_notice(&mut state, MacTerminalKind::AppleTerminal)
        .expect("Terminal.app should produce a notice");

    assert_eq!(
        hints.status_notice.as_deref(),
        Some("Tip: Terminal.app renders jcode poorly. Try Ghostty, iTerm2, or Alacritty.")
    );
    let (title, message) = hints.display_message.expect("expected display message");
    assert_eq!(title, "Terminal");
    assert!(message.contains("Terminal.app renders jcode poorly"));
    assert!(message.contains("Ghostty"));
    // It is a plain notice, not an AI handoff prompt.
    assert!(hints.auto_send_message.is_none());
    // The nudge is marked handled so it only ever shows once.
    assert!(state.mac_ghostty_guided);
    assert!(state.mac_ghostty_dismissed);
}

#[test]
fn macos_terminal_notice_silent_for_modern_terminals() {
    for terminal in modern_terminals() {
        let mut state = SetupHintsState::default();
        assert!(
            macos_terminal_notice(&mut state, terminal).is_none(),
            "{terminal:?} should not be nudged"
        );
        // Even when silent, the nudge is marked handled so we never re-check it.
        assert!(state.mac_ghostty_guided);
        assert!(state.mac_ghostty_dismissed);
    }
}

#[test]
fn nudge_budget_caps_at_max_and_persists() {
    let mut state = SetupHintsState::default();
    assert_eq!(state.terminal_nudge_count, 0);

    for shown in 1..=MAX_TERMINAL_NUDGES {
        assert!(
            state.nudge_budget_remaining(),
            "should still allow nudge before #{shown}"
        );
        state.terminal_nudge_count = shown;
    }

    // After MAX_TERMINAL_NUDGES, we stop asking even without an explicit dismiss.
    assert_eq!(state.terminal_nudge_count, MAX_TERMINAL_NUDGES);
    assert!(!state.nudge_budget_remaining());
}

#[test]
fn load_from_falls_back_to_bak_when_primary_missing() {
    // Primary file missing: must recover launch_count from the .bak instead of
    // resetting to default (which would re-trigger first-run onboarding).
    let loaded = load_files(None, Some(r#"{"launch_count":42}"#));
    assert_eq!(loaded.launch_count, 42);
}

#[test]
fn load_from_falls_back_to_bak_when_primary_corrupt_without_inline_recovery() {
    let loaded = load_files(Some(b"{not json"), Some(r#"{"launch_count":7}"#));
    assert_eq!(loaded.launch_count, 7);
}

#[test]
fn load_from_defaults_when_both_missing() {
    let loaded = load_files(None, None);
    assert_eq!(loaded.launch_count, 0);
}

#[test]
fn conflict_hint_decision_warns_only_when_conflicts_change() {
    // No conflicts ever: empty == empty => stay silent.
    assert_eq!(
        conflict_hint_decision("", ""),
        ConflictHintDecision::Unchanged
    );

    // New conflicts where there were none: warn.
    assert_eq!(
        conflict_hint_decision("keybindings.model_switch_next|ctrl+tab|ctrl+tab", ""),
        ConflictHintDecision::Warn
    );

    // Same conflicts as last time: stay silent.
    let sig = "keybindings.model_switch_next|ctrl+tab|ctrl+tab";
    assert_eq!(
        conflict_hint_decision(sig, sig),
        ConflictHintDecision::Unchanged
    );

    // Conflicts resolved since last time (had some, now none): update silently.
    assert_eq!(
        conflict_hint_decision("", sig),
        ConflictHintDecision::ResolvedSilently
    );

    // Conflict set changed (different conflicts): warn again.
    assert_eq!(
        conflict_hint_decision("keybindings.scroll_up|ctrl+k|ctrl+k", sig),
        ConflictHintDecision::Warn
    );
}

#[test]
fn keymap_conflict_hint_full_path_debounces_and_persists_signature() {
    use jcode_config_types::KeybindingsConfig;
    let cfg = KeybindingsConfig::default();
    let mut state = SetupHintsState::default();

    // 1) First time with a real conflict: warn + state changes.
    let conflicting = snapshot(vec![term("ctrl+tab", "next_tab")]);
    assert_first_conflict(&cfg, &conflicting, &mut state);
    // 2) Same conflict again: debounced, no state change.
    let (hint2, changed2) = keymap_conflict_hint_for(&cfg, &conflicting, &mut state);
    assert!(hint2.is_none(), "same conflict set must not re-warn");
    assert!(!changed2, "no state change when nothing changed");

    // 3) Conflict resolved (clean snapshot): silent, but signature cleared.
    let clean = snapshot(vec![term("cmd+t", "new_tab")]);
    let (hint3, changed3) = keymap_conflict_hint_for(&cfg, &clean, &mut state);
    assert!(hint3.is_none(), "resolved conflicts show nothing");
    assert!(changed3, "signature should be cleared");
    assert!(state.keymap_conflict_signature.is_empty());
}

#[test]
fn glyph_safe_notice_shows_once_then_debounces() {
    let mut state = SetupHintsState::default();

    // First launch in a fragile terminal: disclose the tradeoff and persist.
    let (hint, changed) = glyph_safe_notice_for(true, &mut state);
    assert!(
        hint.is_some(),
        "should disclose glyph-safe mode on first launch"
    );
    assert!(changed, "state should be marked shown");
    assert!(state.glyph_safe_notice_shown);
    let (title, body) = hint.unwrap().display_message.unwrap();
    assert_eq!(title, "Display");
    assert!(body.contains("quantizes colors"));
    assert!(body.contains("JCODE_GLYPH_SAFE_MODE=off"));

    // Subsequent launches: debounced, no repeat.
    let (hint2, changed2) = glyph_safe_notice_for(true, &mut state);
    assert!(hint2.is_none(), "must not re-disclose on later launches");
    assert!(!changed2);
}

#[test]
fn glyph_safe_notice_silent_on_robust_terminals() {
    let mut state = SetupHintsState::default();
    let (hint, changed) = glyph_safe_notice_for(false, &mut state);
    assert!(
        hint.is_none(),
        "no disclosure when glyph-safe mode is inactive"
    );
    assert!(!changed);
    assert!(!state.glyph_safe_notice_shown);
}

#[test]
fn launch_hotkey_notice_lists_all_unlearned_bindings() {
    let rows = default_rows();
    let usage = std::collections::HashMap::new();
    let lines = launch_hotkey_notice_lines(&rows, &usage, 1).expect("should show all bindings");
    assert_eq!(lines.len(), 3);
    assert_eq!(lines[0], "⌘; → home");
    assert!(lines[2].ends_with("[self-dev]"));
}

#[test]
fn launch_hotkey_notice_is_compact() {
    let rows = super_rows();
    let lines = launch_hotkey_notice_lines(&rows, &HashMap::new(), 1).unwrap();
    assert_eq!(
        compact_launch_hotkey_notice(&lines),
        "Hotkeys: Super+; → jcode · Super+' → home"
    );
}

#[test]
fn launch_hotkey_notice_hides_individually_learned_bindings() {
    let rows = project_rows();
    let mut usage = std::collections::HashMap::new();
    // cmd+; used enough to be considered learned; cmd+' still new.
    usage.insert("cmd+;".to_string(), LAUNCH_HOTKEY_LEARNED_USES);
    let lines = launch_hotkey_notice_lines(&rows, &usage, 1).expect("one binding still new");
    assert_eq!(lines.len(), 1);
    assert!(lines[0].starts_with("⌘' → last project"));
}

#[test]
fn launch_hotkey_notice_does_not_repeat_with_partially_learned_bindings() {
    let rows = project_rows();
    let mut usage = std::collections::HashMap::new();
    usage.insert("cmd+;".to_string(), LAUNCH_HOTKEY_LEARNED_USES);
    for launch_count in [2, 3, 10, 50, u64::MAX] {
        assert!(launch_hotkey_notice_lines(&rows, &usage, launch_count).is_none());
    }
}

#[test]
fn launch_hotkey_notice_does_not_repeat_even_when_hotkeys_are_never_used() {
    let rows = vec![row("cmd+;", "home", false)];
    let usage = std::collections::HashMap::new();
    for launch_count in [0, 2, 3, 10, 50, u64::MAX] {
        assert!(launch_hotkey_notice_lines(&rows, &usage, launch_count).is_none());
    }
}

#[test]
fn launch_hotkey_notice_hides_empty_or_fully_learned_bindings_on_first_launch() {
    let mut usage = std::collections::HashMap::new();
    assert!(launch_hotkey_notice_lines(&[], &usage, 1).is_none());
    let rows = vec![row("cmd+;", "home", false)];
    usage.insert("cmd+;".to_string(), LAUNCH_HOTKEY_LEARNED_USES);
    assert!(launch_hotkey_notice_lines(&rows, &usage, 1).is_none());
}

#[test]
fn disabled_config_wins_over_install_and_migrate() {
    // Fresh user with hotkeys disabled in config: never install (issue #670).
    let fresh = SetupHintsState::default();
    assert_eq!(
        mac_hotkey_action_for_state(&fresh, Some(false)),
        MacHotkeyAction::Disable
    );

    // Configured user on an old listener with hotkeys disabled: remove, not migrate.
    let legacy = installed(0);
    assert_eq!(
        mac_hotkey_action_for_state(&legacy, Some(false)),
        MacHotkeyAction::Disable
    );

    // Explicit enabled = true behaves like the unset default.
    assert_eq!(
        mac_hotkey_action_for_state(&fresh, Some(true)),
        MacHotkeyAction::Install
    );
}

#[test]
fn onboarding_start_choice_shown_defaults_false_and_round_trips() {
    let legacy: SetupHintsState = serde_json::from_str(r#"{"launch_count":2}"#).unwrap();
    assert!(!legacy.onboarding_start_choice_shown);
    let state = SetupHintsState {
        onboarding_start_choice_shown: true,
        ..Default::default()
    };
    let json = serde_json::to_string(&state).unwrap();
    let back: SetupHintsState = serde_json::from_str(&json).unwrap();
    assert!(back.onboarding_start_choice_shown);
}

#[test]
fn optional_windows_setup_is_passive_once_and_respects_prior_choices() {
    let mut state = SetupHintsState::default();
    for launch in 1..=9 {
        state.launch_count = launch;
        let notice = windows_optional_setup_notice(&state);
        assert_eq!(notice.is_some(), launch == 3);
        if let Some(notice) = notice {
            assert!(notice.auto_send_message.is_none());
            assert!(
                notice
                    .display_message
                    .unwrap()
                    .1
                    .contains("jcode setup-hotkey")
            );
        }
    }
    state.launch_count = 3;
    state.hotkey_dismissed = true;
    assert!(windows_optional_setup_notice(&state).is_none());
    state.hotkey_dismissed = false;
    state.hotkey_configured = true;
    assert!(windows_optional_setup_notice(&state).is_none());
}
