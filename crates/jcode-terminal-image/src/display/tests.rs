// Purpose: Check redirection, desktop detection, iTerm2 opt-in, tmux payloads and terminal sizing.
// Invariants: Run environment-dependent desktop detection in an exact-name child test and verify the child executed.
// Outbound module/file tree:
// crates/jcode-terminal-image/src/display/tests.rs
// ├── crates/jcode-env/src/lib.rs
// ├── crates/jcode-terminal-image/src/display.rs
// ├── crates/jcode-terminal-image/src/display/dimensions.rs
// └── external: std::env [test]
use super::*;

#[test]
fn test_protocol_detection() {
    // This test just verifies the detection doesn't panic
    let protocol = ImageProtocol::detect();
    println!("Detected protocol: {:?}", protocol);
}

#[test]
fn redirected_stdout_disables_every_image_protocol() {
    for protocol in [
        ImageProtocol::Kitty,
        ImageProtocol::ITerm2,
        ImageProtocol::Sixel,
        ImageProtocol::None,
    ] {
        assert!(!can_display_to_stdout(protocol, false));
    }
}

#[test]
fn terminal_stdout_still_allows_supported_image_protocols() {
    assert!(can_display_to_stdout(ImageProtocol::Kitty, true));
    assert!(can_display_to_stdout(ImageProtocol::ITerm2, true));
    assert!(can_display_to_stdout(ImageProtocol::Sixel, true));
    assert!(!can_display_to_stdout(ImageProtocol::None, true));
}

#[test]
fn iterm2_payload_sets_both_cell_dimensions() {
    let payload = iterm2_payload("bmFtZQ==", 1234, 40, 12, "QUJD", false);
    assert!(payload.starts_with("\x1b]1337;File="), "{payload}");
    assert!(payload.contains("size=1234"), "{payload}");
    // Height in cells must be explicit so iTerm2 does not reflow rows.
    assert!(payload.contains("width=40;height=12"), "{payload}");
    assert!(payload.contains("preserveAspectRatio=1"), "{payload}");
    assert!(payload.ends_with("QUJD\x07"), "{payload}");
}

#[test]
fn iterm2_payload_uses_tmux_passthrough_inside_tmux() {
    let payload = iterm2_payload("bmFtZQ==", 1, 4, 2, "QQ==", true);
    assert!(payload.starts_with("\x1bPtmux;\x1b\x1b]1337;"), "{payload}");
    assert!(payload.ends_with("\x07\x1b\\"), "{payload}");
}

#[test]
fn iterm2_images_are_disabled_unless_opted_in() {
    // Default (no opt-in env var in test process): iTerm2 is treated as
    // having no usable image protocol.
    assert_eq!(iterm2_protocol(), ImageProtocol::None);
    assert!(!iterm2_images_enabled());
}

#[test]
fn handterm_uses_kitty_graphics_protocol() {
    assert!(is_kitty_terminal_name("handterm"));
    assert!(is_kitty_terminal_name("HandTerm"));
}

#[test]
fn jcode_desktop_uses_kitty_graphics_protocol() {
    assert!(is_kitty_terminal_name("jcode-desktop"));
    assert!(is_kitty_terminal_name("Jcode-Desktop"));
    assert!(!is_kitty_terminal_name("jcode"));
    assert!(!is_kitty_terminal_name("xterm-256color"));
}

#[test]
fn jcode_desktop_environment_uses_kitty_graphics() {
    // Isolate environment-dependent detection from the parallel test suite.
    const CHILD: &str = "JCODE_TEST_DESKTOP_IMAGE_CHILD";
    if jcode_env::var_os(CHILD).is_some() {
        assert_eq!(ImageProtocol::detect(), ImageProtocol::Kitty);
        return;
    }
    let output = jcode_env::command(std::env::current_exe().unwrap())
        .args([
            "--exact",
            "display::tests::jcode_desktop_environment_uses_kitty_graphics",
            "--nocapture",
        ])
        .env(CHILD, "1")
        .env("TERM", "xterm-256color")
        .env("TERM_PROGRAM", "jcode-desktop")
        .env("COLORTERM", "truecolor")
        .env_remove("KITTY_WINDOW_ID")
        .env_remove("LC_TERMINAL")
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "Desktop protocol detection failed: {}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr),
    );
    assert!(String::from_utf8_lossy(&output.stdout).contains("1 passed"));
}

#[test]
fn test_calculate_display_size() {
    // Wide image
    let (w, h) = calculate_display_size(1920, 1080, 80, 24);
    assert!(w <= 80);
    assert!(h <= 24);

    // Tall image
    let (w, h) = calculate_display_size(1080, 1920, 80, 24);
    assert!(w <= 80);
    assert!(h <= 24);

    // Square image
    let (w, h) = calculate_display_size(500, 500, 80, 24);
    assert!(w <= 80);
    assert!(h <= 24);
}
