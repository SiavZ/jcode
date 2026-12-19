// Purpose: Convert render outcomes into diagram placeholders, export markers, fallback notes and errors.
// Invariants: Round-trip marker hashes and reserve the selected expansion geometry for inline images.
// Outbound module/file tree:
// crates/jcode-tui-mermaid/src/mermaid_content.rs
// ├── crates/jcode-tui-mermaid/src/geometry.rs
// ├── crates/jcode-tui-mermaid/src/inline_levels.rs
// ├── crates/jcode-tui-mermaid/src/lib.rs
// ├── crates/jcode-tui-mermaid/src/mermaid_runtime.rs
// ├── crates/jcode-tui-mermaid/src/render_pipeline.rs
// └── external: ratatui [runtime]
// Inbound consuming file tree:
// crates/jcode-tui-mermaid/src/mermaid_content.rs
// ├── crates/jcode-tui-mermaid/src/image_registration.rs
// ├── crates/jcode-tui-mermaid/src/lib.rs
// ├── crates/jcode-tui-mermaid/src/mermaid_tests/layout.rs
// └── crates/jcode-tui/src/tui/ui_tests/basic/image_regions.rs
use super::*;

/// Estimate the height needed for an image in terminal rows
pub fn estimate_image_height(width: u32, height: u32, max_width: u16) -> u16 {
    if let Some(Some(picker)) = PICKER.get() {
        let font_size = picker.font_size();
        // Calculate how many rows the image will take
        let img_width_cells = (width as f32 / font_size.0 as f32).ceil() as u16;
        let img_height_cells = (height as f32 / font_size.1 as f32).ceil() as u16;

        // If image is wider than max_width, scale down proportionally
        if img_width_cells > max_width {
            let scale = max_width as f32 / img_width_cells as f32;
            (img_height_cells as f32 * scale).ceil() as u16
        } else {
            img_height_cells
        }
    } else {
        // Fallback: assume ~8x16 font
        let aspect = width as f32 / height as f32;
        let h = (max_width as f32 / aspect / 2.0).ceil() as u16;
        h.min(30) // Cap at reasonable height
    }
}

/// Content that can be rendered - either text lines or an image
#[derive(Clone)]
pub enum MermaidContent {
    /// Regular text lines
    Lines(Vec<Line<'static>>),
    /// Image to be rendered as a widget
    Image { hash: u64, estimated_height: u16 },
}

/// Convert render result to content that can be displayed
pub fn result_to_content(result: RenderResult, max_width: Option<usize>) -> MermaidContent {
    match result {
        RenderResult::Image {
            hash,
            width,
            height,
            ..
        } => {
            // Check if we have picker/protocol support (or video export mode)
            if PICKER.get().and_then(|p| p.as_ref()).is_some()
                || VIDEO_EXPORT_MODE.load(Ordering::Relaxed)
            {
                let max_w = max_width.map(|w| w as u16).unwrap_or(80);
                let estimated_height = estimate_image_height(width, height, max_w);
                MermaidContent::Image {
                    hash,
                    estimated_height,
                }
            } else {
                MermaidContent::Lines(image_placeholder_lines(width, height))
            }
        }
        RenderResult::Error(msg) => MermaidContent::Lines(error_to_lines(&msg)),
    }
}

/// Explanation shown immediately next to images rendered through the Unicode
/// half-block fallback. Keep this centralized so raster images, Mermaid, and
/// LaTeX use the same wording.
pub const TERMINAL_IMAGE_FALLBACK_NOTE: &str =
    "Your terminal cannot render inline images; showing a text fallback.";

pub fn text_image_fallback_note_line() -> Line<'static> {
    let style = Style::default()
        .fg(rgb(140, 170, 200))
        .add_modifier(Modifier::DIM | Modifier::ITALIC);
    Line::from(vec![
        Span::styled("  ⓘ ", Style::default().fg(rgb(100, 100, 100))),
        Span::styled(TERMINAL_IMAGE_FALLBACK_NOTE, style),
    ])
}

/// Convert render result to lines. Diagrams emit the same inline-fit
/// placeholder raster images use, so they share the fit/border/stable-scroll
/// draw pipeline. Video export keeps the legacy crop marker, whose draw path
/// writes the printable region markers the SVG exporter scans for.
pub fn result_to_lines(result: RenderResult, max_width: Option<usize>) -> Vec<Line<'static>> {
    result_to_lines_with_capabilities(
        result,
        max_width,
        VIDEO_EXPORT_MODE.load(Ordering::Relaxed),
        PICKER.get().and_then(|p| p.as_ref()).is_some(),
        uses_text_image_fallback(),
    )
}

fn result_to_lines_with_capabilities(
    result: RenderResult,
    max_width: Option<usize>,
    video_export_mode: bool,
    image_renderer_available: bool,
    uses_text_fallback: bool,
) -> Vec<Line<'static>> {
    match result {
        RenderResult::Image {
            hash,
            width,
            height,
            ..
        } => {
            if video_export_mode {
                let max_w = max_width.map(|w| w as u16).unwrap_or(80);
                let estimated_height = estimate_image_height(width, height, max_w);
                return image_widget_placeholder(hash, estimated_height);
            }
            if !image_renderer_available {
                return image_placeholder_lines(width, height);
            }
            let chat_width = max_width.map(|w| w as u16).unwrap_or(80);
            let geometries = [
                inline_fit_geometry(width, height, chat_width, 16),
                inline_fit_geometry_upscaled(width, height, chat_width, INLINE_DIAGRAM_MAX_ROWS),
                inline_fit_geometry_upscaled(width, height, chat_width, 200),
            ];
            crate::register_inline_level_geometries(hash, geometries);
            let (rows, cols) = geometries[crate::mermaid_inline_expand_level(hash) as usize];
            let mut lines = inline_image_placeholder_lines(hash, rows, cols);
            if uses_text_fallback {
                lines.push(text_image_fallback_note_line());
            }
            lines
        }
        RenderResult::Error(msg) => error_to_lines(&msg),
    }
}

/// Marker prefix for mermaid image placeholders
const MERMAID_MARKER_PREFIX: &str = "\x00MERMAID_IMAGE:";
const MERMAID_MARKER_SUFFIX: &str = "\x00";

/// Create placeholder lines for an image widget
/// These will be recognized and replaced during rendering
fn image_widget_placeholder(hash: u64, height: u16) -> Vec<Line<'static>> {
    // Use invisible styling - black on black won't show even if render fails
    // because we only clear on render failure now
    let invisible = Style::default().fg(Color::Black).bg(Color::Black);

    let mut lines = Vec::with_capacity(height as usize);

    // First line contains the hash as a marker
    lines.push(Line::from(Span::styled(
        format!(
            "{}{:016x}{}",
            MERMAID_MARKER_PREFIX, hash, MERMAID_MARKER_SUFFIX
        ),
        invisible,
    )));

    // Fill remaining height with empty lines (will be overwritten by image)
    for _ in 1..height {
        lines.push(Line::from(""));
    }

    lines
}

/// Create a markdown/text marker line that side-panel rendering recognizes as an
/// inline image placeholder for an already-registered image hash.
pub fn image_widget_placeholder_markdown(hash: u64) -> String {
    format!(
        "{}{:016x}{}\n",
        MERMAID_MARKER_PREFIX, hash, MERMAID_MARKER_SUFFIX
    )
}

/// First non-blank span of a line: centering/padding passes may insert a
/// leading whitespace span before a marker, so marker parsing skips
/// whitespace-only spans instead of assuming the marker sits in `spans[0]`.
fn first_content_span<'a>(line: &'a Line<'_>) -> Option<&'a str> {
    line.spans
        .iter()
        .map(|span| span.content.as_ref())
        .find(|content| !content.trim().is_empty())
}

/// Check if a line is a mermaid image placeholder and extract the hash
pub fn parse_image_placeholder(line: &Line<'_>) -> Option<u64> {
    let content = first_content_span(line)?;
    if content.starts_with(MERMAID_MARKER_PREFIX) && content.ends_with(MERMAID_MARKER_SUFFIX) {
        // Extract hex between prefix and suffix
        let start = MERMAID_MARKER_PREFIX.len();
        let end = content.len() - MERMAID_MARKER_SUFFIX.len();
        if end > start {
            let hex = &content[start..end];
            return u64::from_str_radix(hex, 16).ok();
        }
    }
    None
}

/// Marker prefix for inline raster images anchored in the transcript flow.
/// Unlike mermaid placeholders, the marker encodes the placeholder geometry
/// (`rows`/`cols`) so the scan step can build an exact scale-to-fit region.
/// Kept short so the marker line (prefix + 16 hex + 2×(1+4) + suffix = 33
/// cells) survives wrapping at the same narrow widths the mermaid marker does.
const INLINE_IMAGE_MARKER_PREFIX: &str = "\x00IIMG:";

/// Create placeholder lines for an inline raster image embedded in the
/// transcript body: a marker line encoding `(hash, rows, cols)` followed by
/// `rows - 1` blank lines that the draw step paints the image over.
/// Zero rows emits only a non-drawing label anchor for collapsed images.
pub fn inline_image_placeholder_lines(hash: u64, rows: u16, cols: u16) -> Vec<Line<'static>> {
    let invisible = Style::default().fg(Color::Black).bg(Color::Black);
    let mut lines = Vec::with_capacity(rows.max(1) as usize);
    lines.push(Line::from(Span::styled(
        format!(
            "{}{:016x}:{:04x}:{:04x}{}",
            INLINE_IMAGE_MARKER_PREFIX, hash, rows, cols, MERMAID_MARKER_SUFFIX
        ),
        invisible,
    )));
    for _ in 1..rows {
        lines.push(Line::from(""));
    }
    lines
}

/// Check if a line is an inline raster image placeholder and extract
/// `(hash, rows, cols)`.
pub fn parse_inline_image_placeholder(line: &Line<'_>) -> Option<(u64, u16, u16)> {
    let content = first_content_span(line)?;
    let rest = content.strip_prefix(INLINE_IMAGE_MARKER_PREFIX)?;
    let rest = rest.strip_suffix(MERMAID_MARKER_SUFFIX)?;
    let mut parts = rest.split(':');
    let hash = u64::from_str_radix(parts.next()?, 16).ok()?;
    let rows = u16::from_str_radix(parts.next()?, 16).ok()?;
    let cols = u16::from_str_radix(parts.next()?, 16).ok()?;
    if parts.next().is_some() {
        return None;
    }
    Some((hash, rows, cols))
}

/// Write a mermaid image marker into a buffer area (for video export mode).
/// This allows the SVG pipeline to detect the region and embed the cached PNG.
pub fn write_video_export_marker(hash: u64, area: Rect, buf: &mut Buffer) {
    if area.width == 0 || area.height == 0 {
        return;
    }
    let invisible = Style::default().fg(Color::Black).bg(Color::Black);
    // Use printable marker characters that won't break SVG XML
    let marker = format!("JMERMAID:{:016x}:END", hash);
    // Write marker on the first row
    let y = area.y;
    for (i, ch) in marker.chars().enumerate() {
        let x = area.x + i as u16;
        if x < area.x + area.width {
            buf[(x, y)].set_char(ch).set_style(invisible);
        }
    }
    // Clear remaining rows (empty for region detection)
    for row in (area.y + 1)..(area.y + area.height) {
        for col in area.x..(area.x + area.width) {
            buf[(col, row)].set_char(' ').set_style(invisible);
        }
    }
}

/// Create placeholder lines for when image protocols aren't available
fn image_placeholder_lines(width: u32, height: u32) -> Vec<Line<'static>> {
    let dim = Style::default().fg(rgb(100, 100, 100));
    let info = Style::default().fg(rgb(140, 170, 200));

    vec![
        Line::from(Span::styled("┌─ mermaid diagram ", dim)),
        Line::from(vec![
            Span::styled("│ ", dim),
            Span::styled(
                format!("{}×{} px (image protocols not available)", width, height),
                info,
            ),
        ]),
        Line::from(Span::styled("└─", dim)),
    ]
}

/// Public helper for pinned diagram pane placeholders
pub fn diagram_placeholder_lines(width: u32, height: u32) -> Vec<Line<'static>> {
    image_placeholder_lines(width, height)
}

/// Convert error to ratatui Lines
pub fn error_to_lines(error: &str) -> Vec<Line<'static>> {
    let dim = Style::default().fg(rgb(100, 100, 100));
    let err_style = Style::default().fg(rgb(200, 80, 80));

    // Calculate box width based on content
    let header = "mermaid error";
    let content_width = error.len().max(header.len());
    let top_padding = content_width.saturating_sub(header.len());
    let bottom_width = content_width + 1;

    vec![
        Line::from(Span::styled(
            format!("┌─ {} {}┐", header, "─".repeat(top_padding)),
            dim,
        )),
        Line::from(vec![
            Span::styled("│ ", dim),
            Span::styled(
                format!("{:<width$}", error, width = content_width),
                err_style,
            ),
            Span::styled("│", dim),
        ]),
        Line::from(Span::styled(
            format!("└─{}─┘", "─".repeat(bottom_width)),
            dim,
        )),
    ]
}

#[cfg(test)]
mod fallback_note_tests {
    use super::*;

    #[test]
    fn inline_image_placeholder_zero_rows_preserves_collapsed_anchor() {
        let lines = inline_image_placeholder_lines(0x1234, 0, 0);
        assert_eq!(lines.len(), 1);
        assert_eq!(
            parse_inline_image_placeholder(&lines[0]),
            Some((0x1234, 0, 0))
        );
    }

    #[test]
    fn fallback_note_explains_why_the_image_is_text() {
        let text = text_image_fallback_note_line()
            .spans
            .iter()
            .map(|span| span.content.as_ref())
            .collect::<String>();
        assert!(text.contains("terminal cannot render inline images"));
        assert!(text.contains("text fallback"));
    }

    fn image_result() -> RenderResult {
        RenderResult::Image {
            hash: 0x1234,
            path: PathBuf::from("test.png"),
            width: 640,
            height: 480,
        }
    }

    #[test]
    fn clicked_mermaid_expand_level_changes_placeholder_height() {
        let hash = 0x9a11_ce55_u64;
        let result = || RenderResult::Image {
            hash,
            path: PathBuf::from("diagram.png"),
            width: 1500,
            height: 1125,
        };

        crate::set_mermaid_inline_expand_level(hash, 0);
        let fit = result_to_lines_with_capabilities(result(), Some(95), false, true, false);
        crate::set_mermaid_inline_expand_level(hash, 1);
        let large = result_to_lines_with_capabilities(result(), Some(95), false, true, false);
        crate::set_mermaid_inline_expand_level(hash, 0);

        assert!(
            large.len() > fit.len(),
            "click expansion must change Mermaid placeholder height: fit={}, large={}",
            fit.len(),
            large.len()
        );
    }

    #[test]
    fn halfblock_result_attaches_note_after_image_placeholder() {
        let lines = result_to_lines_with_capabilities(image_result(), Some(80), false, true, true);
        assert!(parse_inline_image_placeholder(&lines[0]).is_some());
        let note = lines
            .last()
            .expect("fallback result should end with a note")
            .spans
            .iter()
            .map(|span| span.content.as_ref())
            .collect::<String>();
        assert!(note.contains(TERMINAL_IMAGE_FALLBACK_NOTE));
    }

    #[test]
    fn native_protocol_result_starts_with_image_placeholder_without_note() {
        let lines = result_to_lines_with_capabilities(image_result(), Some(80), false, true, false);
        assert!(parse_inline_image_placeholder(&lines[0]).is_some());
        assert!(lines.iter().all(|line| {
            !line
                .spans
                .iter()
                .any(|span| span.content.contains(TERMINAL_IMAGE_FALLBACK_NOTE))
        }));
    }
}
