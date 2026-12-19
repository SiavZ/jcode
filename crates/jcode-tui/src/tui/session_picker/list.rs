// Purpose: Render visible headers, entries, activity counts, warning text, shortcuts and the list scrollbar.
// Invariants: Retain full-list selection and offset when drawing a slice. Fit help by terminal width and reserve space for warnings.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/session_picker/list.rs
// ├── crates/jcode-base/src/config/cache.rs
// ├── crates/jcode-config-types/src/lib.rs
// ├── crates/jcode-session-types/src/lib.rs
// ├── crates/jcode-tui-render/src/lib.rs
// ├── crates/jcode-tui-render/src/swarm_gallery.rs
// ├── crates/jcode-tui-session-picker/src/lib.rs
// ├── crates/jcode-tui-style/src/color.rs
// ├── crates/jcode-tui/src/tui/session_picker.rs
// ├── crates/jcode-tui/src/tui/session_picker/access.rs
// ├── crates/jcode-tui/src/tui/session_picker/filter.rs
// ├── crates/jcode-tui/src/tui/session_picker/filter/search_selection.rs
// ├── crates/jcode-tui/src/tui/session_picker/performance.rs
// ├── crates/jcode-tui/src/tui/session_picker/render.rs
// ├── crates/jcode-tui/src/tui/session_picker/rows.rs
// ├── crates/jcode-tui/src/tui/session_picker/search_input.rs
// ├── crates/jcode-tui/src/tui/session_picker_presence.rs
// ├── crates/jcode-tui/src/tui/ui/native_scrollbar.rs
// └── external: ratatui [runtime]
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/session_picker/list.rs
// ├── crates/jcode-tui/src/tui/session_picker.rs
// ├── crates/jcode-tui/src/tui/session_picker/benchmark_matrix.rs
// ├── crates/jcode-tui/src/tui/session_picker/canvas.rs
// ├── crates/jcode-tui/src/tui/session_picker/frame.rs
// ├── crates/jcode-tui/src/tui/session_picker/list_layout_tests.rs
// ├── crates/jcode-tui/src/tui/session_picker/transcript_search/tests/selection.rs
// ├── crates/jcode-tui/src/tui/session_picker_tests/benchmarks.rs
// ├── crates/jcode-tui/src/tui/session_picker_tests/loading_and_benchmarks.rs
// └── crates/jcode-tui/src/tui/session_picker_tests_additional_tests.rs
use super::*;

impl SessionPicker {
    pub(super) fn render_session_list(&mut self, frame: &mut Frame, area: Rect) {
        self.render_session_list_impl(frame, area, true);
    }

    fn list_session_at(&self, index: usize) -> Option<&SessionInfo> {
        self.item_to_session
            .get(index)
            .copied()
            .flatten()
            .and_then(|index| self.visible_sessions.get(index).copied())
            .and_then(|session_ref| self.session_by_ref(session_ref))
    }

    pub(super) fn render_session_list_impl(
        &mut self,
        frame: &mut Frame,
        area: Rect,
        virtualize: bool,
    ) {
        self.poll_transcript_search();
        // Reserve a compact warning row without substituting for local sessions.
        // Keep it independent of loading state so Fresh(local) cannot erase it.
        let area = if let Some(warning) = self.cloud_warning.as_deref().filter(|_| area.height > 2)
        {
            let line = Line::from(Span::styled(
                warning.to_string(),
                Style::default().fg(rgb(255, 200, 100)),
            ));
            let line = jcode_tui_render::truncate_line_with_ellipsis_to_width(
                &line,
                usize::from(area.width),
            );
            frame.render_widget(
                Paragraph::new(line),
                Rect::new(area.x, area.y, area.width, 1),
            );
            Rect::new(area.x, area.y + 1, area.width, area.height - 1)
        } else {
            area
        };
        self.last_list_area = Some(area);
        // List rows never wrap. Determine exact heights without formatting the
        // offscreen titles, prompts, paths, timestamps, or highlighted spans.
        let mut item_heights: Vec<usize> = self
            .items
            .iter()
            .enumerate()
            .map(|(index, item)| {
                if !matches!(item, PickerItem::Session) {
                    return 1;
                }
                self.list_session_at(index).map_or(1, |session| {
                    2 + usize::from(matches!(session.status, SessionStatus::Crashed { .. }))
                })
            })
            .collect();
        let inner_height = area.height.saturating_sub(2) as usize;
        let virtualize = virtualize && self.loading_message.is_none() && !self.items.is_empty();
        let visible = if virtualize {
            performance::visible_item_bounds(
                &item_heights,
                self.list_state.selected(),
                self.list_state.offset(),
                inner_height,
            )
        } else {
            0..self.items.len()
        };
        let server_color: Color = rgb(255, 200, 100);
        let dim: Color = rgb(100, 100, 100);
        let spinner_frame = Self::running_spinner_frame();
        let spinner = jcode_tui_render::swarm_gallery::STRIP_SPINNER_FRAMES
            [spinner_frame % jcode_tui_render::swarm_gallery::STRIP_SPINNER_FRAMES.len()];

        let items: Vec<ListItem> = if let Some(message) = self.loading_message.as_deref() {
            vec![
                ListItem::new(Line::from(vec![
                    Span::styled("  ⏳ ", Style::default().fg(rgb(255, 200, 100))),
                    Span::styled(
                        message.to_string(),
                        Style::default()
                            .fg(rgb(220, 220, 220))
                            .add_modifier(Modifier::BOLD),
                    ),
                ])),
                ListItem::new(Line::from(vec![Span::styled(
                    "     Scanning local, imported, and running sessions…",
                    Style::default().fg(dim),
                )])),
            ]
        } else if self.items.is_empty()
            && self.filter_mode == jcode_tui_session_picker::SessionFilterMode::Active
        {
            vec![
                ListItem::new(Line::from(vec![Span::styled(
                    "  No other active sessions",
                    Style::default()
                        .fg(rgb(220, 220, 220))
                        .add_modifier(Modifier::BOLD),
                )])),
                ListItem::new(Line::from(vec![Span::styled(
                    "     s cycles to all sessions · Esc closes",
                    Style::default().fg(dim),
                )])),
            ]
        } else {
            self.items
                .iter()
                .enumerate()
                .skip(visible.start)
                .take(visible.len())
                .map(|(idx, item)| {
                    let is_selected = self.list_state.selected() == Some(idx);

                    match item {
                        PickerItem::ServerHeader {
                            name,
                            icon,
                            version,
                            session_count,
                        } => {
                            let line1 = Line::from(vec![
                                Span::styled(
                                    format!("{} ", icon),
                                    Style::default().fg(server_color),
                                ),
                                Span::styled(
                                    name.clone(),
                                    Style::default()
                                        .fg(server_color)
                                        .add_modifier(Modifier::BOLD),
                                ),
                                Span::styled(
                                    if version.is_empty() {
                                        format!("  {} sessions", session_count)
                                    } else {
                                        format!("  {} · {} sessions", version, session_count)
                                    },
                                    Style::default().fg(dim),
                                ),
                            ]);
                            ListItem::new(vec![line1])
                        }
                        PickerItem::OrphanHeader { session_count } => {
                            let line1 = Line::from(vec![
                                Span::styled("📦 ", Style::default().fg(dim)),
                                Span::styled(
                                    "Other sessions",
                                    Style::default().fg(dim).add_modifier(Modifier::BOLD),
                                ),
                                Span::styled(
                                    format!("  {} sessions", session_count),
                                    Style::default().fg(dim),
                                ),
                            ]);
                            ListItem::new(vec![line1])
                        }
                        PickerItem::SavedHeader { session_count } => {
                            let saved_color: Color = rgb(255, 180, 100);
                            let line1 = Line::from(vec![
                                Span::styled("📌 ", Style::default().fg(saved_color)),
                                Span::styled(
                                    "Saved",
                                    Style::default()
                                        .fg(saved_color)
                                        .add_modifier(Modifier::BOLD),
                                ),
                                Span::styled(
                                    format!("  {}", session_count),
                                    Style::default().fg(dim),
                                ),
                            ]);
                            ListItem::new(vec![line1])
                        }
                        PickerItem::Session => self
                            .list_session_at(idx)
                            .map(|session| {
                                // Use the filtered session ordinal, not the viewport row,
                                // so headers and scrolling do not change stripe parity.
                                let striped =
                                    self.item_to_session[idx].is_some_and(|index| index % 2 == 1);
                                self.render_session_item(
                                    session,
                                    is_selected,
                                    spinner_frame,
                                    striped,
                                    area.width.saturating_sub(3) as usize,
                                )
                            })
                            .unwrap_or_else(|| ListItem::new(Line::from(""))),
                    }
                })
                .collect()
        };

        let mut title_parts: Vec<Span> = Vec::new();
        if self.loading_message.is_some() {
            title_parts.push(Span::styled(
                if self.search_active {
                    " loading "
                } else {
                    " loading sessions "
                },
                Style::default()
                    .fg(rgb(255, 200, 100))
                    .add_modifier(Modifier::BOLD),
            ));
        } else if self.filter_mode == jcode_tui_session_picker::SessionFilterMode::Active {
            // The Active view breaks the count down into "still working" vs
            // "ready for input" so the user can triage at a glance. Counts are
            // derived from the visible rows so search/debug filters stay honest.
            let (working, ready) =
                self.visible_session_iter()
                    .fold((0usize, 0usize), |(working, ready), session| {
                        if self.session_is_streaming(session) {
                            (working + 1, ready)
                        } else {
                            (working, ready + 1)
                        }
                    });
            title_parts.push(Span::styled(
                format!(" {} active ", working + ready),
                Style::default()
                    .fg(rgb(200, 200, 200))
                    .add_modifier(Modifier::BOLD),
            ));
            title_parts.push(Span::styled(
                format!("{}{} working", spinner, working),
                Style::default().fg(rgb(255, 193, 7)),
            ));
            title_parts.push(Span::styled(" · ", Style::default().fg(rgb(80, 80, 80))));
            title_parts.push(Span::styled(
                format!("●{} ready", ready),
                Style::default().fg(rgb(100, 220, 130)),
            ));
        } else {
            title_parts.push(Span::styled(
                format!(" {} ", self.visible_sessions.len()),
                Style::default()
                    .fg(rgb(200, 200, 200))
                    .add_modifier(Modifier::BOLD),
            ));
            title_parts.push(Span::styled(
                "sessions",
                Style::default().fg(rgb(120, 120, 120)),
            ));
        }

        let filter_label = self.filter_mode.label().unwrap_or("all");
        title_parts.push(Span::styled(
            format!("  {}", filter_label),
            Style::default().fg(rgb(255, 180, 100)),
        ));
        title_parts.push(Span::styled(
            if self.search_active {
                " (Ctrl+S filter)"
            } else {
                " (s/S filter)"
            },
            Style::default().fg(rgb(80, 80, 80)),
        ));
        title_parts.push(Span::styled(
            if self.show_spawned_sessions {
                "  agents:on"
            } else {
                "  agents:off"
            },
            Style::default().fg(rgb(120, 150, 180)),
        ));

        if self.hidden_test_count > 0 && !self.search_active {
            title_parts.push(Span::styled(
                format!(" (+{} hidden)", self.hidden_test_count),
                Style::default().fg(rgb(80, 80, 80)),
            ));
        }

        if !self.search_query.is_empty() {
            title_parts.push(Span::styled(
                format!("  🔍 \"{}\"", self.search_query),
                Style::default().fg(rgb(186, 139, 255)),
            ));
        }

        if self.selection_count() > 0 {
            title_parts.push(Span::styled(
                format!("  ✓ {} selected", self.selection_count()),
                Style::default().fg(rgb(140, 220, 160)),
            ));
        }

        title_parts.push(Span::styled(" ", Style::default()));

        let mut help_segments: Vec<String> = if let Some(notice) = self.copy_notice {
            vec![notice.to_string()]
        } else if self.search_submission_pending() {
            vec![
                "confirming best match…".to_string(),
                "waits ≤1s".to_string(),
                "↑↓ take control".to_string(),
                "Esc cancel".to_string(),
            ]
        } else if self.search_active && self.loading_message.is_some() {
            vec![
                "type to filter".to_string(),
                "loading…".to_string(),
                "Esc clear".to_string(),
                "Ctrl+C cancel".to_string(),
            ]
        } else if self.loading_message.is_some() {
            vec![
                "/ search".to_string(),
                "s/S filter".to_string(),
                "Esc cancel".to_string(),
            ]
        } else if self.search_busy_visible() && self.search_selection.following() {
            vec![
                "finding best match…".to_string(),
                "auto-focus ≤1s".to_string(),
                "↑↓ take control".to_string(),
                "Enter confirm".to_string(),
            ]
        } else if self.search_busy_visible() {
            vec![
                "searching in background…".to_string(),
                "selection held".to_string(),
                "↑↓ nav".to_string(),
                "Enter confirm".to_string(),
            ]
        } else if self.search_active {
            vec![
                "Enter open".to_string(),
                "Ctrl+S filter".to_string(),
                "Tab shortcuts".to_string(),
                "Esc clear/close".to_string(),
                "Ctrl+W del word".to_string(),
                "Ctrl+J/K move".to_string(),
            ]
        } else {
            let mut segs = Vec::with_capacity(10);
            match crate::config::config().keybindings.session_picker_enter {
                crate::config::SessionPickerResumeAction::CurrentTerminal => {
                    segs.push("Enter open".to_string());
                    segs.push("Ctrl+Enter new terminal".to_string());
                }
                crate::config::SessionPickerResumeAction::NewTerminal => {
                    segs.push("Enter new terminal".to_string());
                    segs.push("Ctrl+Enter open here".to_string());
                }
            }
            segs.push("type to search".to_string());
            segs.push("q close".to_string());
            segs.push("Space select".to_string());
            segs.push("y copy ID".to_string());
            segs.push("a agents".to_string());
            if self.show_test_sessions {
                segs.push("d hide debug".to_string());
            } else if self.hidden_test_count > 0 {
                segs.push("d show hidden".to_string());
            }
            segs.push("h/l pane".to_string());
            segs
        };
        if self.selected_live_claude_target().is_some() {
            // In the search box `T` is text, so point at Tab first.
            let keys = if self.search_active { "Tab, T" } else { "T" };
            help_segments.insert(0, format!("{keys} take over live Claude"));
        }
        let help = Self::fit_footer_help(&help_segments, area.width.saturating_sub(2) as usize);

        let border_dim: Color = rgb(70, 70, 70);
        let border_focus: Color = rgb(130, 130, 160);
        let border_color = if self.search_busy_visible() && self.search_selection.following() {
            rgb(220, 180, 100)
        } else if self.focus == PaneFocus::Sessions {
            border_focus
        } else {
            border_dim
        };

        // Measure total rendered rows and per-item heights so we can show a
        // native scrollbar when the list overflows. `List` renders each item at
        // its own line count (no wrapping), so summing item heights gives the
        // exact content height, and a prefix sum maps the scroll offset (first
        // visible item index) to a rendered-row offset for the scrollbar thumb.
        if !virtualize {
            item_heights = items.iter().map(|item| item.height().max(1)).collect();
        }
        let total_item_rows: usize = item_heights.iter().sum();
        let show_scrollbar =
            super::super::ui::native_scrollbar_visible(true, total_item_rows, inner_height);

        let list = List::new(items)
            // Reserve the rail even on unselected rows so moving focus never
            // shifts text. A quiet green-gray fill blends with the zebra rows.
            .highlight_symbol("▌")
            .repeat_highlight_symbol(true)
            .highlight_spacing(ratatui::widgets::HighlightSpacing::Always)
            .block(
                Block::default()
                    .borders(Borders::ALL)
                    .border_type(BorderType::Rounded)
                    .title(Line::from(title_parts))
                    .title_bottom(Line::from(Span::styled(
                        help,
                        Style::default().fg(rgb(80, 80, 80)),
                    )))
                    .border_style(Style::default().fg(border_color)),
            )
            .highlight_style(if self.onboarding_start_new_highlighted() {
                // Focus is on the onboarding "Start a new session" row; dim the
                // list selection so only one row reads as active.
                Style::default().fg(rgb(150, 150, 160))
            } else {
                Style::default()
                    .fg(rgb(140, 220, 160))
                    .bg(rgb(36, 43, 42))
                    .add_modifier(Modifier::BOLD)
            });

        if virtualize {
            let mut visible_state = ListState::default().with_selected(
                self.list_state
                    .selected()
                    .filter(|index| visible.contains(index))
                    .map(|index| index - visible.start),
            );
            frame.render_stateful_widget(list, area, &mut visible_state);
            if inner_height > 0 && area.width > 2 {
                *self.list_state.offset_mut() = visible.start + visible_state.offset();
            }
        } else {
            frame.render_stateful_widget(list, area, &mut self.list_state);
        }

        // Draw the scrollbar inside the right border, after the list has updated
        // its scroll offset for this frame. Translate the first-visible item index
        // to a rendered-row offset so the thumb tracks long, multi-line items.
        if show_scrollbar && area.width > 2 {
            let offset_item = self.list_state.offset().min(item_heights.len());
            let row_offset: usize = item_heights[..offset_item].iter().sum();
            let scrollbar_area = Rect {
                x: area.x + area.width.saturating_sub(1),
                y: area.y + 1,
                width: 1,
                height: area.height.saturating_sub(2),
            };
            super::super::ui::render_native_scrollbar(
                frame,
                scrollbar_area,
                row_offset,
                total_item_rows,
                inner_height,
                self.focus == PaneFocus::Sessions,
            );
        }
    }
}
