pub const QUIET_ENV: &str = "JCODE_QUIET";

pub fn set_quiet_enabled(enabled: bool) {
    if enabled {
        crate::env::set_var(QUIET_ENV, "1");
    } else {
        crate::env::remove_var(QUIET_ENV);
    }
}

pub fn quiet_enabled() -> bool {
    jcode_env::var(QUIET_ENV)
        .map(|value| value == "1" || value.eq_ignore_ascii_case("true"))
        .unwrap_or(false)
}

/// Raw mode means the TUI owns the screen, so stray stderr would draw over it.
fn tui_owns_terminal() -> bool {
    crossterm::terminal::is_raw_mode_enabled().unwrap_or(false)
}

pub fn stderr_info(message: impl AsRef<str>) {
    if tui_owns_terminal() {
        crate::logging::info(message.as_ref());
        return;
    }
    if !quiet_enabled() {
        eprintln!("{}", crate::output_style::terminal_text(message.as_ref()));
    }
}

pub fn terminal_title(title: impl AsRef<str>) -> String {
    crate::output_style::terminal_text(title.as_ref()).into_owned()
}

pub fn stderr_blank_line() {
    if !quiet_enabled() && !tui_owns_terminal() {
        eprintln!();
    }
}

/// Print each line centered to the terminal width (CLI update/restart banners).
pub fn print_centered(msg: &str) {
    let msg = crate::output_style::terminal_text(msg);
    let width = crossterm::terminal::size()
        .map(|(w, _)| w as usize)
        .unwrap_or(80);
    for line in msg.lines() {
        println!("{}", centered_line(line, width));
    }
}

fn centered_line(line: &str, width: usize) -> String {
    use ratatui::{style::Style, text::Span};
    use unicode_width::UnicodeWidthStr;

    if width == 0 {
        return String::new();
    }
    let mut output = String::new();
    let mut used = 0;
    let mut cut = 0;
    for (index, part) in line.split('\x1b').enumerate() {
        let text = if index == 0 {
            part
        } else if let Some((style, text)) = part.split_once('m') {
            output.push('\x1b');
            output.push_str(style);
            output.push('m');
            text
        } else {
            part
        };
        for grapheme in Span::raw(text).styled_graphemes(Style::default()) {
            used += grapheme.symbol.width();
            if used > width {
                output.truncate(cut);
                output.push('…');
                if output.contains('\x1b') {
                    output.push_str("\x1b[0m");
                }
                return output;
            }
            output.push_str(grapheme.symbol);
            if used < width {
                cut = output.len();
            }
        }
    }
    format!("{}{}", " ".repeat((width - used) / 2), output)
}

#[test]
fn centered_banners_fit_terminal_cells() {
    assert_eq!(centered_line("a", 0), "");
    assert_eq!(centered_line("更新", 1), "…");
    assert_eq!(centered_line("更新", 3), "更…");
    assert_eq!(centered_line("更新", 4), "更新");
    assert_eq!(centered_line("a\u{301}bc", 2), "a\u{301}…");
    assert_eq!(centered_line("👩‍💻abc", 3), "👩‍💻…");
    let styled = "\x1b[32m更\x1b[0m\x1b[1m新\x1b[0m";
    assert_eq!(centered_line(styled, 6), format!(" {styled}"));
    assert_eq!(centered_line(styled, 3), "\x1b[32m更…\x1b[0m");
}
