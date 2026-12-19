// Purpose: Parse an OSC 11 background color report body into a light or dark theme mode.
// Invariants: Accept only rgb or rgba bodies with one to four hex digits per channel; anything else yields no mode.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/terminal_events/report.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-tui-style/src/lib.rs
// └── external: terminal_colorsaurus [runtime]
use jcode_tui_style::ThemeMode;

pub(super) fn parse_background_report(body: &str) -> Option<ThemeMode> {
    let (rgb, count) = if let Some(rgb) = body.strip_prefix("11;rgb:") {
        (rgb, 3)
    } else {
        (body.strip_prefix("11;rgba:")?, 4)
    };
    let components: Vec<_> = rgb.split('/').collect();
    if components.len() != count {
        return None;
    }
    let mut channels = Vec::with_capacity(count);
    for component in components {
        if !(1..=4).contains(&component.len()) || !component.bytes().all(|b| b.is_ascii_hexdigit())
        {
            return None;
        }
        let value = match u32::from_str_radix(component, 16) {
            Ok(value) => value,
            Err(error) => {
                crate::logging::debug(&format!("Invalid terminal color component: {error}"));
                return None;
            }
        };
        let max = (1u32 << (component.len() * 4)) - 1;
        channels.push((value * u32::from(u16::MAX) / max) as u16);
    }
    let background = terminal_colorsaurus::Color::rgb(channels[0], channels[1], channels[2]);
    Some(if background.perceived_lightness() > 0.5 {
        ThemeMode::Light
    } else {
        ThemeMode::Dark
    })
}
