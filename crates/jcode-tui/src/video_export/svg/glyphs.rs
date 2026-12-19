// Purpose: Map terminal colors, special text and box drawing glyphs to SVG primitives.
// Invariants: Keep foreground and background reset colors distinct and escape special text before embedding it.
// Outbound module/file tree:
// crates/jcode-tui/src/video_export/svg/glyphs.rs
// ├── external: ratatui [runtime]
// └── external: unicode_width [runtime]
// Inbound consuming file tree:
// crates/jcode-tui/src/video_export/svg/glyphs.rs
// └── crates/jcode-tui/src/video_export/svg.rs
use ratatui::style::Color;
use unicode_width::UnicodeWidthStr;

pub(super) fn color_to_hex(color: Color) -> String {
    match color {
        Color::Reset => "#d4d4d4".into(),
        Color::Black => "#000000".into(),
        Color::Red => "#cd3131".into(),
        Color::Green => "#0dbc79".into(),
        Color::Yellow => "#e5e510".into(),
        Color::Blue => "#2472c8".into(),
        Color::Magenta => "#bc3fbc".into(),
        Color::Cyan => "#11a8cd".into(),
        Color::Gray => "#808080".into(),
        Color::DarkGray => "#666666".into(),
        Color::LightRed => "#f14c4c".into(),
        Color::LightGreen => "#23d18b".into(),
        Color::LightYellow => "#f5f543".into(),
        Color::LightBlue => "#3b8eea".into(),
        Color::LightMagenta => "#d670d6".into(),
        Color::LightCyan => "#29b8db".into(),
        Color::White => "#e5e5e5".into(),
        Color::Rgb(r, g, b) => format!("#{:02x}{:02x}{:02x}", r, g, b),
        Color::Indexed(i) => indexed_color_to_hex(i),
    }
}

pub(super) fn color_to_bg_hex(color: Color) -> String {
    match color {
        Color::Reset => "#000000".into(),
        _ => color_to_hex(color),
    }
}

fn indexed_color_to_hex(idx: u8) -> String {
    match idx {
        0 => "#000000",
        1 => "#cd3131",
        2 => "#0dbc79",
        3 => "#e5e510",
        4 => "#2472c8",
        5 => "#bc3fbc",
        6 => "#11a8cd",
        7 => "#e5e5e5",
        8 => "#666666",
        9 => "#f14c4c",
        10 => "#23d18b",
        11 => "#f5f543",
        12 => "#3b8eea",
        13 => "#d670d6",
        14 => "#29b8db",
        15 => "#ffffff",
        16..=231 => {
            let idx = idx - 16;
            let r = (idx / 36) * 51;
            let g = ((idx % 36) / 6) * 51;
            let b = (idx % 6) * 51;
            return format!("#{:02x}{:02x}{:02x}", r, g, b);
        }
        232.. => {
            let v = 8 + (idx - 232) * 10;
            return format!("#{:02x}{:02x}{:02x}", v, v, v);
        }
    }
    .to_string()
}

pub(super) fn xml_escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&apos;")
}

fn is_private_use(ch: char) -> bool {
    ('\u{E000}'..='\u{F8FF}').contains(&ch)
        || ('\u{F0000}'..='\u{FFFFD}').contains(&ch)
        || ('\u{100000}'..='\u{10FFFD}').contains(&ch)
}

fn looks_like_emoji(sym: &str) -> bool {
    sym.chars().any(|ch| {
        ch == '\u{FE0F}'
            || ('\u{1F000}'..='\u{1FAFF}').contains(&ch)
            || ('\u{2600}'..='\u{27BF}').contains(&ch)
    })
}

fn special_text_class(sym: &str) -> &'static str {
    if looks_like_emoji(sym) {
        "emoji"
    } else {
        "symbol"
    }
}

pub(super) fn needs_special_cell_render(sym: &str) -> bool {
    looks_like_emoji(sym) || sym.chars().any(is_private_use)
}

pub(super) fn render_special_text_cell(
    sym: &str,
    x: u32,
    y: u32,
    cell_w: u32,
    fg: &str,
    bold: bool,
) -> String {
    let font_weight = if bold { r#" font-weight="bold""# } else { "" };
    let display_width = UnicodeWidthStr::width(sym).max(1) as u32;
    let text_len = display_width * cell_w;
    format!(
        r#"<text class="{}" x="{}" y="{}" fill="{}"{} xml:space="preserve" textLength="{}" lengthAdjust="spacingAndGlyphs">{}</text>"#,
        special_text_class(sym),
        x,
        y,
        fg,
        font_weight,
        text_len,
        xml_escape(sym)
    )
}

pub(super) fn is_box_drawing(ch: char) -> bool {
    ('\u{2500}'..='\u{257F}').contains(&ch) || ('\u{2580}'..='\u{259F}').contains(&ch)
    // block elements
}

/// Render a single box-drawing character as SVG path/line elements.
/// Returns Some(svg_fragment) if the character is handled, None otherwise.
pub(super) fn box_drawing_to_svg(
    ch: char,
    px: u32,
    py: u32,
    cw: u32,
    ch_h: u32,
    color: &str,
) -> Option<String> {
    let cx = px + cw / 2;
    let cy = py + ch_h / 2;
    let b = py + ch_h;
    let right = px + cw;

    // Line thickness
    let t = 1.5_f64;
    let t2 = 2.5_f64; // thick/double

    // Helper: horizontal and vertical line segments
    // For each box-drawing char, we draw lines from center to edges
    // L=left, R=right, U=up, D=down
    let (left, right_seg, up, down, thick) = match ch {
        // Light lines
        '─' => (true, true, false, false, false),
        '│' => (false, false, true, true, false),
        '┌' => (false, true, false, true, false),
        '┐' => (true, false, false, true, false),
        '└' => (false, true, true, false, false),
        '┘' => (true, false, true, false, false),
        '├' => (false, true, true, true, false),
        '┤' => (true, false, true, true, false),
        '┬' => (true, true, false, true, false),
        '┴' => (true, true, true, false, false),
        '┼' => (true, true, true, true, false),
        // Rounded corners - quarter-circle arcs connecting to adjacent ─ and │ cells
        // Uses SVG arc (A) for perfect quarter circles
        // Each corner draws: straight segment → arc → straight segment
        '╭' => {
            // Top-left: goes right and down
            let r = cw.min(ch_h) / 2;
            return Some(format!(
                r#"<path d="M {right},{cy} L {arcx},{cy} A {r},{r} 0 0 0 {cx},{arcy} L {cx},{b}" fill="none" stroke="{color}" stroke-width="{t}" stroke-linecap="round"/>"#,
                right = right,
                cy = cy,
                arcx = cx + r,
                r = r,
                cx = cx,
                arcy = cy + r,
                b = b,
                color = color,
                t = t
            ));
        }
        '╮' => {
            // Top-right: goes left and down
            let r = cw.min(ch_h) / 2;
            return Some(format!(
                r#"<path d="M {px},{cy} L {arcx},{cy} A {r},{r} 0 0 1 {cx},{arcy} L {cx},{b}" fill="none" stroke="{color}" stroke-width="{t}" stroke-linecap="round"/>"#,
                px = px,
                cy = cy,
                arcx = cx - r,
                r = r,
                cx = cx,
                arcy = cy + r,
                b = b,
                color = color,
                t = t
            ));
        }
        '╰' => {
            // Bottom-left: goes up and right
            let r = cw.min(ch_h) / 2;
            return Some(format!(
                r#"<path d="M {cx},{py} L {cx},{arcy} A {r},{r} 0 0 0 {arcx},{cy} L {right},{cy}" fill="none" stroke="{color}" stroke-width="{t}" stroke-linecap="round"/>"#,
                cx = cx,
                py = py,
                arcy = cy - r,
                r = r,
                arcx = cx + r,
                cy = cy,
                right = right,
                color = color,
                t = t
            ));
        }
        '╯' => {
            // Bottom-right: goes up and left
            let r = cw.min(ch_h) / 2;
            return Some(format!(
                r#"<path d="M {cx},{py} L {cx},{arcy} A {r},{r} 0 0 1 {arcx},{cy} L {px},{cy}" fill="none" stroke="{color}" stroke-width="{t}" stroke-linecap="round"/>"#,
                cx = cx,
                py = py,
                arcy = cy - r,
                r = r,
                arcx = cx - r,
                cy = cy,
                px = px,
                color = color,
                t = t
            ));
        }
        // Heavy lines
        '━' => (true, true, false, false, true),
        '┃' => (false, false, true, true, true),
        '┏' => (false, true, false, true, true),
        '┓' => (true, false, false, true, true),
        '┗' => (false, true, true, false, true),
        '┛' => (true, false, true, false, true),
        '┣' => (false, true, true, true, true),
        '┫' => (true, false, true, true, true),
        '┳' => (true, true, false, true, true),
        '┻' => (true, true, true, false, true),
        '╋' => (true, true, true, true, true),
        // Double lines
        '═' => {
            let g = 1u32;
            return Some(format!(
                concat!(
                    r#"<line x1="{}" y1="{}" x2="{}" y2="{}" stroke="{}" stroke-width="{}"/>"#,
                    r#"<line x1="{}" y1="{}" x2="{}" y2="{}" stroke="{}" stroke-width="{}"/>"#,
                ),
                px,
                cy - g,
                right,
                cy - g,
                color,
                t,
                px,
                cy + g,
                right,
                cy + g,
                color,
                t,
            ));
        }
        '║' => {
            let g = 1u32;
            return Some(format!(
                concat!(
                    r#"<line x1="{}" y1="{}" x2="{}" y2="{}" stroke="{}" stroke-width="{}"/>"#,
                    r#"<line x1="{}" y1="{}" x2="{}" y2="{}" stroke="{}" stroke-width="{}"/>"#,
                ),
                cx - g,
                py,
                cx - g,
                b,
                color,
                t,
                cx + g,
                py,
                cx + g,
                b,
                color,
                t,
            ));
        }
        // Block elements
        '█' => {
            return Some(format!(
                r#"<rect x="{}" y="{}" width="{}" height="{}" fill="{}"/>"#,
                px, py, cw, ch_h, color
            ));
        }
        '▀' => {
            return Some(format!(
                r#"<rect x="{}" y="{}" width="{}" height="{}" fill="{}"/>"#,
                px,
                py,
                cw,
                ch_h / 2,
                color
            ));
        }
        '▄' => {
            return Some(format!(
                r#"<rect x="{}" y="{}" width="{}" height="{}" fill="{}"/>"#,
                px,
                py + ch_h / 2,
                cw,
                ch_h / 2,
                color
            ));
        }
        '▌' => {
            return Some(format!(
                r#"<rect x="{}" y="{}" width="{}" height="{}" fill="{}"/>"#,
                px,
                py,
                cw / 2,
                ch_h,
                color
            ));
        }
        '▐' => {
            return Some(format!(
                r#"<rect x="{}" y="{}" width="{}" height="{}" fill="{}"/>"#,
                px + cw / 2,
                py,
                cw / 2,
                ch_h,
                color
            ));
        }
        '░' | '▒' | '▓' => {
            let opacity = match ch {
                '░' => 0.25,
                '▒' => 0.50,
                '▓' => 0.75,
                _ => 0.5,
            };
            return Some(format!(
                r#"<rect x="{}" y="{}" width="{}" height="{}" fill="{}" opacity="{}"/>"#,
                px, py, cw, ch_h, color, opacity
            ));
        }
        _ => return None,
    };

    let stroke_w = if thick { t2 } else { t };
    let mut svg = String::new();
    if left {
        svg.push_str(&format!(
            r#"<line x1="{}" y1="{}" x2="{}" y2="{}" stroke="{}" stroke-width="{}" stroke-linecap="round"/>"#,
            px, cy, cx, cy, color, stroke_w
        ));
    }
    if right_seg {
        svg.push_str(&format!(
            r#"<line x1="{}" y1="{}" x2="{}" y2="{}" stroke="{}" stroke-width="{}" stroke-linecap="round"/>"#,
            cx, cy, right, cy, color, stroke_w
        ));
    }
    if up {
        svg.push_str(&format!(
            r#"<line x1="{}" y1="{}" x2="{}" y2="{}" stroke="{}" stroke-width="{}" stroke-linecap="round"/>"#,
            cx, py, cx, cy, color, stroke_w
        ));
    }
    if down {
        svg.push_str(&format!(
            r#"<line x1="{}" y1="{}" x2="{}" y2="{}" stroke="{}" stroke-width="{}" stroke-linecap="round"/>"#,
            cx, cy, cx, b, color, stroke_w
        ));
    }
    Some(svg)
}
