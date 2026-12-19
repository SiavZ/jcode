// Purpose: Check luminance flips and foreground contrast on default, tinted and reversed surfaces.
// Invariants: Serialize theme changes, restore dark mode and verify explicit low-contrast overrides survive both modes.
// Outbound module/file tree:
// crates/jcode-tui-style/src/theme_mode/tests.rs
// ├── crates/jcode-tui-style/src/color.rs
// ├── crates/jcode-tui-style/src/lib.rs
// ├── crates/jcode-tui-style/src/palette.rs
// ├── crates/jcode-tui-style/src/palette_literals.rs
// ├── crates/jcode-tui-style/src/theme_mode.rs
// └── external: ratatui [test]
use super::*;
use ratatui::layout::Rect;

struct ThemeGuard;
impl Drop for ThemeGuard {
    fn drop(&mut self) {
        set_theme_mode(ThemeMode::Dark);
    }
}

// The theme mode and palette are process-global; the crate-level lock
// serializes every test that touches them.
use crate::STYLE_TEST_LOCK as TEST_LOCK;

fn with_light_theme(f: impl FnOnce()) {
    let _lock = TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let _guard = ThemeGuard;
    set_theme_mode(ThemeMode::Light);
    f();
}

fn as_rgb(c: Color) -> (u8, u8, u8) {
    match c {
        Color::Rgb(r, g, b) => (r, g, b),
        Color::Indexed(n) => crate::color::indexed_to_rgb(n),
        other => panic!("expected concrete color, got {other:?}"),
    }
}

fn luminance(c: Color) -> f32 {
    let (r, g, b) = as_rgb(c);
    let (_, _, l) = rgb_to_hsl(r, g, b);
    l
}

#[test]
fn dark_mode_is_identity() {
    let _lock = TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    set_theme_mode(ThemeMode::Dark);
    let c = Color::Rgb(138, 180, 248);
    assert_eq!(adapt_color_for_theme(c), c);
    assert_eq!(adapt_color_for_theme(Color::White), Color::White);
}

#[test]
fn light_mode_flips_black_and_white() {
    with_light_theme(|| {
        assert_eq!(as_rgb(adapt_color_for_theme(Color::Rgb(0, 0, 0))).0, 255);
        assert_eq!(
            as_rgb(adapt_color_for_theme(Color::Rgb(255, 255, 255))),
            (0, 0, 0)
        );
    });
}

#[test]
fn light_mode_darkens_light_palette_colors_preserving_hue() {
    with_light_theme(|| {
        // user_color: a light blue. Should become a dark blue (blue channel
        // still dominant) that reads on a white background.
        let adapted = adapt_color_for_theme(Color::Rgb(138, 180, 248));
        let (r, g, b) = as_rgb(adapted);
        assert!(
            b > r && b > g,
            "hue should stay blue-dominant, got ({r},{g},{b})"
        );
        assert!(
            luminance(adapted) < 0.45,
            "light blue should become dark on light bg, got ({r},{g},{b})"
        );
    });
}

#[test]
fn light_mode_lightens_dark_backgrounds() {
    with_light_theme(|| {
        // user_bg: a dark navy panel. Should become a light tint.
        let adapted = adapt_color_for_theme(Color::Rgb(35, 40, 50));
        assert!(luminance(adapted) > 0.7, "dark bg should become light");
    });
}

#[test]
fn light_mode_preserves_reset() {
    with_light_theme(|| {
        assert_eq!(adapt_color_for_theme(Color::Reset), Color::Reset);
    });
}

#[test]
fn light_mode_maps_named_colors() {
    with_light_theme(|| {
        assert_eq!(as_rgb(adapt_color_for_theme(Color::White)), (0, 0, 0));
        assert_eq!(as_rgb(adapt_color_for_theme(Color::Black)), (255, 255, 255));
    });
}

#[test]
fn adapt_buffer_rewrites_cells_only_in_light_mode() {
    let area = Rect::new(0, 0, 4, 1);
    let mut buf = Buffer::empty(area);
    for cell in buf.content.iter_mut() {
        cell.fg = Color::Rgb(245, 245, 255);
        cell.bg = Color::Rgb(35, 40, 50);
    }

    {
        let _lock = TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        set_theme_mode(ThemeMode::Dark);
        let mut dark_buf = buf.clone();
        adapt_buffer_for_theme(&mut dark_buf);
        assert_eq!(dark_buf.content[0].fg, Color::Rgb(245, 245, 255));
    }

    with_light_theme(|| {
        let mut light_buf = buf.clone();
        adapt_buffer_for_theme(&mut light_buf);
        let fg = light_buf.content[0].fg;
        let bg = light_buf.content[0].bg;
        assert!(luminance(fg) < 0.3, "near-white text should become dark");
        assert!(luminance(bg) > 0.7, "dark panel bg should become light");
    });
}

#[test]
fn muted_text_is_readable_on_off_white_without_darkening_the_surface() {
    let mut buf = Buffer::empty(Rect::new(0, 0, 2, 1));
    for cell in &mut buf.content {
        cell.fg = Color::Rgb(80, 80, 80);
        cell.underline_color = Color::Rgb(80, 80, 80);
    }
    buf.content[1].bg = Color::Rgb(35, 40, 50);
    adapt_buffer(&mut buf, ThemeMode::Light);
    assert_eq!(buf.content[0].bg, Color::Reset);
    assert_eq!(
        buf.content[1].bg,
        adapt_color_for_light(Color::Rgb(35, 40, 50))
    );
    for cell in &buf.content {
        let surface = color_rgb(cell.bg).unwrap_or(LIGHT_SURFACE);
        assert!(contrast(as_rgb(cell.fg), surface) >= TARGET_TEXT_CONTRAST);
        assert!(contrast(as_rgb(cell.underline_color), surface) >= TARGET_TEXT_CONTRAST);
        assert!(
            as_rgb(cell.fg).0 < 80,
            "muted labels must remain dark, not merely pass minimum contrast"
        );
    }
    assert!(
        contrast((175, 175, 175), LIGHT_SURFACE) < 2.0,
        "pin the original failure"
    );
}

#[test]
fn stronger_light_contrast_rejects_the_previous_muted_ink() {
    assert!(contrast((99, 99, 99), LIGHT_SURFACE) < TARGET_TEXT_CONTRAST);
    let ink = readable_light_foreground(Color::Rgb(99, 99, 99), Color::Reset);
    assert!(contrast(as_rgb(ink), LIGHT_SURFACE) >= TARGET_TEXT_CONTRAST);
    assert!(as_rgb(ink).0 <= 71);
}

#[test]
fn intermediate_surfaces_use_the_best_possible_contrast() {
    // Neither black nor white can reach 7:1 on a midtone surface.
    let surface = Color::Rgb(128, 128, 128);
    let ink = readable_light_foreground(surface, surface);
    assert_eq!(as_rgb(ink), (0, 0, 0));
}

#[test]
fn every_tui_literal_has_readable_light_text_on_default_and_tinted_panels() {
    let literals: &[(u8, u8, u8)] = &include!("../palette_literals.rs");
    for background in [
        Color::Reset,
        Color::Black,
        Color::Rgb(35, 40, 50),
        Color::Rgb(50, 50, 70),
        Color::Rgb(220, 220, 220),
    ] {
        let mut buf = Buffer::empty(Rect::new(0, 0, literals.len() as u16, 1));
        for (cell, &(r, g, b)) in buf.content.iter_mut().zip(literals) {
            cell.fg = Color::Rgb(r, g, b);
            cell.bg = background;
        }
        let mut dark = buf.clone();
        adapt_buffer(&mut dark, ThemeMode::Dark);
        assert_eq!(dark, buf, "dark palette must stay byte-identical");
        adapt_buffer(&mut buf, ThemeMode::Light);
        for (cell, original) in buf.content.iter().zip(literals) {
            let surface = color_rgb(cell.bg).unwrap_or(LIGHT_SURFACE);
            assert!(
                contrast(as_rgb(cell.fg), surface) >= TARGET_TEXT_CONTRAST,
                "{original:?} on {background:?} became {:?} on {:?}",
                cell.fg,
                cell.bg
            );
        }
    }
}

#[test]
fn named_indexed_and_reverse_video_text_keep_contrast() {
    for color in [
        Color::DarkGray,
        Color::Yellow,
        Color::Green,
        Color::Indexed(244),
        Color::Indexed(250),
    ] {
        for reversed in [false, true] {
            let mut buf = Buffer::empty(Rect::new(0, 0, 1, 1));
            let cell = &mut buf.content[0];
            cell.fg = color;
            cell.bg = Color::Black;
            if reversed {
                cell.modifier.insert(Modifier::REVERSED);
            }
            adapt_buffer(&mut buf, ThemeMode::Light);
            let cell = &buf.content[0];
            let surface = as_rgb(if reversed { cell.fg } else { cell.bg });
            let attainable = contrast((0, 0, 0), surface)
                .max(contrast((255, 255, 255), surface))
                .min(TARGET_TEXT_CONTRAST);
            assert!(contrast(as_rgb(cell.fg), as_rgb(cell.bg)) >= attainable);
        }
    }
}

#[test]
fn configured_panel_surface_drives_unconfigured_text_contrast() {
    let mut palette = crate::palette::Palette::default();
    palette.set(crate::palette::Role::UserBg, (32, 32, 32));
    let mut buf = Buffer::empty(Rect::new(0, 0, 1, 1));
    buf.content[0].fg = Color::Rgb(245, 245, 245);
    buf.content[0].bg = Color::Rgb(35, 40, 50);
    adapt_buffer_impl(&mut buf, ThemeMode::Light, Some(&palette));
    assert_eq!(buf.content[0].bg, crate::color::rgb(32, 32, 32));
    assert!(contrast(as_rgb(buf.content[0].fg), as_rgb(buf.content[0].bg)) >= TARGET_TEXT_CONTRAST);
}

#[test]
fn explicit_low_contrast_choices_remain_exact_in_both_theme_modes() {
    let mut palette = crate::palette::Palette::default();
    palette.set(crate::palette::Role::Dim, (210, 210, 210));
    palette.set(crate::palette::Role::UserBg, (220, 220, 220));
    for mode in [ThemeMode::Light, ThemeMode::Dark] {
        let mut buf = Buffer::empty(Rect::new(0, 0, 1, 1));
        buf.content[0].fg = Color::Rgb(80, 80, 80);
        buf.content[0].bg = Color::Rgb(35, 40, 50);
        adapt_buffer_impl(&mut buf, mode, Some(&palette));
        assert_eq!(buf.content[0].fg, crate::color::rgb(210, 210, 210));
        assert_eq!(buf.content[0].bg, crate::color::rgb(220, 220, 220));
    }
}

#[test]
fn hsl_round_trips_reasonably() {
    for (r, g, b) in [
        (0, 0, 0),
        (255, 255, 255),
        (138, 180, 248),
        (129, 199, 132),
        (255, 80, 80),
        (80, 80, 80),
    ] {
        let (h, s, l) = rgb_to_hsl(r, g, b);
        let (r2, g2, b2) = hsl_to_rgb(h, s, l);
        assert!(
            (r as i16 - r2 as i16).abs() <= 2
                && (g as i16 - g2 as i16).abs() <= 2
                && (b as i16 - b2 as i16).abs() <= 2,
            "round trip drifted: ({r},{g},{b}) -> ({r2},{g2},{b2})"
        );
    }
}
