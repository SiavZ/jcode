// Purpose: Test terminal diagnosis, setup idempotence, modified Enter encoding and activation advice.
// Invariants: Write only fixture paths and verify existing terminal configuration survives setup.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/terminal_setup/tests.rs
// ├── crates/jcode-tui/src/tui/terminal_setup.rs
// └── external: tempfile [test]
use super::*;

#[test]
fn tmux_is_diagnosed_first_because_it_masks_a_capable_terminal() {
    // Ghostty fully supports the protocol, but inside tmux the keys still do
    // not arrive, so tmux is the thing to fix.
    assert_eq!(diagnose(Some("ghostty"), true), SetupTarget::Tmux);
    assert_eq!(diagnose(Some("WezTerm"), true), SetupTarget::Tmux);
}

#[test]
fn wezterm_is_diagnosed_case_insensitively() {
    // TERM_PROGRAM casing varies between launch methods.
    assert_eq!(diagnose(Some("WezTerm"), false), SetupTarget::WezTerm);
    assert_eq!(diagnose(Some("wezterm"), false), SetupTarget::WezTerm);
}

#[test]
fn unknown_terminals_fall_back_to_the_apple_terminal_explanation() {
    // The fallback explains the underlying 0x0d collision and names capable
    // terminals, which is useful advice for any unsupported terminal.
    assert_eq!(
        diagnose(Some("Apple_Terminal"), false),
        SetupTarget::AppleTerminal
    );
    assert_eq!(diagnose(None, false), SetupTarget::AppleTerminal);
}

#[test]
fn apply_routes_each_target_to_its_own_fix() {
    let home = tempfile::tempdir().expect("tempdir");
    assert!(matches!(
        apply(SetupTarget::Tmux, home.path()).expect("tmux"),
        Applied::Changed { .. }
    ));
    assert!(std::fs::metadata(tmux_config_path(home.path())).is_ok());

    assert!(matches!(
        apply(SetupTarget::AppleTerminal, home.path()).expect("apple"),
        Applied::Manual { .. }
    ));
}

#[test]
fn applying_tmux_setup_creates_config_then_becomes_a_no_op() {
    let home = tempfile::tempdir().expect("tempdir");
    let first = apply_tmux(home.path()).expect("first apply");
    assert!(matches!(first, Applied::Changed { .. }), "got {first:?}");

    let written = std::fs::read_to_string(tmux_config_path(home.path())).expect("read config");
    assert!(written.contains("set -s extended-keys on"));
    assert!(written.contains("csi-u"));

    // Re-running must not duplicate the block.
    assert_eq!(
        apply_tmux(home.path()).expect("second apply"),
        Applied::AlreadyConfigured
    );
    assert_eq!(
        std::fs::read_to_string(tmux_config_path(home.path())).expect("reread"),
        written
    );
}

#[test]
fn applying_tmux_setup_preserves_existing_user_config() {
    let home = tempfile::tempdir().expect("tempdir");
    std::fs::write(tmux_config_path(home.path()), "set -g mouse on\n").expect("seed");

    apply_tmux(home.path()).expect("apply");

    let written = std::fs::read_to_string(tmux_config_path(home.path())).expect("read");
    assert!(
        written.contains("set -g mouse on"),
        "must not clobber existing settings: {written}"
    );
    assert!(written.contains("extended-keys on"));
}

#[test]
fn applying_wezterm_setup_writes_a_loadable_config_when_absent() {
    let home = tempfile::tempdir().expect("tempdir");
    let result = apply_wezterm(home.path()).expect("apply");
    assert!(matches!(result, Applied::Changed { .. }), "got {result:?}");

    let written = std::fs::read_to_string(wezterm_config_path(home.path())).expect("read config");
    // A WezTerm config is only valid if it returns the config object.
    assert!(written.contains("config_builder()"));
    assert!(written.contains(WEZTERM_CONFIG_LINE));
    assert!(written.trim_end().ends_with("return config"));
    assert!(wezterm_config_is_configured(&written));
    assert_eq!(
        apply_wezterm(home.path()).expect("second apply"),
        Applied::AlreadyConfigured
    );
}

#[test]
fn applying_wezterm_setup_never_rewrites_an_existing_config() {
    let home = tempfile::tempdir().expect("tempdir");
    let original = "local wezterm = require 'wezterm'\nreturn { font_size = 12 }\n";
    std::fs::write(wezterm_config_path(home.path()), original).expect("seed");

    let result = apply_wezterm(home.path()).expect("apply");
    assert!(
        matches!(result, Applied::Manual { .. }),
        "editing an unfamiliar Lua config could break it, so instruct instead: {result:?}"
    );
    assert_eq!(
        std::fs::read_to_string(wezterm_config_path(home.path())).expect("reread"),
        original,
        "the user's config must be left untouched"
    );
}

#[test]
fn apple_terminal_guidance_names_the_real_cause_and_a_real_fix() {
    let Applied::Manual { message } = apple_terminal_guidance() else {
        panic!("Terminal.app cannot be fixed by writing config");
    };
    // The user needs to know why, and what actually resolves it.
    assert!(message.contains("0x0d"));
    assert!(message.contains("Ghostty") && message.contains("iTerm2"));
    assert!(message.contains(&apple_terminal_shift_return_value()));
}

#[test]
fn shift_enter_csi_u_matches_the_kitty_protocol_encoding() {
    // keycode 13 = Enter, modifier 2 = 1 + shift bit. crossterm decodes this
    // back into KeyCode::Enter + KeyModifiers::SHIFT.
    assert_eq!(SHIFT_ENTER_CSI_U, "\x1b[13;2u");
    assert_eq!(
        SHIFT_ENTER_HEX_CODES,
        SHIFT_ENTER_CSI_U.as_bytes(),
        "the hex codes we write into terminal configs must be the exact \
         sequence crossterm parses"
    );
}

#[test]
fn apple_terminal_value_spells_the_escape_in_octal() {
    assert_eq!(apple_terminal_shift_return_value(), "\\033[13;2u");
}

#[test]
fn apple_terminal_key_encodes_shift_plus_return() {
    // `$` is Terminal.app's Shift prefix; \015 is octal for 0x0d (Return).
    assert_eq!(APPLE_TERMINAL_SHIFT_RETURN_KEY, "$\\015");
    assert_eq!(u8::from_str_radix("15", 8).unwrap(), b'\r');
}

#[test]
fn tmux_block_sets_every_option_required_for_forwarding() {
    // Missing any one of these silently leaves Shift+Enter broken, so assert
    // all three rather than just that we wrote something.
    assert!(TMUX_CONFIG_BLOCK.contains("set -s extended-keys on"));
    assert!(TMUX_CONFIG_BLOCK.contains("set -s extended-keys-format csi-u"));
    assert!(TMUX_CONFIG_BLOCK.contains("terminal-features 'xterm*:extkeys'"));
}

#[test]
fn tmux_block_is_appended_to_an_existing_config_with_a_blank_line() {
    let updated = tmux_config_with_block("set -g mouse on").expect("should update");
    assert!(updated.starts_with("set -g mouse on\n\n"));
    assert!(updated.contains("extended-keys on"));
}

#[test]
fn tmux_block_is_not_appended_twice() {
    let once = tmux_config_with_block("").expect("should update");
    assert!(
        tmux_config_with_block(&once).is_none(),
        "re-running setup must be idempotent"
    );
}

#[test]
fn tmux_hand_written_equivalent_config_is_respected() {
    // A user who already configured this by hand should not get a duplicate.
    let hand_rolled = "set -s extended-keys on\nset -s extended-keys-format csi-u\n";
    assert!(tmux_config_is_configured(hand_rolled));
    assert!(tmux_config_with_block(hand_rolled).is_none());
}

#[test]
fn wezterm_detects_the_enabled_flag_and_ignores_comments() {
    assert!(wezterm_config_is_configured(
        "config.enable_kitty_keyboard = true"
    ));
    assert!(!wezterm_config_is_configured(
        "-- config.enable_kitty_keyboard = true"
    ));
    assert!(!wezterm_config_is_configured(
        "config.enable_kitty_keyboard = false"
    ));
    assert!(!wezterm_config_is_configured("config.font_size = 12"));
}

#[test]
fn config_paths_are_the_documented_locations() {
    let home = Path::new("/home/u");
    assert_eq!(tmux_config_path(home), Path::new("/home/u/.tmux.conf"));
    assert_eq!(wezterm_config_path(home), Path::new("/home/u/.wezterm.lua"));
    assert_eq!(
        apple_terminal_plist_path(home),
        Path::new("/home/u/Library/Preferences/com.apple.Terminal.plist")
    );
}

#[test]
fn every_target_explains_how_to_activate_the_change() {
    // Writing config without telling the user to reload leaves them thinking
    // the fix did not work.
    for target in [
        SetupTarget::AppleTerminal,
        SetupTarget::Tmux,
        SetupTarget::WezTerm,
    ] {
        assert!(!target.label().is_empty());
        assert!(
            target.activation_note().len() > 20,
            "{} needs an actionable activation note",
            target.label()
        );
    }
}

#[test]
fn setup_never_overwrites_a_config_it_could_not_read() {
    // Not valid UTF-8, so reading fails although the file exists.
    let unreadable: &[u8] = &[0xff, 0xfe, b'\n'];
    let home = tempfile::tempdir().expect("tempdir");
    let tmux = tmux_config_path(home.path());
    let wezterm = wezterm_config_path(home.path());
    for path in [&tmux, &wezterm] {
        std::fs::create_dir_all(path.parent().expect("parent")).expect("parent dir");
        std::fs::write(path, unreadable).expect("seed");
    }

    assert!(apply_tmux(home.path()).is_err());
    assert!(apply_wezterm(home.path()).is_err());
    for path in [&tmux, &wezterm] {
        assert_eq!(std::fs::read(path).expect("reread"), unreadable);
    }
}
