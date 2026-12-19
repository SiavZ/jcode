// Purpose: Exercise the role mapping for named terminal colors and the reset sentinel.
// Invariants: Each configurable named color must respond to its override while Reset stays unchanged.
// Outbound module/file tree:
// crates/jcode-tui-style/src/palette/named_colors.rs
// ├── crates/jcode-tui-style/src/palette.rs
// └── external: ratatui [test]
use super::*;

/// Every ratatui named color the TUI actually uses must map to a role,
/// except `Reset`.
///
/// Named colors carry no RGB for literal matching to work with, so an
/// unmapped one is a color the user simply cannot change. `Color::Black`
/// was exactly that until this test existed.
#[test]
fn every_named_color_used_by_the_tui_is_configurable() {
    let used = [
        Color::White,
        Color::Black,
        Color::Gray,
        Color::DarkGray,
        Color::Red,
        Color::Green,
        Color::Yellow,
        Color::Blue,
        Color::Magenta,
        Color::Cyan,
        Color::LightRed,
        Color::LightGreen,
        Color::LightYellow,
        Color::LightBlue,
        Color::LightMagenta,
        Color::LightCyan,
    ];

    // Override every role so the only reason a color stays put is that it
    // has no mapping at all.
    let mut palette = Palette::default();
    for role in ALL_ROLES.iter().copied() {
        let (r, g, b) = role.default_rgb();
        palette.set(role, (r.wrapping_add(40), g, b));
    }

    for color in used {
        assert_ne!(
            remap_named_with(&palette, color),
            color,
            "{color:?} is used by the TUI but maps to no role, so a user cannot change it"
        );
    }
}

/// `Reset` must survive: it is how the terminal's own background shows
/// through, on both light and dark themes.
#[test]
fn reset_is_never_substituted() {
    let mut palette = Palette::default();
    for role in ALL_ROLES.iter().copied() {
        palette.set(role, (1, 2, 3));
    }
    assert_eq!(remap_named_with(&palette, Color::Reset), Color::Reset);
}
