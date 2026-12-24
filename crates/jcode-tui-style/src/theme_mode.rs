// Purpose: Adapt native colors and buffers to the selected display theme with palette overrides and contrast correction.
// Invariants: Resolve overrides before light-mode repair and treat the logical background as visible ink in reversed cells.
// Outbound module/file tree:
// crates/jcode-tui-style/src/theme_mode.rs
// ├── crates/jcode-tui-style/src/color.rs
// ├── crates/jcode-tui-style/src/palette.rs
// ├── crates/jcode-tui-style/src/theme_mode/tests.rs
// └── external: ratatui [runtime]
// Inbound consuming file tree:
// crates/jcode-tui-style/src/theme_mode.rs
// ├── crates/jcode-tui-style/src/harmony.rs
// ├── crates/jcode-tui-style/src/lib.rs
// ├── crates/jcode-tui-style/src/palette/buffer_tests.rs
// ├── crates/jcode-tui-style/src/palette/light_theme_interaction.rs
// ├── crates/jcode-tui-style/src/theme_mode/tests.rs
// ├── crates/jcode-tui/src/tui/app/replay.rs
// ├── crates/jcode-tui/src/tui/app/run_shell/repaint.rs
// ├── crates/jcode-tui/src/tui/session_picker/standalone.rs
// ├── crates/jcode-tui/src/tui/ui_animations.rs
// └── crates/jcode-tui/src/tui/ui_tests/rendering.rs
//! Light/dark terminal theme support.
//!
//! jcode's palette (`theme.rs` and the many ad hoc `rgb(...)` call sites) is
//! designed for dark terminal backgrounds. Rather than maintaining a second
//! hand-tuned palette for light terminals, we adapt colors at the single choke
//! point every style ultimately flows through: the rendered frame buffer.
//!
//! When the theme mode is [`ThemeMode::Light`], [`adapt_buffer_for_theme`]
//! rewrites each cell's colors with a hue-preserving luminance flip, then
//! darkens washed-out text to meet a 7:1 contrast target against its surface.
//! Dark panel backgrounds remain light tints. `Color::Reset` is left alone so
//! the terminal's own (light) default background shows through, exactly like
//! it does on dark themes today.
//!
//! The mode is initialized by the TUI's terminal-background detection and
//! refreshed during auto-theme sessions (OSC 11 / `JCODE_THEME` / config). It
//! defaults to dark, which keeps every existing code path byte-identical.

use ratatui::buffer::Buffer;
use ratatui::style::{Color, Modifier};
use std::sync::atomic::{AtomicU8, Ordering};

/// Whether the terminal background is dark or light.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ThemeMode {
    /// Dark background, light text (jcode's native palette).
    #[default]
    Dark,
    /// Light background, dark text. Colors are adapted at render time.
    Light,
}

static THEME_MODE: AtomicU8 = AtomicU8::new(0);

/// Set the global theme mode at startup and when the terminal background
/// changes during an auto-theme session (or the user overrides it).
pub fn set_theme_mode(mode: ThemeMode) {
    THEME_MODE.store(
        match mode {
            ThemeMode::Dark => 0,
            ThemeMode::Light => 1,
        },
        Ordering::Relaxed,
    );
}

/// Current global theme mode. Defaults to [`ThemeMode::Dark`].
pub fn theme_mode() -> ThemeMode {
    match THEME_MODE.load(Ordering::Relaxed) {
        1 => ThemeMode::Light,
        _ => ThemeMode::Dark,
    }
}

pub fn is_light_theme() -> bool {
    theme_mode() == ThemeMode::Light
}

/// Adapt a single color for the current theme mode. Identity in dark mode.
///
/// In light mode this flips the color's perceived lightness while preserving
/// hue and saturation, so "light blue on dark" becomes "dark blue on light".
/// `Color::Reset` is preserved (the terminal supplies correct defaults).
pub fn adapt_color_for_theme(color: Color) -> Color {
    if !is_light_theme() {
        return color;
    }
    adapt_color_for_light(color)
}

fn adapt_color_for_light(color: Color) -> Color {
    let Some((r, g, b)) = color_rgb(color) else {
        return color;
    };
    flip_luminance(r, g, b)
}

fn color_rgb(color: Color) -> Option<(u8, u8, u8)> {
    Some(match color {
        Color::Reset => return None,
        Color::Rgb(r, g, b) => (r, g, b),
        Color::Indexed(n) => crate::color::indexed_to_rgb(n),
        named => {
            let idx = match named {
                Color::Black => 0,
                Color::Red => 1,
                Color::Green => 2,
                Color::Yellow => 3,
                Color::Blue => 4,
                Color::Magenta => 5,
                Color::Cyan => 6,
                Color::Gray => 7,
                Color::DarkGray => 8,
                Color::LightRed => 9,
                Color::LightGreen => 10,
                Color::LightYellow => 11,
                Color::LightBlue => 12,
                Color::LightMagenta => 13,
                Color::LightCyan => 14,
                Color::White => 15,
                _ => return None,
            };
            crate::color::indexed_to_rgb(idx)
        }
    })
}

// Use a conservative light surface for terminal-default backgrounds. This
// covers off-white themes and recessed/inactive panes, not just pure white.
const LIGHT_SURFACE: (u8, u8, u8) = (224, 224, 224);
// Enhanced contrast keeps small terminal glyphs and muted labels clearly legible.
const TARGET_TEXT_CONTRAST: f32 = 7.0;

fn relative_luminance((r, g, b): (u8, u8, u8)) -> f32 {
    let linear = |channel: u8| {
        let value = channel as f32 / 255.;
        if value <= 0.04045 {
            value / 12.92
        } else {
            ((value + 0.055) / 1.055).powf(2.4)
        }
    };
    0.2126 * linear(r) + 0.7152 * linear(g) + 0.0722 * linear(b)
}

fn contrast(a: (u8, u8, u8), b: (u8, u8, u8)) -> f32 {
    let a = relative_luminance(a);
    let b = relative_luminance(b);
    (a.max(b) + 0.05) / (a.min(b) + 0.05)
}

/// Repair an already light-adapted foreground. Backgrounds must not take this
/// path: the same gray can be unreadable text but a perfectly good panel tint.
/// Check the quantized output too, so 256-color terminals keep the guarantee.
pub(crate) fn readable_light_foreground(color: Color, background: Color) -> Color {
    let Some(rgb) = color_rgb(color) else {
        return color;
    };
    let surface = color_rgb(background).unwrap_or(LIGHT_SURFACE);
    if contrast(rgb, surface) >= TARGET_TEXT_CONTRAST {
        return color;
    }
    let (h, s, l) = rgb_to_hsl(rgb.0, rgb.1, rgb.2);
    let endpoint = if contrast((0, 0, 0), surface) >= contrast((255, 255, 255), surface) {
        0.
    } else {
        1.
    };
    let mut failing = l;
    let mut passing = endpoint;
    let mut result = crate::color::rgb(
        (endpoint * 255.) as u8,
        (endpoint * 255.) as u8,
        (endpoint * 255.) as u8,
    );
    for _ in 0..12 {
        let candidate = (failing + passing) / 2.;
        let (r, g, b) = hsl_to_rgb(h, s, candidate);
        let quantized = crate::color::rgb(r, g, b);
        if contrast(color_rgb(quantized).unwrap(), surface) >= TARGET_TEXT_CONTRAST {
            passing = candidate;
            result = quantized;
        } else {
            failing = candidate;
        }
    }
    result
}

/// Foreground counterpart to the generic color flip, for partial repaint paths.
pub fn adapt_foreground_for_theme(color: Color, background: Color) -> Color {
    if is_light_theme() {
        readable_light_foreground(adapt_color_for_light(color), background)
    } else {
        color
    }
}

/// Hue/saturation-preserving lightness inversion, quantized through the
/// capability-aware `rgb()` so 256-color terminals stay palette-bounded.
fn flip_luminance(r: u8, g: u8, b: u8) -> Color {
    let (h, s, l) = rgb_to_hsl(r, g, b);
    let (r2, g2, b2) = hsl_to_rgb(h, s, 1.0 - l);
    crate::color::rgb(r2, g2, b2)
}

fn rgb_to_hsl(r: u8, g: u8, b: u8) -> (f32, f32, f32) {
    let r = r as f32 / 255.0;
    let g = g as f32 / 255.0;
    let b = b as f32 / 255.0;
    let max = r.max(g).max(b);
    let min = r.min(g).min(b);
    let l = (max + min) / 2.0;
    if (max - min).abs() < f32::EPSILON {
        return (0.0, 0.0, l);
    }
    let d = max - min;
    let s = if l > 0.5 {
        d / (2.0 - max - min)
    } else {
        d / (max + min)
    };
    let h = if (max - r).abs() < f32::EPSILON {
        ((g - b) / d).rem_euclid(6.0)
    } else if (max - g).abs() < f32::EPSILON {
        (b - r) / d + 2.0
    } else {
        (r - g) / d + 4.0
    } * 60.0;
    (h, s, l)
}

fn hsl_to_rgb(h: f32, s: f32, l: f32) -> (u8, u8, u8) {
    let l = l.clamp(0.0, 1.0);
    if s <= 0.0 {
        let v = (l * 255.0).round() as u8;
        return (v, v, v);
    }
    let c = (1.0 - (2.0 * l - 1.0).abs()) * s;
    let hp = (h.rem_euclid(360.0)) / 60.0;
    let x = c * (1.0 - (hp % 2.0 - 1.0).abs());
    let (r1, g1, b1) = match hp as u32 {
        0 => (c, x, 0.0),
        1 => (x, c, 0.0),
        2 => (0.0, c, x),
        3 => (0.0, x, c),
        4 => (x, 0.0, c),
        _ => (c, 0.0, x),
    };
    let m = l - c / 2.0;
    let to_u8 = |v: f32| ((v + m).clamp(0.0, 1.0) * 255.0).round() as u8;
    (to_u8(r1), to_u8(g1), to_u8(b1))
}

/// Adapt a fully rendered frame buffer for the current theme mode.
///
/// No-op in dark mode. In light mode, flips each cell's colors and repairs
/// visible foreground/underline contrast without changing its adapted surface.
/// This is called once per frame after the UI has been drawn, so every widget
/// (transcript, markdown, pickers, overlays) is covered without needing
/// per-call-site changes.
pub fn adapt_buffer_for_theme(buf: &mut Buffer) {
    adapt_buffer(buf, theme_mode());
}

/// Final display pipeline. Attribute user overrides on the original colors,
/// before contrast repair can make distinct muted grays converge to one ink.
pub fn adapt_buffer_for_display(buf: &mut Buffer) {
    let palette = crate::palette::configured_palette();
    adapt_buffer_impl(buf, theme_mode(), palette.as_ref());
}

/// The same ordering for a foreground patched outside a full-frame redraw.
pub fn adapt_foreground_for_display(color: Color, background: Color) -> Color {
    if let Some(palette) = crate::palette::configured_palette()
        && let Some(chosen) = crate::palette::configured_native_color(&palette, color)
    {
        return chosen;
    }
    adapt_foreground_for_theme(color, background)
}

/// Explicit-mode variant of [`adapt_buffer_for_theme`]. Useful for tests and
/// callers that already resolved the mode.
pub fn adapt_buffer(buf: &mut Buffer, mode: ThemeMode) {
    adapt_buffer_impl(buf, mode, None);
}

fn adapt_buffer_impl(buf: &mut Buffer, mode: ThemeMode, palette: Option<&crate::palette::Palette>) {
    if mode != ThemeMode::Light && palette.is_none() {
        return;
    }
    // Frames contain few distinct colors; memoize the flip per unique color.
    let mut cache = std::collections::HashMap::new();
    let mut adapt = |c: Color| -> (Color, bool) {
        if c == Color::Reset {
            return (c, false);
        }
        *cache.entry(c).or_insert_with(|| {
            if let Some(chosen) =
                palette.and_then(|palette| crate::palette::configured_native_color(palette, c))
            {
                (chosen, true)
            } else {
                (
                    if mode == ThemeMode::Light {
                        adapt_color_for_light(c)
                    } else {
                        c
                    },
                    false,
                )
            }
        })
    };
    let mut foreground_cache = std::collections::HashMap::new();
    let mut readable = |color, background| {
        *foreground_cache
            .entry((color, background))
            .or_insert_with(|| readable_light_foreground(color, background))
    };
    for cell in buf.content.iter_mut() {
        let (fg, fg_override) = adapt(cell.fg);
        let (bg, bg_override) = adapt(cell.bg);
        let (underline, underline_override) = adapt(cell.underline_color);
        cell.fg = fg;
        cell.bg = bg;
        cell.underline_color = underline;
        if mode != ThemeMode::Light {
            continue;
        }
        if cell.modifier.contains(Modifier::REVERSED) {
            // With reverse video, the logical background is the visible ink.
            let surface = if cell.fg == Color::Reset {
                Color::Rgb(32, 32, 32)
            } else {
                cell.fg
            };
            if !bg_override {
                cell.bg = readable(cell.bg, surface);
            }
            if !underline_override {
                cell.underline_color = readable(cell.underline_color, surface);
            }
        } else {
            if !fg_override {
                cell.fg = readable(cell.fg, cell.bg);
            }
            if !underline_override {
                cell.underline_color = readable(cell.underline_color, cell.bg);
            }
        }
    }
}

#[cfg(test)]
mod tests;
