// Purpose: Check that explicitly configured colors survive light theme adaptation of a rendered buffer.
// Invariants: Serialize global changes and restore the palette and dark mode on scope exit.
// Outbound module/file tree:
// crates/jcode-tui-style/src/palette/light_theme_interaction.rs
// ├── crates/jcode-tui-style/src/color.rs
// ├── crates/jcode-tui-style/src/lib.rs
// ├── crates/jcode-tui-style/src/palette.rs
// ├── crates/jcode-tui-style/src/theme_mode.rs
// └── external: ratatui [test]
use super::*;
use crate::theme_mode::{ThemeMode, adapt_buffer_for_display};
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;

/// A user on a light terminal who configures a dark, readable color must get
/// that color, not its inverse.
///
/// The light adapter exists because jcode's *built-in* palette is designed
/// for dark backgrounds, so it flips luminance to make that palette work on
/// light terminals. A color the user chose explicitly is already the color
/// they want, so flipping it turns a readable dark red into an unreadable
/// pale one. This is the ordering bug that pipeline is prone to, so pin the
/// behavior.
#[test]
fn configured_colors_survive_the_light_theme_pass() {
    let _lock = crate::STYLE_TEST_LOCK
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    // The assertions compare exact truecolor output; never depend on the runner's COLORTERM.
    crate::color::pin_truecolor_for_tests();
    struct Restore;
    impl Drop for Restore {
        fn drop(&mut self) {
            set_palette(Palette::default());
            crate::theme_mode::set_theme_mode(ThemeMode::Dark);
        }
    }
    let _restore = Restore;
    // The buffer pass reads the global theme mode, so set it to the mode
    // being exercised.
    crate::theme_mode::set_theme_mode(ThemeMode::Light);

    // A dark red: exactly what a user would pick for errors on white.
    let chosen = (171, 60, 58);
    let mut palette = Palette::default();
    palette.set(Role::Error, chosen);
    set_palette(palette);

    let mut buf = Buffer::empty(Rect::new(0, 0, 1, 1));
    buf.content[0].fg = Color::Rgb(255, 100, 100); // the error default
    // The actual display pipeline attributes overrides before contrast repair.
    adapt_buffer_for_display(&mut buf);

    let rendered = match buf.content[0].fg {
        Color::Rgb(r, g, b) => (r, g, b),
        Color::Indexed(index) => crate::color::indexed_to_rgb(index),
        other => panic!("expected a concrete color, got {other:?}"),
    };
    assert_eq!(
        rendered, chosen,
        "the user's configured color must reach the terminal unmodified"
    );

    // These three native grays all need contrast repair. Matching after
    // clamping loses their identities and sends all three to Tool's color.
    let roles = [
        (Role::Tool, (171, 60, 58)),
        (Role::Dim, (20, 80, 100)),
        (Role::Pending, (125, 64, 110)),
    ];
    let mut palette = Palette::default();
    for (role, chosen) in roles {
        palette.set(role, chosen);
    }
    palette.set(Role::UserBg, (232, 235, 238));
    set_palette(palette);
    for background in [Color::Reset, role_color(Role::UserBg)] {
        let mut buf = Buffer::empty(Rect::new(0, 0, 3, 1));
        for (cell, (role, _)) in buf.content.iter_mut().zip(roles) {
            cell.fg = role_color(role);
            cell.bg = background;
        }
        adapt_buffer_for_display(&mut buf);
        for (cell, (_, (r, g, b))) in buf.content.iter().zip(roles) {
            assert_eq!(cell.fg, crate::color::rgb(r, g, b));
            if background != Color::Reset {
                assert_eq!(cell.bg, crate::color::rgb(232, 235, 238));
            }
        }
    }
}
