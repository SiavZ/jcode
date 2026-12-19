// Purpose: Convert terminal backgrounds, text runs and cached Mermaid regions into SVG.
// Invariants: Reserve the cells covered by diagrams and escape the font family and text runs.
// Outbound module/file tree:
// crates/jcode-tui/src/video_export/svg.rs
// ├── crates/jcode-tui/src/tui/mermaid.rs
// ├── crates/jcode-tui/src/video_export/svg/glyphs.rs
// ├── external: base64 [runtime]
// └── external: ratatui [runtime]
// Inbound consuming file tree:
// crates/jcode-tui/src/video_export/svg.rs
// └── crates/jcode-tui/src/video_export.rs
use super::*;
mod glyphs;
use glyphs::*;

/// A mermaid image region found in the buffer
struct MermaidRegion {
    /// Row where the marker is
    start_row: u16,
    /// Number of rows the image occupies (marker + empty rows)
    height: u16,
    /// The mermaid content hash
    _hash: u64,
    /// Path to the cached PNG
    png_path: PathBuf,
    /// Image pixel width
    img_width: u32,
    /// Image pixel height
    img_height: u32,
    /// Column offset where the border indicator starts
    x_offset: u16,
}

/// Scan a buffer for mermaid image placeholder markers.
/// Detects both inline markers (\x00MERMAID_IMAGE:hash\x00) and
/// video export markers (JMERMAID:hash:END).
fn find_mermaid_regions(buf: &Buffer) -> Vec<MermaidRegion> {
    let width = buf.area.width;
    let height = buf.area.height;
    let mut regions = Vec::new();

    for y in 0..height {
        // Build row text while tracking byte-offset-to-column mapping
        let mut row_text = String::new();
        let mut byte_to_col: Vec<u16> = Vec::new();
        for x in 0..width {
            let sym = buf[(x, y)].symbol();
            for _ in 0..sym.len() {
                byte_to_col.push(x);
            }
            row_text.push_str(sym);
        }

        // Try both marker formats
        let (hash, marker_byte_pos) = if let Some(start) = row_text.find("\x00MERMAID_IMAGE:") {
            let after = start + "\x00MERMAID_IMAGE:".len();
            let h = row_text[after..]
                .find('\x00')
                .and_then(|end| u64::from_str_radix(&row_text[after..after + end], 16).ok());
            (h, Some(start))
        } else if let Some(start) = row_text.find("JMERMAID:") {
            let after = start + "JMERMAID:".len();
            let h = row_text[after..]
                .find(":END")
                .and_then(|end| u64::from_str_radix(&row_text[after..after + end], 16).ok());
            (h, Some(start))
        } else {
            (None, None)
        };

        if let Some(hash) = hash {
            // Convert byte offset to cell column using the mapping
            let marker_x = marker_byte_pos
                .and_then(|bp| byte_to_col.get(bp).copied())
                .unwrap_or(0);

            // Determine the right boundary of the region.
            // For JMERMAID markers, find the end of the marker text to infer the pane width.
            // The marker is written into the inner area of a bordered block, so the region
            // extends from marker_x to approximately the right border (which has non-space chars).
            // We find the last non-space character on the marker row as the boundary.
            let region_right = {
                let mut rx = width;
                // Scan backwards to find the inner boundary (skip border chars)
                while rx > marker_x + 1 {
                    rx -= 1;
                    let s = buf[(rx, y)].symbol();
                    if s != " " && !s.is_empty() && !s.starts_with("JMERMAID") {
                        // This is likely a border char - the inner region is to the left of it
                        break;
                    }
                }
                rx // right boundary (exclusive) - the border column
            };

            // Count consecutive empty rows below for image height
            let mut region_height = 1u16;
            for y2 in (y + 1)..height {
                let mut empty = true;
                for x in marker_x..region_right {
                    let s = buf[(x, y2)].symbol();
                    if s != " " && !s.is_empty() {
                        empty = false;
                        break;
                    }
                }
                if empty {
                    region_height += 1;
                } else {
                    break;
                }
            }

            // Look up cached PNG
            if let Some((png_path, img_w, img_h)) = crate::tui::mermaid::get_cached_png(hash) {
                regions.push(MermaidRegion {
                    start_row: y,
                    height: region_height,
                    _hash: hash,
                    png_path,
                    img_width: img_w,
                    img_height: img_h,
                    x_offset: marker_x,
                });
            }
        }
    }
    regions
}

pub(super) fn buffer_to_svg(
    buf: &Buffer,
    font_family: &str,
    font_size: f64,
    cell_w: u32,
    cell_h: u32,
) -> String {
    let width = buf.area.width;
    let height = buf.area.height;
    let img_w = cell_w * width as u32;
    let img_h = cell_h * height as u32;

    // Find mermaid image regions
    let mermaid_regions = find_mermaid_regions(buf);
    // Track which cell ranges to skip (row -> (start_x, end_x))
    let mut skip_ranges: std::collections::HashMap<u16, Vec<(u16, u16)>> =
        std::collections::HashMap::new();
    for region in &mermaid_regions {
        for r in region.start_row..(region.start_row + region.height) {
            skip_ranges
                .entry(r)
                .or_default()
                .push((region.x_offset, width));
        }
    }

    let mut svg = String::with_capacity(img_w as usize * img_h as usize / 4);
    svg.push_str(&format!(
        r##"<svg xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink" width="{}" height="{}" viewBox="0 0 {} {}">"##,
        img_w, img_h, img_w, img_h
    ));

    // Background
    svg.push_str(&format!(
        r##"<rect width="{}" height="{}" fill="#000000"/>"##,
        img_w, img_h
    ));

    let font_px = font_size * 96.0 / 72.0;
    let primary_font = xml_escape(font_family);
    svg.push_str(&format!(
        r##"<style>
text.main {{ font-family: "{}", monospace; font-size: {:.1}px; dominant-baseline: text-before-edge; font-variant-ligatures: none; }}
text.symbol {{ font-family: "Symbols Nerd Font", "{}", monospace; font-size: {:.1}px; dominant-baseline: text-before-edge; font-variant-ligatures: none; }}
text.emoji {{ font-family: "Noto Color Emoji", "Symbols Nerd Font", "{}", sans-serif; font-size: {:.1}px; dominant-baseline: text-before-edge; font-variant-ligatures: none; }}
</style>"##,
        primary_font,
        font_px,
        primary_font,
        font_px,
        primary_font,
        font_px,
    ));

    // Render cells: batch adjacent cells with same bg color into rectangles,
    // then render text on top
    for y in 0..height {
        // Check if this row has mermaid skip ranges
        let skip = skip_ranges.get(&y);
        let should_skip_cell = |x: u16| -> bool {
            if let Some(ranges) = skip {
                ranges.iter().any(|(sx, ex)| x >= *sx && x < *ex)
            } else {
                false
            }
        };

        // Background rectangles (batch runs of same bg color)
        let mut x = 0u16;
        while x < width {
            if should_skip_cell(x) {
                x += 1;
                continue;
            }
            let cell = &buf[(x, y)];
            let bg = color_to_bg_hex(cell.bg);
            if bg == "#000000" {
                x += 1;
                continue;
            }
            let start_x = x;
            while x < width && !should_skip_cell(x) && color_to_bg_hex(buf[(x, y)].bg) == bg {
                x += 1;
            }
            svg.push_str(&format!(
                r#"<rect x="{}" y="{}" width="{}" height="{}" fill="{}"/>"#,
                start_x as u32 * cell_w,
                y as u32 * cell_h,
                (x - start_x) as u32 * cell_w,
                cell_h,
                bg
            ));
        }

        // Text and box-drawing characters
        x = 0;
        while x < width {
            if should_skip_cell(x) {
                x += 1;
                continue;
            }
            let cell = &buf[(x, y)];
            let sym = cell.symbol();
            if sym == " " || sym.is_empty() {
                x += 1;
                continue;
            }
            if sym.contains('\x00') {
                x += 1;
                continue;
            }

            if needs_special_cell_render(sym) {
                let fg = color_to_hex(cell.fg);
                let bold = cell.modifier.contains(ratatui::style::Modifier::BOLD);
                let text_y = y as u32 * cell_h + (cell_h as f64 * 0.15) as u32;
                svg.push_str(&render_special_text_cell(
                    sym,
                    x as u32 * cell_w,
                    text_y,
                    cell_w,
                    &fg,
                    bold,
                ));
                x += 1;
                continue;
            }

            let first_char = sym.chars().next().unwrap_or(' ');
            if is_box_drawing(first_char) {
                let fg = color_to_hex(cell.fg);

                // Batch consecutive horizontal line chars (─, ━) into single lines
                if first_char == '─' || first_char == '━' {
                    let start_x = x;
                    let thick = first_char == '━';
                    while x < width && !should_skip_cell(x) {
                        let c = buf[(x, y)].symbol().chars().next().unwrap_or(' ');
                        if c != first_char || color_to_hex(buf[(x, y)].fg) != fg {
                            break;
                        }
                        x += 1;
                    }
                    let stroke_w = if thick { 2.5 } else { 1.5 };
                    let cy = y as u32 * cell_h + cell_h / 2;
                    svg.push_str(&format!(
                        r#"<line x1="{}" y1="{}" x2="{}" y2="{}" stroke="{}" stroke-width="{}"/>"#,
                        start_x as u32 * cell_w,
                        cy,
                        x as u32 * cell_w,
                        cy,
                        fg,
                        stroke_w
                    ));
                    continue;
                }

                if let Some(fragment) = box_drawing_to_svg(
                    first_char,
                    x as u32 * cell_w,
                    y as u32 * cell_h,
                    cell_w,
                    cell_h,
                    &fg,
                ) {
                    svg.push_str(&fragment);
                }
                x += 1;
                continue;
            }

            let fg = color_to_hex(cell.fg);
            let bold = cell.modifier.contains(ratatui::style::Modifier::BOLD);

            // Batch consecutive non-box-drawing chars with same style
            let start_x = x;
            let mut text_run = String::new();
            while x < width && !should_skip_cell(x) {
                let c = &buf[(x, y)];
                let s = c.symbol();
                if s.is_empty() || s.contains('\x00') {
                    x += 1;
                    continue;
                }
                // Stop batching if we hit a box-drawing char
                let ch = s.chars().next().unwrap_or(' ');
                if is_box_drawing(ch) {
                    break;
                }
                if color_to_hex(c.fg) != fg
                    || c.modifier.contains(ratatui::style::Modifier::BOLD) != bold
                {
                    break;
                }
                text_run.push_str(s);
                x += 1;
            }

            let trimmed = text_run.trim_end();
            if trimmed.is_empty() {
                continue;
            }

            let font_weight = if bold { r#" font-weight="bold""# } else { "" };
            let text_y = y as u32 * cell_h + (cell_h as f64 * 0.15) as u32;

            svg.push_str(&format!(
                r#"<text class="main" x="{}" y="{}" fill="{}"{} xml:space="preserve">{}</text>"#,
                start_x as u32 * cell_w,
                text_y,
                fg,
                font_weight,
                xml_escape(trimmed)
            ));
        }
    }

    // Embed mermaid PNG images
    for region in &mermaid_regions {
        if let Ok(png_data) = std::fs::read(&region.png_path) {
            let b64 = base64::engine::general_purpose::STANDARD.encode(&png_data);

            // Calculate image placement within the region
            let region_x = region.x_offset as u32 * cell_w;
            let region_y = region.start_row as u32 * cell_h;
            let region_w = (width as u32 - region.x_offset as u32) * cell_w;
            let region_h = region.height as u32 * cell_h;

            // Scale image to fit within the region while preserving aspect ratio
            let aspect = region.img_width as f64 / region.img_height as f64;
            let (draw_w, draw_h) = if region_w as f64 / region_h as f64 > aspect {
                // Region is wider than image aspect - fit by height
                let h = region_h;
                let w = (h as f64 * aspect) as u32;
                (w, h)
            } else {
                // Region is taller than image aspect - fit by width
                let w = region_w;
                let h = (w as f64 / aspect) as u32;
                (w, h)
            };

            // Center the image within the region
            let draw_x = region_x + (region_w.saturating_sub(draw_w)) / 2;
            let draw_y = region_y + (region_h.saturating_sub(draw_h)) / 2;

            svg.push_str(&format!(
                r#"<image x="{}" y="{}" width="{}" height="{}" href="data:image/png;base64,{}"/>"#,
                draw_x, draw_y, draw_w, draw_h, b64
            ));
        }
    }

    svg.push_str("</svg>");
    svg
}
