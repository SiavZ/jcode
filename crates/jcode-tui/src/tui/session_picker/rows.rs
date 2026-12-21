// Purpose: Build compact session rows with identity, activity, search evidence, todos and crash context.
// Invariants: Keep the primary title unique and reserve display cells for status suffixes and bounded todo dots.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/session_picker/rows.rs
// ├── crates/jcode-tui-render/src/lib.rs
// ├── crates/jcode-tui-render/src/swarm_gallery.rs
// ├── crates/jcode-tui-session-picker/src/lib.rs
// ├── crates/jcode-tui-style/src/color.rs
// ├── crates/jcode-tui/src/tui/session_picker.rs
// ├── crates/jcode-tui/src/tui/session_picker/access.rs
// ├── crates/jcode-tui/src/tui/session_picker/render.rs
// ├── crates/jcode-tui/src/tui/session_picker/time_labels.rs
// ├── crates/jcode-tui/src/tui/session_picker_presence.rs
// └── external: ratatui [runtime]
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/session_picker/rows.rs
// ├── crates/jcode-tui/src/tui/session_picker.rs
// ├── crates/jcode-tui/src/tui/session_picker/list.rs
// ├── crates/jcode-tui/src/tui/session_picker/list_layout_tests.rs
// ├── crates/jcode-tui/src/tui/session_picker/preview_refresh_tests.rs
// ├── crates/jcode-tui/src/tui/session_picker_tests/actions.rs
// ├── crates/jcode-tui/src/tui/session_picker_tests/highlights.rs
// ├── crates/jcode-tui/src/tui/session_picker_tests/inventory.rs
// └── crates/jcode-tui/src/tui/session_picker_tests/live_presence.rs
use super::*;

impl SessionPicker {
    fn primary_title_display(session: &SessionInfo) -> String {
        let title = session.title.trim();
        let short_name = session.short_name.trim();
        let primary = if title.is_empty() { short_name } else { title };
        if primary.chars().count() > 54 {
            format!("{}...", render::safe_truncate(primary, 51))
        } else {
            primary.to_string()
        }
    }

    #[cfg(test)]
    pub(super) fn render_session_item_lines(
        &self,
        session: &SessionInfo,
        is_selected: bool,
    ) -> Vec<Line<'static>> {
        self.render_session_item_lines_at_frame(session, is_selected, Self::running_spinner_frame())
    }

    pub(super) fn render_session_item_lines_at_frame(
        &self,
        session: &SessionInfo,
        is_selected: bool,
        spinner_frame: usize,
    ) -> Vec<Line<'static>> {
        let dim: Color = rgb(100, 100, 100);
        let dimmer: Color = rgb(70, 70, 70);
        let batch_restore: Color = rgb(255, 140, 140);

        // Same timestamp the list is sorted by (`display.resume_time`).
        let active_ago = format_time_ago(session_resume_time(session));
        let in_batch_restore = self.crashed_session_ids.contains(&session.id);
        let is_marked = self.selected_session_ids.contains(&session.id);
        let same_dir = self.session_in_current_dir(session);
        let same_dir_clr: Color = rgb(120, 200, 140);
        let highlight_tokens = self.active_highlight_tokens();

        let recently_closed = self.session_recently_closed(session);
        let name_style = if is_selected {
            Style::default()
                .fg(rgb(140, 220, 160))
                .add_modifier(Modifier::BOLD)
        } else if recently_closed {
            Style::default()
                .fg(rgb(255, 193, 7))
                .add_modifier(Modifier::BOLD)
        } else {
            Style::default().fg(Color::White)
        };

        let debug_marker = if session.is_debug { " 🧪" } else { "" };
        let saved_marker = if session.saved { " 📌" } else { "" };
        let selection_marker = if is_marked { "● " } else { "○ " };
        let selection_style = if is_marked {
            Style::default()
                .fg(rgb(140, 220, 160))
                .add_modifier(Modifier::BOLD)
        } else {
            Style::default().fg(rgb(90, 90, 90))
        };

        let is_current = self.session_is_current(session);

        let primary_title = Self::primary_title_display(session);
        let mut line1_spans = vec![
            Span::styled(selection_marker, selection_style),
            Span::styled(
                format!("{} ", session.icon),
                Style::default().fg(rgb(110, 210, 255)),
            ),
        ];
        line1_spans.extend(Self::highlight_spans(
            &primary_title,
            &highlight_tokens,
            name_style,
        ));
        if let Some(parent_id) = session.parent_id.as_deref() {
            let parent_name = self
                .all_sessions
                .iter()
                .chain(self.all_orphan_sessions.iter())
                .chain(
                    self.all_server_groups
                        .iter()
                        .flat_map(|group| group.sessions.iter()),
                )
                .find(|parent| parent.id == parent_id)
                .map(Self::primary_title_display)
                .unwrap_or_else(|| parent_id.chars().take(12).collect());
            line1_spans.push(Span::styled(
                format!("  ↳ from {}", parent_name),
                Style::default().fg(rgb(150, 160, 180)),
            ));
        }
        line1_spans.extend([
            Span::styled(debug_marker, Style::default().fg(rgb(180, 180, 180))),
            Span::styled(saved_marker, Style::default().fg(rgb(255, 180, 100))),
        ]);
        if let Some(ref label) = session.save_label {
            let label_style = Style::default().fg(rgb(255, 200, 140));
            line1_spans.push(Span::styled("  \"".to_string(), label_style));
            line1_spans.extend(Self::highlight_spans(label, &highlight_tokens, label_style));
            line1_spans.push(Span::styled("\"".to_string(), label_style));
        }
        if let Some(source_badge) = session.source.badge() {
            line1_spans.push(Span::styled(
                format!("  {}", source_badge),
                Style::default()
                    .fg(rgb(120, 210, 255))
                    .add_modifier(Modifier::BOLD),
            ));
        }
        if session.server_icon.as_deref() == Some("☁")
            && let Some(host) = session.server_name.as_deref()
        {
            line1_spans.push(Span::styled(
                format!("  ☁ {host}"),
                Style::default().fg(rgb(120, 210, 255)),
            ));
        }
        if let Some(runtime) = session
            .server_name
            .as_deref()
            .filter(|name| name.to_ascii_lowercase().starts_with("serverless"))
        {
            // Same palette as the overscroll line's serverless badge.
            line1_spans.push(Span::styled(
                "  ☁ ",
                Style::default().fg(rgb(142, 134, 178)),
            ));
            line1_spans.push(Span::styled(
                runtime.to_string(),
                Style::default().fg(rgb(162, 154, 194)),
            ));
        }
        if in_batch_restore {
            line1_spans.push(Span::styled(
                "  [BATCH]",
                Style::default()
                    .fg(batch_restore)
                    .add_modifier(Modifier::BOLD),
            ));
        }
        if is_current {
            line1_spans.push(Span::styled(
                "  ◀ current",
                Style::default()
                    .fg(rgb(110, 210, 255))
                    .add_modifier(Modifier::BOLD),
            ));
        }
        line1_spans.extend(Self::todo_dot_spans(session, 64));
        let line1 = Line::from(line1_spans);

        // Identity and todo dots above, directory and last activity below.
        // Trailing indicators are reserved before truncating each row's left side.
        let mut detail_spans = vec![Span::raw("  ")];
        if let Some(dir) = session.working_dir.as_deref() {
            let directory_icon = if session.server_icon.as_deref() == Some("☁") {
                "☁"
            } else {
                "📁"
            };
            detail_spans.extend(Self::highlight_spans(
                &format!("{directory_icon} {}", render::compact_dir(dir)),
                &highlight_tokens,
                Style::default().fg(if same_dir { same_dir_clr } else { dim }),
            ));
        } else {
            detail_spans.push(Span::styled("No directory", Style::default().fg(dimmer)));
        }
        if same_dir {
            detail_spans.push(Span::styled(
                "  ▸ here",
                Style::default()
                    .fg(same_dir_clr)
                    .add_modifier(Modifier::BOLD),
            ));
        }
        let (match_hint_line, transcript_only_match) =
            Self::search_match_hint_line(session, &highlight_tokens);
        if transcript_only_match {
            detail_spans.push(Span::styled("  · transcript", Style::default().fg(dimmer)));
        }
        // A running turn is a state, not an age: show a spinner instead of
        // a stale "x ago" that would count up while the agent is busy.
        if self.session_is_streaming(session) {
            let frames = jcode_tui_render::swarm_gallery::STRIP_SPINNER_FRAMES;
            detail_spans.push(Span::styled(
                format!("  {} running", frames[spinner_frame % frames.len()]),
                Style::default().fg(rgb(255, 193, 7)),
            ));
        } else {
            let activity = format!("  {active_ago}");
            detail_spans.push(Span::styled(activity, Style::default().fg(dim)));
        }
        let mut rows = vec![line1, Line::from(detail_spans)];
        if let Some(hint_line) = match_hint_line {
            rows.push(hint_line);
        }
        if let Some(reason_line) = Self::crash_reason_line(session) {
            rows.push(reason_line);
        }

        rows
    }

    fn search_match_hint_line(
        session: &SessionInfo,
        highlight_tokens: &[String],
    ) -> (Option<Line<'static>>, bool) {
        if highlight_tokens.is_empty() {
            return (None, false);
        }
        let title_lower = session.title.to_lowercase();
        let label_lower = session
            .save_label
            .as_deref()
            .map_or_else(String::new, str::to_lowercase);
        let title_covers_all = highlight_tokens.iter().all(|token| {
            title_lower.contains(token.as_str()) || label_lower.contains(token.as_str())
        });
        if title_covers_all {
            return (None, false);
        }
        let label_style = Style::default().fg(rgb(130, 140, 155));
        let text_style = Style::default().fg(rgb(155, 165, 180));
        // The user's own words come first. Generated intent is only a fallback.
        let loaded_prompts = session
            .messages_preview
            .iter()
            .filter(|msg| msg.role == "user")
            .map(|msg| msg.content.as_str());
        let prompts: Vec<&str> = session
            .first_user_prompt
            .as_deref()
            .into_iter()
            .chain(loaded_prompts)
            .collect();
        let matching = |text: &str, all: bool| {
            let lower = text.to_lowercase();
            let hit = |t: &String| lower.contains(t.as_str());
            if all {
                highlight_tokens.iter().all(hit)
            } else {
                highlight_tokens.iter().any(hit)
            }
        };
        let best_prompt = prompts
            .iter()
            .find(|text| matching(text, true))
            .or_else(|| prompts.iter().find(|text| matching(text, false)));
        let candidates = best_prompt.map(|text| ("  prompt: ", *text)).or_else(|| {
            session
                .user_intention
                .as_deref()
                .filter(|text| matching(text, false))
                .map(|text| ("  intent: ", text))
        });
        if let Some((label, text)) = candidates {
            let compact = text.split_whitespace().collect::<Vec<_>>().join(" ");
            let mut spans = vec![Span::styled(label, label_style)];
            spans.extend(Self::highlight_spans(
                &compact,
                highlight_tokens,
                text_style,
            ));
            return (Some(Line::from(spans)), false);
        }
        (None, true)
    }

    pub(super) fn render_session_item(
        &self,
        session: &SessionInfo,
        is_selected: bool,
        spinner_frame: usize,
        striped: bool,
        width: usize,
    ) -> ListItem<'static> {
        let batch_row_bg: Color = rgb(36, 18, 18);
        let in_batch_restore = self.crashed_session_ids.contains(&session.id);
        let rows: Vec<_> = self
            .render_session_item_lines_at_frame(session, is_selected, spinner_frame)
            .into_iter()
            .enumerate()
            .map(|(index, mut line)| {
                if index == 0 {
                    // Keep at least half the row for identity, even for huge plans.
                    line.spans
                        .truncate(line.spans.len() - session.todo_statuses.len().min(64));
                    let dots = Self::todo_dot_spans(session, width.saturating_sub(8) / 2);
                    if dots.is_empty() {
                        return jcode_tui_render::truncate_line_with_ellipsis_to_width(
                            &line, width,
                        );
                    }
                    let left_width = width.saturating_sub(dots.len() + 2);
                    let mut left =
                        jcode_tui_render::truncate_line_with_ellipsis_to_width(&line, left_width);
                    left.spans
                        .push(Span::raw(" ".repeat(width - dots.len() - left.width())));
                    left.spans.extend(dots);
                    return left;
                }
                if index < 2 {
                    let Some(suffix) = line.spans.pop() else {
                        return line;
                    };
                    // Tiny terminals prioritize a truncated identity/directory.
                    if suffix.width() + 8 <= width {
                        let left_width = width - suffix.width();
                        let mut left = jcode_tui_render::truncate_line_with_ellipsis_to_width(
                            &line, left_width,
                        );
                        left.spans
                            .push(Span::raw(" ".repeat(left_width - left.width())));
                        left.spans.push(suffix);
                        return left;
                    }
                    line.spans.push(suffix);
                }
                jcode_tui_render::truncate_line_with_ellipsis_to_width(&line, width)
            })
            .collect();
        let mut item = ListItem::new(rows);
        if in_batch_restore && !is_selected {
            item = item.style(Style::default().bg(batch_row_bg));
        } else if striped {
            item = item.style(Style::default().bg(rgb(28, 30, 34)));
        }
        item
    }
}
