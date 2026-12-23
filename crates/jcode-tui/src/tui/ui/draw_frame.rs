// Purpose: Draw one frame of the chat screen by running the layout, preparation, drawing and measurement stages in order.
// Invariants: Stages keep their order. A secondary render leaves the live click areas and frame statistics alone.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/ui/draw_frame.rs
// ├── crates/jcode-tui-mermaid/src/render_profile.rs
// ├── crates/jcode-tui-render/src/chrome.rs
// ├── crates/jcode-tui-visual-debug/src/capture.rs
// ├── crates/jcode-tui-visual-debug/src/lib.rs
// ├── crates/jcode-tui/src/tui/info_widget_selection.rs
// ├── crates/jcode-tui/src/tui/render_state.rs
// ├── crates/jcode-tui/src/tui/ui.rs
// ├── crates/jcode-tui/src/tui/ui/copy_viewport.rs
// ├── crates/jcode-tui/src/tui/ui/draw_frame/capture.rs
// ├── crates/jcode-tui/src/tui/ui/draw_frame/chrome_rows.rs
// ├── crates/jcode-tui/src/tui/ui/draw_frame/full_screen.rs
// ├── crates/jcode-tui/src/tui/ui/draw_frame/info_dock.rs
// ├── crates/jcode-tui/src/tui/ui/draw_frame/input_rows.rs
// ├── crates/jcode-tui/src/tui/ui/draw_frame/pane_layout.rs
// ├── crates/jcode-tui/src/tui/ui/draw_frame/row_layout.rs
// ├── crates/jcode-tui/src/tui/ui/draw_frame/transcript_pane.rs
// ├── crates/jcode-tui/src/tui/ui/draw_frame/transcript_prep.rs
// ├── crates/jcode-tui/src/tui/ui/draw_frame/widget_pass.rs
// ├── crates/jcode-tui/src/tui/ui/last_frame.rs
// ├── crates/jcode-tui/src/tui/ui/render_metrics.rs
// ├── crates/jcode-tui/src/tui/ui/secondary_render.rs
// ├── crates/jcode-tui/src/tui/ui_frame_metrics.rs
// ├── crates/jcode-tui/src/tui/ui_frame_metrics/perf_stats.rs
// ├── crates/jcode-tui/src/tui/ui_frame_metrics/resources.rs
// ├── crates/jcode-tui/src/tui/ui_input/command_overlays.rs
// ├── crates/jcode-tui/src/tui/ui_overlays.rs
// ├── crates/jcode-tui/src/tui/ui_panel_image_preview.rs
// ├── crates/jcode-tui/src/tui/ui_prepare.rs
// ├── crates/jcode-tui/src/tui/ui_smoothness.rs
// ├── crates/jcode-tui/src/tui/ui_viewport/chrome.rs
// ├── crates/jcode-tui/src/tui/ui_viewport/pinned_todo_areas.rs
// ├── external: ratatui [runtime]
// └── external: std [runtime]
use super::*;
use crate::tui::visual_debug::RenderTimingCapture;

#[path = "draw_frame/capture.rs"]
mod capture;
#[path = "draw_frame/chrome_rows.rs"]
mod chrome_rows;
#[path = "draw_frame/full_screen.rs"]
mod full_screen;
#[path = "draw_frame/info_dock.rs"]
mod info_dock;
#[path = "draw_frame/input_rows.rs"]
mod input_rows;
#[path = "draw_frame/pane_layout.rs"]
mod pane_layout;
#[path = "draw_frame/row_layout.rs"]
mod row_layout;
#[path = "draw_frame/transcript_pane.rs"]
mod transcript_pane;
#[path = "draw_frame/transcript_prep.rs"]
mod transcript_prep;
#[path = "draw_frame/widget_pass.rs"]
mod widget_pass;
use capture::{
    capture_app_state, capture_image_regions, capture_margins, log_slow_frame, record_frame_capture,
};
use chrome_rows::{ChromeRows, draw_chrome_rows, measure_chrome_rows};
use full_screen::draw_full_screen_overlay;
use info_dock::{draw_info_dock, reserve_info_dock};
use input_rows::measure_input_rows;
use pane_layout::{draw_side_surfaces, split_panes};
use row_layout::{
    RowHeights, cloud_card_stack_height, reserve_pinned_todo_band, split_chat_rows,
    split_composer_row,
};
use transcript_pane::{TranscriptPane, draw_onboarding_takeover, draw_transcript_pane};
use transcript_prep::{prepare_transcript, transcript_mermaid_aspect};
use widget_pass::{WidgetPass, draw_info_widgets, skip_info_widgets};

use input_rows::InputRows;
use pane_layout::PaneLayout;
use transcript_prep::TranscriptPrep;

pub(super) fn draw_inner(frame: &mut Frame, app: &dyn TuiState) {
    let secondary = secondary_render_active();
    if !secondary {
        panel_image_preview::clear_regions();
        // `draw_messages` republishes the pill rect when it draws one; frames that
        // skip the chat viewport (overlays, swarm page, collapsed clear) must not
        // leave a stale clickable rect behind.
        viewport::set_jump_to_bottom_area(None);
        // Only a TODO card drawn in this frame may intercept mouse input.
        viewport::clear_pinned_todo_click_areas();
    }
    let area = frame.area().intersection(*frame.buffer_mut().area());
    if area.width == 0 || area.height == 0 {
        return;
    }

    let total_start = Instant::now();
    if !secondary {
        reset_frame_perf_stats();
        begin_frame_resource_sample();
        clear_copy_viewport_snapshot();
    }

    // Clear full frame to prevent stale cells from prior layouts.
    // This is critical on macOS terminals where ratatui's diff-based updates
    // can leave outdated content when layout dimensions change between frames
    // (e.g., diagram pane toggling, streaming text clearing, tool calls finishing).
    // Uses Color::Reset (terminal default bg) so text selection highlighting works
    // natively in all terminal emulators.
    clear_area(frame, area);

    if draw_full_screen_overlay(frame, app, area, total_start) {
        return;
    }

    // Initialize visual debug capture if enabled
    let mut debug_capture = if visual_debug::is_enabled() {
        Some(FrameCaptureBuilder::new(area.width, area.height))
    } else {
        None
    };
    let panes = split_panes(app, area);
    let PaneLayout {
        swarm_page_active,
        has_side_panel_content,
        has_file_diff_edits,
        side_panel_fullscreen,
        chat_area,
        diagram_area,
        diff_pane_area,
        ..
    } = panes;
    let rows = measure_input_rows(app, chat_area);
    let InputRows {
        pending_count,
        base_input_height,
        inline_block_height,
        inline_ui_gap_height,
        input_height,
        ..
    } = rows;

    if let Some(ref mut capture) = debug_capture {
        capture.render_order.push("prepare_messages".to_string());
    }
    let prep_start = Instant::now();
    let (dock_data, info_dock_width) = reserve_info_dock(app, &panes);
    let transcript_width = chat_area.width.saturating_sub(info_dock_width);
    let chat_left_inset = left_aligned_content_inset(transcript_width, app.centered_mode());
    let wide_prepare_width = transcript_width.saturating_sub(chat_left_inset);
    let narrow_prepare_width = wide_prepare_width.saturating_sub(1);
    let transcript_mermaid_aspect_ratio = transcript_mermaid_aspect(&panes, wide_prepare_width);
    let prepare_at = |width: u16| {
        let started = Instant::now();
        let prepared =
            mermaid::with_preferred_aspect_ratio(transcript_mermaid_aspect_ratio, || {
                prepare::prepare_messages(app, width, chat_area.height)
            });
        note_prep_prepare_at(started.elapsed());
        prepared
    };

    let onboarding_welcome = app.onboarding_welcome_active();

    if draw_onboarding_takeover(
        frame,
        app,
        chat_area,
        onboarding_welcome,
        total_start,
        prep_start,
    ) {
        return;
    }

    let chrome = measure_chrome_rows(app, chat_area, &rows, onboarding_welcome, swarm_page_active);
    let ChromeRows {
        show_donut,
        donut_height,
        notification_height,
        overscroll_height,
        fixed_height,
        agent_footer_height,
        ..
    } = chrome;
    let available_height = chat_area.height;

    let TranscriptPrep {
        prepared,
        chat_scrollbar_visible,
        initial_content_height,
    } = prepare_transcript(
        app,
        chat_area,
        wide_prepare_width,
        narrow_prepare_width,
        fixed_height,
        prepare_at,
    );
    set_last_chat_scrollbar_visible(chat_scrollbar_visible);
    if let Some(ref mut capture) = debug_capture {
        capture_image_regions(capture, &prepared);
    }
    let prep_elapsed = prep_start.elapsed();
    let clear_start = terminal_clear_start(app, &prepared);
    // The pinned todo band consumes transcript rows too, including in a fresh
    // session. Reserve it before packing the view so the first todo update
    // cannot squeeze the user prompt out of the messages area.
    let pinned_todo_band = reserve_pinned_todo_band(
        app,
        chat_area,
        info_dock_width,
        chat_scrollbar_visible,
        fixed_height,
        agent_footer_height,
    );
    let pinned_band_height = pinned_todo_band.height() as usize;
    // A fresh cloud transcript is short even on a tall terminal. Keep enough
    // packed rows for the cloud card stack instead of hiding directory counts
    // above an otherwise unused lower half of the screen.
    let widget_data_start = Instant::now();
    let widget_data = app.info_widget_data();
    let widget_data_elapsed = widget_data_start.elapsed();
    let cloud_card_height = if app.info_widget_overlays_enabled()
        && widget_data.cloud_info.is_some()
        && chat_area.width >= 120
        && !show_donut
        && !swarm_page_active
        && !side_panel_fullscreen
    {
        cloud_card_stack_height(&widget_data, available_height, fixed_height)
    } else {
        0
    };
    let content_height = prepared
        .total_wrapped_lines()
        .saturating_sub(clear_start.unwrap_or(0))
        .saturating_add(pinned_band_height)
        .max(1)
        .min(u16::MAX as usize) as u16;
    let content_height = content_height.max(cloud_card_height);

    // Terminal-style clear (Ctrl+L): the trailing spacer makes every visible
    // transcript row blank, so a normal bottom-anchored layout would park the
    // status line and numbered prompt at the *bottom* of a screenful of
    // blanks. Collapse the messages area instead, exactly like a terminal
    // after `clear`: the prompt sits at the top and the history is one scroll
    // away. New output expands only the post-clear content. Scrolling up
    // restores the full transcript layout.
    let terminal_clear_collapsed = !swarm_page_active && app.terminal_clear_collapsed();
    let content_height = if terminal_clear_collapsed {
        0
    } else {
        content_height
    };

    // Use packed layout when content fits, scrolling layout otherwise
    let use_packed = terminal_clear_collapsed
        || (!swarm_page_active
            && !side_panel_fullscreen
            && content_height.saturating_add(fixed_height) <= available_height);

    let chunks = split_chat_rows(
        chat_area,
        use_packed,
        RowHeights {
            // Exact height; 0 when terminal-cleared.
            messages: if terminal_clear_collapsed {
                0
            } else {
                content_height.max(1)
            },
            notification: notification_height,
            inline_block: inline_block_height,
            inline_ui_gap: inline_ui_gap_height,
            input: input_height,
            agent_footer: agent_footer_height,
            overscroll: overscroll_height,
            donut: donut_height,
        },
    );
    let (input_area, queue_area) = split_composer_row(chunks[7], &rows);
    record_status_area(chunks[3]);

    // Capture layout info for visual debug
    if let Some(ref mut capture) = debug_capture {
        capture.layout.use_packed = use_packed;
        capture.layout.estimated_content_height = content_height as usize;
        capture.layout.messages_area = Some(chunks[0].into());
        if queue_area.height > 0 {
            capture.layout.queued_area = Some(queue_area.into());
        }
        capture.layout.status_area = Some(chunks[3].into());
        capture.layout.input_area = Some(input_area.into());
        capture.layout.input_lines_raw = app.input().lines().count().max(1);
        capture.layout.input_lines_wrapped = base_input_height as usize;

        capture_app_state(capture, app, &panes, pending_count);
    }

    if let Some(ref mut capture) = debug_capture {
        capture.render_order.push("draw_messages".to_string());
    }
    let draw_start = Instant::now();

    // Messages area is chunks[0] within the chat column (already excludes diagram).
    let messages_area = chunks[0];
    let diff_pane_area = if side_panel_fullscreen {
        Some(messages_area)
    } else {
        diff_pane_area
    };
    note_chat_layout(ChatLayoutMetrics {
        chat_area,
        messages_area,
        initial_content_height,
        content_height: content_height as usize,
        chat_scrollbar_visible,
        use_packed_layout: use_packed,
        has_side_panel_content,
        has_file_diff_edits,
    });

    if let Some(ref mut capture) = debug_capture {
        capture.layout.messages_area = Some(messages_area.into());
        capture.layout.diagram_area = diagram_area.map(|r| r.into());
    }
    record_layout_snapshot(
        messages_area,
        diagram_area,
        diff_pane_area,
        Some(input_area),
    );

    let (margins, chat_scrollbar) = draw_transcript_pane(
        frame,
        app,
        TranscriptPane {
            messages_area,
            info_dock_width,
            chat_scrollbar_visible,
            onboarding_welcome,
            swarm_page_active,
            terminal_clear_collapsed,
            side_panel_fullscreen,
        },
        &prepared,
        pinned_todo_band,
    );

    draw_info_dock(
        frame,
        chat_area,
        chunks[3].y,
        dock_data.as_ref(),
        info_dock_width,
        show_donut,
    );

    draw_side_surfaces(
        frame,
        app,
        &panes,
        diff_pane_area,
        prepared.as_ref(),
        debug_capture.as_mut(),
    );

    let messages_draw = draw_start.elapsed();

    if let Some(ref mut capture) = debug_capture {
        capture_margins(capture, &margins);
    }
    let chrome_start = Instant::now();
    draw_chrome_rows(
        frame,
        app,
        &chunks,
        (input_area, queue_area),
        rows,
        chrome,
        &mut debug_capture,
    );
    let chrome_elapsed = chrome_start.elapsed();

    // Draw info widget overlays (skip during idle animation - they look out of place)
    let mut widget_render_ms: Option<f32> = None;
    let mut placements: Vec<info_widget::WidgetPlacement> = Vec::new();
    if app.info_widget_overlays_enabled()
        && info_dock_width == 0
        && !widget_data.is_empty()
        && !show_donut
        && !swarm_page_active
        && !side_panel_fullscreen
    {
        let widget_render;
        (placements, widget_render) = draw_info_widgets(
            frame,
            WidgetPass {
                area,
                messages_area,
                diagram_area,
                margins: &margins,
                widget_data: &widget_data,
                chat_scrollbar,
            },
            debug_capture.as_mut(),
        );
        widget_render_ms = Some(widget_render);
    } else {
        skip_info_widgets(&widget_data, debug_capture.as_mut());
    }

    if visual_debug::overlay_enabled() {
        overlays::draw_debug_overlay(frame, &placements, &chunks);
    }

    // Command-suggestion popover: a late overlay pass so the palette floats
    // over existing rows (blank space, pinned footer, or the transcript tail)
    // instead of reserving layout height and shoving everything around.
    input_ui::draw_command_suggestions_overlay(frame, app, input_area);

    // Ctrl+R reverse prompt-history search overlay (drawn after the command
    // palette so it wins when both could be visible).
    input_ui::draw_prompt_history_search_overlay(frame, app, input_area);

    // Observe the rendered messages area for the anchor-stability (smoothness)
    // report. Runs on the final buffer so it sees exactly what the user sees.
    smoothness::observe_frame(
        frame.buffer_mut(),
        messages_area,
        app.scroll_offset(),
        !app.auto_scroll_paused(),
    );

    log_slow_frame(
        total_start.elapsed(),
        prep_elapsed,
        messages_draw,
        chrome_elapsed,
        widget_data_elapsed,
        widget_render_ms,
    );

    // Record the frame capture if enabled
    if let Some(capture) = debug_capture {
        let total_draw = draw_start.elapsed();
        let render_timing = RenderTimingCapture {
            prepare_ms: prep_elapsed.as_secs_f32() * 1000.0,
            draw_ms: total_draw.as_secs_f32() * 1000.0,
            total_ms: total_start.elapsed().as_secs_f32() * 1000.0,
            messages_ms: Some(messages_draw.as_secs_f32() * 1000.0),
            widgets_ms: widget_render_ms,
        };
        record_frame_capture(capture, render_timing);
    }

    finalize_frame_metrics(
        app,
        total_start,
        prep_elapsed,
        draw_start.elapsed(),
        Some(messages_draw.as_secs_f64() * 1000.0),
    );
}
