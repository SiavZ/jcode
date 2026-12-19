// Purpose: Format bounded shortcut help, highlights, compact directories, status spans and crash banners.
// Invariants: Preserve complete shortcuts when possible and merge overlapping case-insensitive matches before styling.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/session_picker/render.rs
// ├── crates/jcode-env/src/lib.rs
// ├── crates/jcode-session-types/src/lib.rs
// ├── crates/jcode-tui-render/src/swarm_gallery.rs
// ├── crates/jcode-tui-session-picker/src/lib.rs
// ├── crates/jcode-tui-style/src/color.rs
// ├── crates/jcode-tui/src/tui/session_picker.rs
// ├── crates/jcode-tui/src/tui/session_picker/transcript_search/source.rs
// ├── external: ratatui [runtime]
// └── external: unicode-width [runtime]
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/session_picker/render.rs
// ├── crates/jcode-tui/src/tui/session_picker.rs
// ├── crates/jcode-tui/src/tui/session_picker/canvas.rs
// ├── crates/jcode-tui/src/tui/session_picker/frame.rs
// ├── crates/jcode-tui/src/tui/session_picker/list.rs
// ├── crates/jcode-tui/src/tui/session_picker/list_layout_tests.rs
// ├── crates/jcode-tui/src/tui/session_picker/preview_render.rs
// ├── crates/jcode-tui/src/tui/session_picker/rows.rs
// ├── crates/jcode-tui/src/tui/session_picker_scope_tests.rs
// ├── crates/jcode-tui/src/tui/session_picker_tests/highlights.rs
// ├── crates/jcode-tui/src/tui/session_picker_tests/inventory.rs
// └── crates/jcode-tui/src/tui/session_picker_tests/visibility.rs
use super::*;
use ratatui::widgets::Wrap;

/// Safely truncate a string at a character boundary
pub(super) fn safe_truncate(s: &str, max_chars: usize) -> &str {
    if s.chars().count() <= max_chars {
        return s;
    }

    s.char_indices()
        .nth(max_chars)
        .map(|(idx, _)| &s[..idx])
        .unwrap_or(s)
}

impl SessionPicker {
    pub(super) fn todo_dot_spans(session: &SessionInfo, width: usize) -> Vec<Span<'static>> {
        let count = session.todo_statuses.len();
        let visible = count.min(width);
        (0..visible)
            .map(|index| {
                if index + 1 == visible && count > visible {
                    return Span::styled("…", Style::default().fg(rgb(140, 140, 140)));
                }
                let color = match session.todo_statuses[index].as_str() {
                    "completed" => rgb(129, 199, 132),
                    "in_progress" => rgb(255, 213, 79),
                    "cancelled" => rgb(80, 80, 80),
                    _ => rgb(140, 140, 140),
                };
                Span::styled("●", Style::default().fg(color))
            })
            .collect()
    }

    pub(super) fn fit_footer_help(segments: &[String], max_width: usize) -> String {
        use unicode_width::{UnicodeWidthChar, UnicodeWidthStr};

        if max_width < 3 || segments.is_empty() {
            return String::new();
        }
        let inner_max = max_width - 2; // leading and trailing space
        let sep = " · ";
        let sep_width = sep.width();

        let mut out = String::new();
        let mut used = 0usize;
        for seg in segments {
            let seg_w = seg.width();
            if out.is_empty() {
                if seg_w <= inner_max {
                    out.push_str(seg);
                    used = seg_w;
                } else {
                    let mut truncated = String::new();
                    let mut w = 0usize;
                    let limit = inner_max.saturating_sub(1);
                    for ch in seg.chars() {
                        let cw = ch.width().unwrap_or(0);
                        if w + cw > limit {
                            break;
                        }
                        truncated.push(ch);
                        w += cw;
                    }
                    if !truncated.is_empty() {
                        truncated.push('…');
                    }
                    return format!(" {truncated} ");
                }
            } else if used + sep_width + seg_w <= inner_max {
                out.push_str(sep);
                out.push_str(seg);
                used += sep_width + seg_w;
            } else {
                break;
            }
        }
        if out.is_empty() {
            String::new()
        } else {
            format!(" {out} ")
        }
    }

    pub(super) fn running_spinner_frame() -> usize {
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_millis()
            .saturating_div(u128::from(
                jcode_tui_render::swarm_gallery::STRIP_SPINNER_FRAME_MS,
            )) as usize
    }

    pub(super) fn crash_reason_line(session: &SessionInfo) -> Option<Line<'static>> {
        let reason = match &session.status {
            SessionStatus::Crashed { message } => message
                .as_deref()
                .unwrap_or("Unexpected termination (no additional details)"),
            _ => return None,
        };

        let reason_display = if reason.chars().count() > 54 {
            format!("{}...", safe_truncate(reason, 51))
        } else {
            reason.to_string()
        };

        Some(Line::from(vec![
            Span::styled("     ", Style::default()),
            Span::styled(
                format!("reason: {}", reason_display),
                Style::default().fg(rgb(220, 120, 120)),
            ),
        ]))
    }

    #[cfg(test)]
    pub(super) fn format_estimated_tokens(tokens: usize) -> String {
        if tokens < 1_000 {
            return format!("~{} tok", tokens);
        }

        const UNITS: &[(f64, &str)] = &[
            (1.0, ""),
            (1_000.0, "k"),
            (1_000_000.0, "M"),
            (1_000_000_000.0, "B"),
            (1_000_000_000_000.0, "T"),
            (1_000_000_000_000_000.0, "P"),
            (1_000_000_000_000_000_000.0, "E"),
        ];

        let tokens = tokens as f64;
        let mut unit_idx = 0;
        while unit_idx + 1 < UNITS.len() && tokens >= UNITS[unit_idx + 1].0 {
            unit_idx += 1;
        }

        loop {
            let value = tokens / UNITS[unit_idx].0;
            let decimals = if value < 10.0 { 1 } else { 0 };
            let rounded = if decimals == 1 {
                (value * 10.0).round() / 10.0
            } else {
                value.round()
            };

            if rounded >= 1000.0 && unit_idx + 1 < UNITS.len() {
                unit_idx += 1;
                continue;
            }

            let value_display = if decimals == 1 && (rounded.fract()).abs() > f64::EPSILON {
                format!("{rounded:.1}")
            } else {
                format!("{rounded:.0}")
            };
            return format!("~{}{} tok", value_display, UNITS[unit_idx].1);
        }
    }

    /// Normalized search tokens used for highlighting, or an empty vec when there
    /// is no active search. Mirrors the matcher's tokenization so highlighting and
    /// filtering agree on what counts as a match.
    pub(super) fn active_highlight_tokens(&self) -> Vec<String> {
        super::loading::search_query_tokens(&self.search_query)
    }

    /// Split `text` into spans, applying `base` to non-matching segments and a
    /// distinct highlight style to case-insensitive occurrences of any of the
    /// `tokens`. Tokens are matched independently (logical OR for highlighting),
    /// matching the AND-token filter's notion of "this word matched". Overlapping
    /// or adjacent matches are merged via a per-character highlight mask.
    pub(super) fn highlight_spans(
        text: &str,
        tokens: &[String],
        base: Style,
    ) -> Vec<Span<'static>> {
        if tokens.is_empty() || text.is_empty() {
            return vec![Span::styled(text.to_string(), base)];
        }

        let chars: Vec<char> = text.chars().collect();
        let lower: String = text.to_lowercase();
        // Map lowercased byte offsets back to char indices so multi-byte and
        // case-folding-width changes can't desync the mask.
        let lower_chars: Vec<char> = lower.chars().collect();

        let mut mask = vec![false; lower_chars.len()];
        let mut any = false;
        for token in tokens {
            if token.is_empty() || token.chars().count() > lower_chars.len() {
                continue;
            }
            let needle: Vec<char> = token.chars().collect();
            let mut i = 0;
            while i + needle.len() <= lower_chars.len() {
                if lower_chars[i..i + needle.len()] == needle[..] {
                    for slot in mask.iter_mut().skip(i).take(needle.len()) {
                        *slot = true;
                    }
                    any = true;
                    i += needle.len();
                } else {
                    i += 1;
                }
            }
        }

        if !any {
            return vec![Span::styled(text.to_string(), base)];
        }

        // The lowercase char count can differ from the original char count when
        // case folding changes length (rare); fall back to no highlight rather
        // than risk a slice mismatch.
        if mask.len() != chars.len() {
            return vec![Span::styled(text.to_string(), base)];
        }

        let highlight = base.fg(rgb(255, 214, 90)).add_modifier(Modifier::BOLD);
        let mut spans: Vec<Span<'static>> = Vec::new();
        let mut idx = 0;
        while idx < chars.len() {
            let hot = mask[idx];
            let start = idx;
            while idx < chars.len() && mask[idx] == hot {
                idx += 1;
            }
            let segment: String = chars[start..idx].iter().collect();
            spans.push(Span::styled(segment, if hot { highlight } else { base }));
        }
        spans
    }

    pub(super) fn render_crash_banner(&self, frame: &mut Frame, area: Rect) {
        let Some(info) = &self.crashed_sessions else {
            return;
        };

        let mut title_segments = vec![format!("R restore ({} crashed)", info.session_ids.len())];
        if info.omitted_crashed_count > 0 {
            title_segments.push(format!("{} older skipped", info.omitted_crashed_count));
        }
        let title = Self::fit_footer_help(&title_segments, area.width.saturating_sub(2) as usize);
        let names = info.display_names.join(", ");
        let body = vec![
            Line::from(vec![
                Span::styled("💥 ", Style::default().fg(rgb(255, 140, 140))),
                Span::styled(names, Style::default().fg(Color::White)),
            ]),
            Line::from(vec![Span::styled(
                "Press R (or B) to restore only this guessed recent group.",
                Style::default().fg(rgb(180, 180, 180)),
            )]),
        ];

        let block = Paragraph::new(body)
            .block(
                Block::default()
                    .title(title)
                    .borders(Borders::ALL)
                    .border_type(BorderType::Rounded)
                    .border_style(Style::default().fg(rgb(255, 140, 140))),
            )
            .wrap(Wrap { trim: false });
        frame.render_widget(block, area);
    }
}

/// Short, recognizable form of a session directory: `~` for home and, when
/// still long, the trailing path components that fit (never a cut-off name).
pub(super) fn compact_dir(dir: &str) -> String {
    const MAX: usize = 28;
    let dir = dir.trim_end_matches('/');
    let dir = match jcode_env::home_dir() {
        Some(home) => {
            let home = home.to_string_lossy();
            match dir.strip_prefix(home.as_ref()) {
                Some(rest) if rest.is_empty() || rest.starts_with('/') => format!("~{rest}"),
                _ => dir.to_string(),
            }
        }
        None => dir.to_string(),
    };
    if dir.chars().count() <= MAX {
        return dir;
    }
    let mut tail: Vec<&str> = Vec::new();
    let mut len = 2; // leading "…/"
    for component in dir.rsplit('/').filter(|c| !c.is_empty()) {
        let extra = component.chars().count() + usize::from(!tail.is_empty());
        if !tail.is_empty() && len + extra > MAX {
            break;
        }
        tail.push(component);
        len += extra;
    }
    tail.reverse();
    let joined = tail.join("/");
    if joined.chars().count() + 2 > MAX {
        let head: String = joined.chars().take(MAX - 3).collect();
        return format!("…/{head}…");
    }
    format!("…/{joined}")
}

#[cfg(test)]
mod tests {
    use super::*;
    use unicode_width::UnicodeWidthStr;

    #[test]
    fn fit_footer_help_drops_whole_segments_instead_of_clipping_mid_shortcut() {
        let segments: Vec<String> = [
            "Enter open",
            "Ctrl+Enter new terminal",
            "q close",
            "Space select",
            "y copy ID",
            "d show hidden",
            "h/l pane",
        ]
        .into_iter()
        .map(String::from)
        .collect();

        let narrow = SessionPicker::fit_footer_help(&segments, 50);
        assert!(
            narrow.width() <= 50,
            "got width {}: {narrow:?}",
            narrow.width()
        );
        assert!(narrow.contains("Enter open"), "got: {narrow:?}");
        assert!(
            narrow.contains("Ctrl+Enter new terminal"),
            "got: {narrow:?}"
        );
        assert!(narrow.contains("q close"), "got: {narrow:?}");
        assert!(!narrow.ends_with("Ctrl+ "), "got: {narrow:?}");

        let wide = SessionPicker::fit_footer_help(&segments, 140);
        assert!(wide.contains("y copy ID"), "got: {wide:?}");
        assert!(wide.contains("h/l pane "), "got: {wide:?}");
    }

    #[test]
    fn fit_footer_help_truncates_single_overlong_segment_with_ellipsis() {
        let segments = vec!["Copied session ID to clipboard".to_string()];
        let fitted = SessionPicker::fit_footer_help(&segments, 16);
        assert!(
            fitted.width() <= 16,
            "got width {}: {fitted:?}",
            fitted.width()
        );
        assert!(fitted.ends_with("… "), "got: {fitted:?}");
    }
}
