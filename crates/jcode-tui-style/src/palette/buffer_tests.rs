// Purpose: Verify default frame identity, configured role substitution and idempotence in dark mode.
// Invariants: Hold the shared style lock across palette changes and restore the active palette after each fixture.
// Outbound module/file tree:
// crates/jcode-tui-style/src/palette/buffer_tests.rs
// ├── crates/jcode-tui-style/src/color.rs
// ├── crates/jcode-tui-style/src/lib.rs
// ├── crates/jcode-tui-style/src/palette.rs
// ├── crates/jcode-tui-style/src/theme_mode.rs
// └── external: ratatui [test]
use super::*;
use crate::theme_mode::{ThemeMode, adapt_buffer_for_display};
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;

// The active palette and theme mode are process-global; the crate-level
// lock serializes every test that touches them.
use crate::STYLE_TEST_LOCK as TEST_LOCK;

/// Install `palette` for the duration of `body`, always restoring the
/// default so a failure cannot leak state into another test.
fn with_palette(palette: Palette, body: impl FnOnce()) {
    struct Restore;
    impl Drop for Restore {
        fn drop(&mut self) {
            set_palette(Palette::default());
        }
    }
    let _lock = TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let _restore = Restore;
    // The assertions compare exact truecolor output; never depend on the runner's COLORTERM.
    crate::color::pin_truecolor_for_tests();
    set_palette(palette);
    body();
}

fn buffer_with(colors: &[Color]) -> Buffer {
    let mut buf = Buffer::empty(Rect::new(0, 0, colors.len() as u16, 1));
    for (cell, color) in buf.content.iter_mut().zip(colors) {
        cell.fg = *color;
    }
    buf
}

// The default palette must render byte-identically to the historical
// hard-coded look. This is the regression that would silently recolor
// every existing user's terminal.
#[test]
fn default_palette_leaves_the_frame_untouched() {
    with_palette(Palette::default(), || {
        crate::theme_mode::set_theme_mode(ThemeMode::Dark);
        let original = buffer_with(&[
            Color::Rgb(255, 200, 100),
            Color::White,
            Color::Indexed(42),
            Color::Reset,
        ]);
        let mut adapted = original.clone();
        adapt_buffer_for_display(&mut adapted);
        assert_eq!(adapted, original);
    });
}

#[test]
fn configured_role_recolors_role_cells_and_named_colors_only() {
    let mut palette = Palette::default();
    palette.set(Role::Error, (10, 80, 240));
    with_palette(palette, || {
        crate::theme_mode::set_theme_mode(ThemeMode::Dark);
        let mut buf = buffer_with(&[
            role_color(Role::Error), // the role's own output
            Color::Red,              // the named stand-in for error
            Color::Rgb(40, 200, 90), // unrelated green, no role
            Color::Reset,
        ]);
        adapt_buffer_for_display(&mut buf);

        assert_eq!(buf.content[0].fg, crate::color::rgb(10, 80, 240));
        assert_eq!(buf.content[1].fg, crate::color::rgb(10, 80, 240));
        assert_eq!(
            buf.content[2].fg,
            crate::color::rgb(40, 200, 90),
            "an untagged literal must not follow any role"
        );
        assert_eq!(buf.content[3].fg, Color::Reset, "Reset must be preserved");
    });
}

// Applying the pass twice must be a no-op beyond the first, otherwise a
// double-render path would compound shifts.
#[test]
fn palette_substitution_is_idempotent() {
    let mut palette = Palette::default();
    palette.set(Role::Warning, (90, 220, 130));
    with_palette(palette, || {
        crate::theme_mode::set_theme_mode(ThemeMode::Dark);
        let mut once = buffer_with(&[role_color(Role::Warning)]);
        adapt_buffer_for_display(&mut once);
        let mut twice = once.clone();
        adapt_buffer_for_display(&mut twice);
        assert_eq!(
            once, twice,
            "a second palette pass must not shift colors again"
        );
    });
}
