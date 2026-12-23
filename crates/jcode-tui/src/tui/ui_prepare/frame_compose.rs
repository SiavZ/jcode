// Purpose: Join the header, body, live tool and streaming sections into one prepared frame.
// Invariants: Section order is fixed, and each phase time is reported once per build.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/ui_prepare/frame_compose.rs
// ├── crates/jcode-base/src/config.rs
// ├── crates/jcode-tui-messages/src/prepared.rs
// ├── crates/jcode-tui-render/src/lib.rs
// ├── crates/jcode-tui-style/src/palette.rs
// ├── crates/jcode-tui-style/src/theme.rs
// ├── crates/jcode-tui/src/tui/render_state.rs
// ├── crates/jcode-tui/src/tui/ui_frame_metrics/perf_stats.rs
// ├── crates/jcode-tui/src/tui/ui_header.rs
// ├── crates/jcode-tui/src/tui/ui_inline_image/anchored_items.rs
// ├── crates/jcode-tui/src/tui/ui_inline_image/geometry.rs
// ├── crates/jcode-tui/src/tui/ui_inline_image/sections.rs
// ├── crates/jcode-tui/src/tui/ui_messages/message_kinds.rs
// ├── crates/jcode-tui/src/tui/ui_messages/todo_card.rs
// ├── crates/jcode-tui/src/tui/ui_prepare.rs
// ├── crates/jcode-tui/src/tui/ui_prepare/active_tools.rs
// ├── crates/jcode-tui/src/tui/ui_prepare/body_cached.rs
// ├── crates/jcode-tui/src/tui/ui_prepare/header_cache.rs
// ├── crates/jcode-tui/src/tui/ui_prepare/streaming.rs
// ├── crates/jcode-tui/src/tui/ui_prepare/wrapping.rs
// ├── external: ratatui [runtime]
// └── external: std [runtime]
use super::*;

/// Keep the live header in place across the first prompt. Replay opens at
/// the top, so use only spare rows and never include local release notes.
fn header_padding(
    width: u16,
    height: u16,
    header_lines: usize,
    replay_body: Option<usize>,
) -> Vec<Line<'static>> {
    // Reserve the input chrome and pinned session status line.
    let available = usize::from(height).saturating_sub(5 + header_lines);
    let pad_top = available / 2;
    if let Some(body) = replay_body {
        return if header_lines == 0 {
            Vec::new()
        } else {
            vec![Line::default(); pad_top.min(available.saturating_sub(body))]
        };
    }
    let mut lines: Vec<Line<'static>> = Vec::with_capacity(pad_top);
    if pad_top == 0 {
        return lines;
    }
    // Leave one blank line between the box and the header.
    let box_budget = pad_top.saturating_sub(1);
    let boxed = header::build_updates_box_lines(width, box_budget);
    let blanks = pad_top.saturating_sub(boxed.len() + usize::from(!boxed.is_empty()));
    for _ in 0..blanks {
        lines.push(Line::from(""));
    }
    if !boxed.is_empty() {
        lines.extend(boxed);
        lines.push(Line::from(""));
    }
    debug_assert_eq!(lines.len(), pad_top);
    lines
}

pub(super) fn prepare_messages_inner(
    app: &dyn TuiState,
    width: u16,
    height: u16,
) -> PreparedChatFrame {
    let header_start = Instant::now();
    let (header_prepared, header_height) = prepare_header_cached(app, width);
    let header_ms = header_start.elapsed().as_secs_f64() * 1000.0;

    let body_start = Instant::now();
    let body_prepared = prepare_body_cached(app, width);
    let body_ms = body_start.elapsed().as_secs_f64() * 1000.0;

    // Anchored images render inside the body at their producing message; only
    // images without a resolvable anchor target fall back to this trailing
    // inline section so nothing silently disappears.
    let inline_images_prepared = if app.pin_images() {
        let anchored = super::inline_image_ui::resolve_anchored_items_cached(app);
        let items = anchored.unplaced_items(app.display_messages());
        if items.is_empty() {
            Arc::new(empty_prepared_messages())
        } else {
            let prefix_blank = !body_prepared.wrapped_lines.is_empty();
            Arc::new(super::inline_image_ui::build_section(
                &items,
                width,
                height,
                prefix_blank,
                app.inline_images_visible(),
                &super::inline_image_ui::AppExpandLevels(app),
            ))
        }
    } else {
        Arc::new(empty_prepared_messages())
    };

    let batch_start = Instant::now();
    let has_batch_progress = active_batch_progress(app).is_some() || active_codemode(app).is_some();
    let batch_prefix_blank = has_batch_progress && !body_prepared.wrapped_lines.is_empty();
    let batch_progress_prepared = if has_batch_progress {
        Arc::new(prepare_active_batch_progress(
            app,
            width,
            batch_prefix_blank,
        ))
    } else {
        Arc::new(empty_prepared_messages())
    };
    let batch_ms = batch_start.elapsed().as_secs_f64() * 1000.0;

    let streaming_start = Instant::now();
    // Reasoning traces in `current` mode are anchored display messages inside
    // the body now; no separate retained/collapsing trace section exists.
    let reasoning_prepared = Arc::new(empty_prepared_messages());
    let has_streaming = app.is_processing() && !app.streaming_text().is_empty();
    let stream_prefix_blank = has_streaming
        && !(crate::config::config().display.compact_thinking
            && super::messages::starts_with_reasoning(app.streaming_text()))
        && (!body_prepared.wrapped_lines.is_empty()
            || !batch_progress_prepared.wrapped_lines.is_empty()
            || !reasoning_prepared.wrapped_lines.is_empty());
    let streaming_prepared = if has_streaming {
        Arc::new(prepare_streaming_cached(app, width, stream_prefix_blank))
    } else {
        // The reply was committed or cleared: its wrapped head is dead weight.
        STREAMING_HEAD_WRAP.with(|cache| {
            if cache.borrow().is_some() {
                *cache.borrow_mut() = None;
            }
        });
        Arc::new(empty_prepared_messages())
    };
    let streaming_ms = streaming_start.elapsed().as_secs_f64() * 1000.0;

    let compose_start = Instant::now();
    let replay_body = app.is_replay().then(|| {
        body_prepared.wrapped_lines.len()
            + inline_images_prepared.wrapped_lines.len()
            + batch_progress_prepared.wrapped_lines.len()
            + streaming_prepared.wrapped_lines.len()
    });
    let padding = header_padding(
        width,
        height,
        header_prepared.wrapped_lines.len(),
        replay_body,
    );
    let pad_top = padding.len();
    let is_initial_empty = app.onboarding_preview_mode()
        || (app.display_messages().is_empty()
            && !app.is_processing()
            && app.streaming_text().is_empty());

    if is_initial_empty {
        let suggestions = app.suggestion_prompts();
        let is_centered = app.centered_mode();
        let suggestion_align = if is_centered {
            ratatui::layout::Alignment::Center
        } else {
            ratatui::layout::Alignment::Left
        };
        let mut wrapped_lines = header_prepared.wrapped_lines.clone();

        if !suggestions.is_empty() {
            wrapped_lines.push(Line::from(""));
            for (i, (label, prompt)) in suggestions.iter().enumerate() {
                let is_login = prompt.starts_with('/');
                let pad = if is_centered { "" } else { "  " };
                let spans = if is_login {
                    vec![
                        Span::styled(
                            format!("{}{} ", pad, label),
                            Style::default()
                                .fg(rgb(138, 180, 248))
                                .add_modifier(Modifier::BOLD),
                        ),
                        Span::styled(
                            format!("(type {})", prompt),
                            Style::default().fg(dim_color()),
                        ),
                    ]
                } else {
                    vec![
                        Span::styled(
                            format!("{}[{}] ", pad, i + 1),
                            Style::default().fg(rgb(138, 180, 248)),
                        ),
                        Span::styled(label.clone(), Style::default().fg(rgb(200, 200, 200))),
                    ]
                };
                wrapped_lines.push(Line::from(spans).alignment(suggestion_align));
            }
            if suggestions.len() > 1 {
                wrapped_lines.push(Line::from(""));
                wrapped_lines.push(
                    Line::from(Span::styled(
                        format!(
                            "{}Press 1-{} or type anything to start",
                            if is_centered { "" } else { "  " },
                            suggestions.len()
                        ),
                        Style::default().fg(dim_color()),
                    ))
                    .alignment(suggestion_align),
                );
            }
        }

        let mut centered = padding;
        centered.reserve(wrapped_lines.len());
        centered.extend(wrapped_lines);
        let wrapped_lines = centered;
        let wrapped_line_count = wrapped_lines.len();
        let wrapped_plain_lines = Arc::new(wrapped_lines.iter().map(ui::line_plain_text).collect());
        let prepared = Arc::new(PreparedMessages {
            wrapped_lines,
            wrapped_plain_lines,
            wrapped_copy_offsets: Arc::new(vec![0; wrapped_line_count]),
            raw_plain_lines: Arc::new(Vec::new()),
            wrapped_line_map: Arc::new(Vec::new()),
            wrapped_user_indices: Vec::new(),
            wrapped_user_prompt_starts: Vec::new(),
            wrapped_user_prompt_ends: Vec::new(),
            user_prompt_texts: Vec::new(),
            image_regions: Vec::new(),
            edit_tool_ranges: Vec::new(),
            copy_targets: Vec::new(),
            message_boundaries: Vec::new(),
            mermaid_pending_epoch: None,
        });
        let mut frame = PreparedChatFrame::from_single(prepared);
        frame.header_rows = pad_top..pad_top + header_height;
        super::frame_metrics::note_full_prep_phase_metrics(
            super::frame_metrics::FullPrepPhaseMetrics {
                header_ms,
                body_ms,
                batch_ms,
                streaming_ms,
                compose_ms: compose_start.elapsed().as_secs_f64() * 1000.0,
            },
        );
        return frame;
    }

    let padded_header = if pad_top > 0 {
        let mut lines = padding;
        lines.reserve(header_prepared.wrapped_lines.len());
        lines.extend(header_prepared.wrapped_lines.iter().cloned());
        let count = lines.len();
        let plain = Arc::new(lines.iter().map(ui::line_plain_text).collect());
        Arc::new(PreparedMessages {
            wrapped_lines: lines,
            wrapped_plain_lines: plain,
            wrapped_copy_offsets: Arc::new(vec![0; count]),
            raw_plain_lines: Arc::new(Vec::new()),
            wrapped_line_map: Arc::new(Vec::new()),
            wrapped_user_indices: Vec::new(),
            wrapped_user_prompt_starts: Vec::new(),
            wrapped_user_prompt_ends: Vec::new(),
            user_prompt_texts: Vec::new(),
            image_regions: Vec::new(),
            edit_tool_ranges: Vec::new(),
            copy_targets: Vec::new(),
            message_boundaries: Vec::new(),
            mermaid_pending_epoch: None,
        })
    } else {
        header_prepared
    };
    let mut frame = PreparedChatFrame::from_sections(vec![
        (PreparedSectionKind::Header, padded_header),
        (PreparedSectionKind::Body, body_prepared),
        (PreparedSectionKind::InlineImages, inline_images_prepared),
        (PreparedSectionKind::BatchProgress, batch_progress_prepared),
        (PreparedSectionKind::Reasoning, reasoning_prepared),
        (PreparedSectionKind::Streaming, streaming_prepared),
        (
            PreparedSectionKind::TodoBlockers,
            Arc::new(prepare_todo_blockers(app, width)),
        ),
    ]);
    frame.header_rows = pad_top..pad_top + header_height;
    super::frame_metrics::note_full_prep_phase_metrics(
        super::frame_metrics::FullPrepPhaseMetrics {
            header_ms,
            body_ms,
            batch_ms,
            streaming_ms,
            compose_ms: compose_start.elapsed().as_secs_f64() * 1000.0,
        },
    );
    frame
}

fn prepare_todo_blockers(app: &dyn TuiState, width: u16) -> PreparedMessages {
    wrap_lines(
        messages::todo_blocker_notes(app.pinned_todos_payload()),
        &[],
        &[],
        &[],
        width,
    )
}
