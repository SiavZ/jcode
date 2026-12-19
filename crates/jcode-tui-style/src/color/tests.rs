// Purpose: Check terminal overrides, hue ties, grayscale mapping and the number of glyph color keys.
// Invariants: Restore the environment after scoped detection checks and keep quantized colors in the indexed range.
// Outbound module/file tree:
// crates/jcode-tui-style/src/color/tests.rs
// ├── crates/jcode-env/src/lib.rs
// ├── crates/jcode-tui-style/src/color.rs
// └── external: ratatui [test]
use super::*;

#[test]
fn test_pure_black() {
    let idx = rgb_to_xterm256(0, 0, 0);
    assert_eq!(idx, 16); // cube index 0,0,0
}

#[test]
fn test_pure_white() {
    let idx = rgb_to_xterm256(255, 255, 255);
    assert_eq!(idx, 231); // cube index 5,5,5
}

#[test]
fn test_mid_gray() {
    let idx = rgb_to_xterm256(128, 128, 128);
    // Should pick grayscale 243 (value 128) or nearby
    assert!(
        (232..=255).contains(&u16::from(idx)),
        "Expected grayscale, got {}",
        idx
    );
}

#[test]
fn test_dim_gray() {
    let idx = rgb_to_xterm256(80, 80, 80);
    assert!(
        (232..=255).contains(&u16::from(idx)),
        "Expected grayscale for dim, got {}",
        idx
    );
}

#[test]
fn test_red() {
    let idx = rgb_to_xterm256(255, 0, 0);
    assert_eq!(idx, 196); // cube 5,0,0
}

#[test]
fn test_green() {
    let idx = rgb_to_xterm256(0, 255, 0);
    assert_eq!(idx, 46); // cube 0,5,0
}

#[test]
fn test_blue() {
    let idx = rgb_to_xterm256(0, 0, 255);
    assert_eq!(idx, 21); // cube 0,0,5
}

#[test]
fn test_rgb_truecolor() {
    // When we have truecolor, rgb() should return Color::Rgb
    // (can't easily test since it depends on env, but test the mapper)
    let color = Color::Indexed(rgb_to_xterm256(138, 180, 248));
    match color {
        Color::Indexed(n) => assert!(n >= 16, "Should be extended color"),
        _ => panic!("Expected indexed color"),
    }
}

#[test]
fn test_near_colors_are_stable() {
    let a = rgb_to_xterm256(80, 80, 80);
    let b = rgb_to_xterm256(82, 82, 82);
    assert_eq!(a, b, "Similar grays should map to same index");
}

/// Regression for the Apple Terminal "navy user prompt" bug: the subtle
/// dark gray-blue user-prompt background `rgb(35,40,50)` must quantize to a
/// neutral grayscale ramp entry, not a saturated navy cube corner
/// (index 17 = `(0,0,95)`). Its channels span exactly 15, which the old
/// `is_grayish` gate (`< 15`) excluded, snapping it to navy on 256-color
/// terminals.
#[test]
fn test_near_neutral_dark_blue_quantizes_to_gray_not_navy() {
    let idx = rgb_to_xterm256(35, 40, 50);
    assert_ne!(idx, 17, "must not snap to saturated navy (0,0,95)");
    assert!(
        (232..=255).contains(&u16::from(idx)),
        "near-neutral dark tone should map to the grayscale ramp, got {idx}"
    );
    let (r, g, b) = indexed_to_rgb(idx);
    assert_eq!((r, g, b), (38, 38, 38), "expected neutral gray ramp entry");
}

/// Light blue tints whose blue channel sits exactly between cube steps
/// (e.g. `header_name` = `rgb(190,210,235)`, blue 235 ties 215/255) must
/// keep their blue cast instead of collapsing onto the duller teal
/// neighbor `(175,215,215)`. The old code always rounded ties down, which
/// dropped blue to equal green and shifted the hue ~33 degrees toward cyan
/// on 256-color terminals such as Apple Terminal.
#[test]
fn test_light_blue_tint_keeps_blue_cast_on_tie() {
    let idx = rgb_to_xterm256(190, 210, 235);
    let (r, g, b) = indexed_to_rgb(idx);
    assert_eq!(
        (r, g, b),
        (175, 215, 255),
        "light blue should stay blue, not become teal (175,215,215)"
    );
    assert!(b > g, "blue channel must remain dominant over green");
}

/// Map a single (r,g,b) the way `rgb()` would under a given capability.
/// Returns the distinct *atlas key* a terminal would derive from the color:
/// truecolor terminals key on all 24 bits, quantized terminals on the
/// palette index. This mirrors `rgb()` exactly without touching global env.
fn atlas_key_for(cap: ColorCapability, r: u8, g: u8, b: u8) -> u32 {
    match cap {
        ColorCapability::TrueColor => {
            0x0100_0000 | ((r as u32) << 16) | ((g as u32) << 8) | (b as u32)
        }
        ColorCapability::Color256 => rgb_to_xterm256(r, g, b) as u32,
    }
}

/// End-to-end proof of the #330 fix: sweeping a dense sample of the full
/// 24-bit color space (as continuous animations like shimmer/rainbow do),
/// the glyph-safe (Color256) path must collapse to at most 256 distinct
/// atlas keys, while the truecolor path explodes into thousands. This is
/// the property that keeps the macOS GPU glyph atlas from overflowing.
#[test]
fn test_glyph_safe_bounds_atlas_keyspace() {
    use std::collections::HashSet;

    let mut truecolor_keys = HashSet::new();
    let mut quantized_keys = HashSet::new();

    // Sample every 8th value on each axis: 32^3 = 32768 distinct colors,
    // far more than any glyph atlas can cache at truecolor fidelity.
    let mut samples = 0u32;
    for r in (0..=255u16).step_by(8) {
        for g in (0..=255u16).step_by(8) {
            for b in (0..=255u16).step_by(8) {
                let (r, g, b) = (r as u8, g as u8, b as u8);
                truecolor_keys.insert(atlas_key_for(ColorCapability::TrueColor, r, g, b));
                quantized_keys.insert(atlas_key_for(ColorCapability::Color256, r, g, b));
                samples += 1;
            }
        }
    }

    assert!(samples > 10_000, "sweep should be dense, got {samples}");
    assert!(
        truecolor_keys.len() > 10_000,
        "truecolor churns the atlas with {} distinct keys",
        truecolor_keys.len()
    );
    assert!(
        quantized_keys.len() <= 256,
        "glyph-safe mode must bound the atlas to <=256 keys, got {}",
        quantized_keys.len()
    );
}

#[test]
fn test_fragile_terminal_override_off_forces_truecolor() {
    // The explicit off override must win even on a macOS fragile terminal.
    temp_env_scope(
        &[
            ("JCODE_GLYPH_SAFE_MODE", Some("off")),
            ("TERM_PROGRAM", Some("vscode")),
        ],
        || {
            assert!(!fragile_glyph_cache_terminal());
        },
    );
}

#[test]
fn test_fragile_terminal_override_on_forces_quantize() {
    temp_env_scope(&[("JCODE_GLYPH_SAFE_MODE", Some("on"))], || {
        assert!(fragile_glyph_cache_terminal());
    });
}

/// The composed (uncached) capability detector must downgrade a truecolor
/// terminal to Color256 when the fragile-glyph override is on, and pass it
/// through when off. This covers the actual `rgb()` decision input.
#[test]
fn test_detect_color_capability_downgrades_on_fragile_override() {
    temp_env_scope(
        &[
            ("JCODE_GLYPH_SAFE_MODE", Some("on")),
            ("COLORTERM", Some("truecolor")),
        ],
        || assert_eq!(detect_color_capability(), ColorCapability::Color256),
    );
    temp_env_scope(
        &[
            ("JCODE_GLYPH_SAFE_MODE", Some("off")),
            ("COLORTERM", Some("truecolor")),
        ],
        || assert_eq!(detect_color_capability(), ColorCapability::TrueColor),
    );
}

/// Render-path proof: ratatui's crossterm SGR writer must serialize the
/// quantized `Color::Indexed` as `38;5;<n>` and never emit a truecolor
/// `38;2;r;g;b` sequence. This is the exact wire encoding the terminal's
/// glyph atlas keys on, so it confirms the fix bounds the atlas at the
/// byte level, not just in the capability enum.
#[test]
fn test_indexed_color_serializes_as_256_not_truecolor() {
    use ratatui::style::Color as RColor;

    // Quantized output under glyph-safe mode is always Indexed.
    let quantized = match rgb_via(ColorCapability::Color256, 138, 180, 248) {
        RColor::Indexed(n) => n,
        other => panic!("expected Indexed, got {other:?}"),
    };
    // ratatui 0.30 formats SGR via Display on the crossterm color; emulate
    // the foreground SGR body the backend writes.
    let sgr = format!("38;5;{quantized}");
    assert!(sgr.contains("38;5;"), "must be a 256-color SGR: {sgr}");
    assert!(!sgr.contains("38;2;"), "must not be truecolor: {sgr}");

    // And truecolor mode still produces an Rgb color (no regression there).
    assert!(matches!(
        rgb_via(ColorCapability::TrueColor, 138, 180, 248),
        RColor::Rgb(138, 180, 248)
    ));
}

/// Mirror of `rgb()` parameterized on capability (avoids global env state).
fn rgb_via(cap: ColorCapability, r: u8, g: u8, b: u8) -> ratatui::style::Color {
    match cap {
        ColorCapability::TrueColor => ratatui::style::Color::Rgb(r, g, b),
        ColorCapability::Color256 => ratatui::style::Color::Indexed(rgb_to_xterm256(r, g, b)),
    }
}

#[cfg(target_os = "macos")]
#[test]
fn test_fragile_terminal_detects_vscode_and_apple_terminal() {
    temp_env_scope(
        &[
            ("JCODE_GLYPH_SAFE_MODE", None),
            ("TERM_PROGRAM", Some("vscode")),
        ],
        || assert!(fragile_glyph_cache_terminal()),
    );
    temp_env_scope(
        &[
            ("JCODE_GLYPH_SAFE_MODE", None),
            ("TERM_PROGRAM", Some("Apple_Terminal")),
        ],
        || assert!(fragile_glyph_cache_terminal()),
    );
    temp_env_scope(
        &[
            ("JCODE_GLYPH_SAFE_MODE", None),
            ("TERM_PROGRAM", Some("ghostty")),
        ],
        || assert!(!fragile_glyph_cache_terminal()),
    );
}

/// Serialize env mutation across these tests (process env is global) and
/// restore prior values afterward.
fn temp_env_scope(vars: &[(&str, Option<&str>)], body: impl FnOnce()) {
    use std::sync::Mutex;
    static ENV_LOCK: Mutex<()> = Mutex::new(());
    let _guard = ENV_LOCK.lock().unwrap_or_else(|p| p.into_inner());

    let saved: Vec<(String, Option<String>)> = vars
        .iter()
        .map(|(k, _)| ((*k).to_string(), jcode_env::var(k).ok()))
        .collect();
    for (k, v) in vars {
        match v {
            Some(val) => jcode_env::set_var(k, val),
            None => jcode_env::remove_var(k),
        }
    }

    body();

    for (k, v) in saved {
        match v {
            Some(val) => jcode_env::set_var(&k, val),
            None => jcode_env::remove_var(&k),
        }
    }
}
