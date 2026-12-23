// Purpose: Draw the visible part of the prepared transcript and publish its scroll and copy geometry.
// Invariants: Stages run in a fixed order, and only visible rows are copied.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/ui_viewport.rs
// ├── crates/jcode-app-core/src/perf.rs
// ├── crates/jcode-base/src/config.rs
// ├── crates/jcode-tui-messages/src/prepared.rs
// ├── crates/jcode-tui-render/src/chrome.rs
// ├── crates/jcode-tui/src/tui/app/client_observation.rs
// ├── crates/jcode-tui/src/tui/info_widget_layout_geometry.rs
// ├── crates/jcode-tui/src/tui/info_widget_state.rs
// ├── crates/jcode-tui/src/tui/render_state.rs
// ├── crates/jcode-tui/src/tui/ui/copy_snapshots.rs
// ├── crates/jcode-tui/src/tui/ui/idle_caches.rs
// ├── crates/jcode-tui/src/tui/ui/last_frame.rs
// ├── crates/jcode-tui/src/tui/ui/native_scrollbar.rs
// ├── crates/jcode-tui/src/tui/ui/render_metrics.rs
// ├── crates/jcode-tui/src/tui/ui/secondary_render.rs
// ├── crates/jcode-tui/src/tui/ui_file_diff.rs
// ├── crates/jcode-tui/src/tui/ui_frame_metrics/perf_stats.rs
// ├── crates/jcode-tui/src/tui/ui_prepare/active_tools.rs
// ├── crates/jcode-tui/src/tui/ui_prompt_animation.rs
// ├── crates/jcode-tui/src/tui/ui_viewport/badges.rs
// ├── crates/jcode-tui/src/tui/ui_viewport/chrome.rs
// ├── crates/jcode-tui/src/tui/ui_viewport/images.rs
// ├── crates/jcode-tui/src/tui/ui_viewport/line_effects.rs
// ├── crates/jcode-tui/src/tui/ui_viewport/pinned_todo_areas.rs
// ├── crates/jcode-tui/src/tui/ui_viewport/prompt_preview.rs
// ├── crates/jcode-tui/src/tui/ui_viewport/tail_scroll.rs
// ├── crates/jcode-tui/src/tui/ui_viewport/visible_transcript.rs
// ├── crates/jcode-tui/src/tui/ui_viewport_copy_badge_layout.rs
// ├── crates/jcode-tui/src/tui/ui_viewport_margins.rs
// ├── crates/jcode-tui/src/tui/ui_viewport_tests.rs
// ├── crates/jcode-tui/src/tui/ui_viewport_text.rs
// ├── crates/jcode-tui/src/tui/ui_viewport_todo_band.rs
// ├── crates/jcode-tui/src/tui/ui_viewport_todo_margins.rs
// ├── external: ratatui [runtime]
// ├── external: std [runtime]
// └── external: unicode-width [runtime]
#[path = "ui_viewport_copy_badge_layout.rs"]
mod copy_badge_layout;
#[cfg(test)]
use copy_badge_layout::copy_badge_shortcut_width;
pub(crate) use copy_badge_layout::{
    copy_badge_reserved_width, expand_badge_reserved_width, pick_copy_badge_line,
    reserve_copy_badge_margins, shortcut_badge_spans,
};

use super::*;
#[path = "ui_viewport_todo_margins.rs"]
mod todo_margins;
pub(crate) use todo_margins::compute_visible_margins;

use std::fmt::Write as _;
use unicode_width::UnicodeWidthStr;

#[path = "ui_viewport/badges.rs"]
mod badges;
#[path = "ui_viewport/chrome.rs"]
mod chrome;
#[path = "ui_viewport/images.rs"]
mod images;
#[path = "ui_viewport/line_effects.rs"]
mod line_effects;
#[path = "ui_viewport/pinned_todo_areas.rs"]
mod pinned_todo_areas;
#[path = "ui_viewport/tail_scroll.rs"]
mod tail_scroll;
#[path = "ui_viewport/visible_transcript.rs"]
mod visible_transcript;
use badges::{assign_copy_badges, draw_copy_badges, draw_expand_badge, mark_active_file_edit};
#[cfg(test)]
use badges::{expand_badge_spans, expand_badge_target_line};
use chrome::{
    draw_jump_to_bottom, draw_lines_above_indicator, draw_prompt_preview, draw_user_prompt_bars,
};
pub(crate) use chrome::{jump_to_bottom_area, set_jump_to_bottom_area};
#[cfg(test)]
use images::handterm_native_latex_cell_symbol;
use images::{draw_visible_images, prefetch_nearby_images};
use line_effects::{
    apply_prompt_entry_animation, blank_image_markers, highlight_chat_selection,
    pulse_new_todo_completion, refresh_visible_todo_ages,
};
use pinned_todo_areas::{PINNED_TODO_LAST_MAX, pinned_todo_scroll, publish_pinned_todo_areas};
pub(crate) use pinned_todo_areas::{
    clear_pinned_todo_click_areas, pinned_todo_card_area, pinned_todo_more_area,
    pinned_todo_scroll_area, reset_pinned_todo_scroll, scroll_pinned_todos,
};
pub(super) use pinned_todo_areas::{interaction_geometry, restore_interaction_geometry};
#[cfg(test)]
pub(crate) use pinned_todo_areas::{
    pinned_todo_band_lines, pinned_todo_band_lines_for_payload,
    publish_pinned_todo_scroll_for_test, set_pinned_todo_card_area_for_test,
    set_pinned_todo_more_area_for_test,
};
use tail_scroll::resolve_viewport_scroll;
#[cfg(test)]
use tail_scroll::{TAIL_CATCHUP_MAX_STEP, resolve_tail_follow_scroll};
use visible_transcript::{VisibleTranscript, visible_margins};

#[cfg(target_os = "macos")]
pub(crate) const COPY_BADGE_ALT_LABEL: &str = "⌥";
#[cfg(not(target_os = "macos"))]
pub(crate) const COPY_BADGE_ALT_LABEL: &str = "Alt";

pub(crate) fn copy_badge_alt_label() -> String {
    let config = crate::config::config();
    copy_badge_alt_label_from_config(&config.display.copy_badge_alt_label)
}

fn lower_bound(values: &[usize], target: usize) -> usize {
    values.partition_point(|&v| v < target)
}

use super::selection_highlight::highlight_line_selection;

#[path = "ui_viewport_text.rs"]
mod viewport_text;
use viewport_text::copy_badge_alt_label_from_config;
pub(crate) use viewport_text::{truncate_line_for_copy_badge, truncate_line_in_place_to_width};

pub(super) fn draw_messages(
    frame: &mut Frame,
    app: &dyn TuiState,
    area: Rect,
    prepared: Arc<PreparedChatFrame>,
    show_native_scrollbar: bool,
    pinned_todo_band: PinnedTodoBand,
) -> (info_widget::Margins, Option<super::NativeScrollbar>) {
    let (render_area, scrollbar_area) =
        super::split_native_scrollbar_area(area, show_native_scrollbar);
    let left_inset = super::left_aligned_content_inset(render_area.width, app.centered_mode());
    let text_render_area = Rect {
        x: render_area.x.saturating_add(left_inset),
        y: render_area.y,
        width: render_area.width.saturating_sub(left_inset),
        height: render_area.height,
    };
    let wrapped_user_indices = &prepared.wrapped_user_indices;
    let clear_start = super::terminal_clear_start(app, &prepared);
    let preview_start = clear_start.map_or(0, |start| {
        prepared
            .wrapped_user_prompt_starts
            .partition_point(|line| *line < start)
    });
    let wrapped_user_prompt_starts = &prepared.wrapped_user_prompt_starts[preview_start..];
    let wrapped_user_prompt_ends = &prepared.wrapped_user_prompt_ends[preview_start..];
    let user_prompt_texts = &prepared.user_prompt_texts[preview_start..];

    let total_lines = prepared.total_wrapped_lines();
    let viewport_height = render_area.height as usize;
    // Reuse the band reserved before packing; a shorter packed area must not
    // recompute the checklist's budget from its own content height.
    let max_scroll = compute_max_scroll_with_prompt_preview(
        total_lines,
        wrapped_user_prompt_starts,
        user_prompt_texts,
        text_render_area,
        pinned_todo_band.height(),
        preview_start + app.compacted_hidden_user_prompts(),
    );

    super::set_last_max_scroll(max_scroll);

    let scroll = resolve_viewport_scroll(
        app,
        &prepared,
        max_scroll,
        total_lines,
        viewport_height,
        clear_start,
    );

    // Publish the resolved geometry so scroll handlers and the anchor-reconcile
    // tick can adopt the exact on-screen position after a prepend.
    super::set_last_total_wrapped_lines(total_lines);
    super::set_last_resolved_chat_scroll(scroll);
    super::set_last_chat_viewport_height(viewport_height);
    // Retain the frame itself: it is the geometry (per-item row ranges), and
    // handlers outside `draw` resolve anchors against it.
    super::set_last_chat_frame(prepared.clone());

    let prompt_preview_lines = if crate::config::config().display.prompt_preview && scroll > 0 {
        compute_prompt_preview_line_count(
            wrapped_user_prompt_starts,
            user_prompt_texts,
            scroll,
            text_render_area.width,
            preview_start + app.compacted_hidden_user_prompts(),
        )
    } else {
        0u16
    };
    let pinned_todo_area = publish_pinned_todo_areas(
        render_area,
        text_render_area,
        prompt_preview_lines,
        &pinned_todo_band,
    );
    // Total synthetic rows reserved at the top of the viewport (previous-prompt
    // preview first, then the todo band, then transcript content).
    let top_band_lines = prompt_preview_lines
        .saturating_add(pinned_todo_area.height)
        .min(render_area.height);

    let content_area = Rect {
        x: text_render_area.x,
        y: render_area.y.saturating_add(top_band_lines),
        width: text_render_area.width,
        height: render_area.height.saturating_sub(top_band_lines),
    };
    let visible_height = content_area.height as usize;
    let copy_badge_ui = app.copy_badge_ui();
    let copy_badge_now = std::time::Instant::now();
    let expand_feedback_active = copy_badge_ui.expand_feedback_is_active(copy_badge_now);

    let active_file_context = if app.diff_mode().is_file() {
        active_file_diff_context(prepared.as_ref(), scroll, visible_height)
    } else {
        None
    };
    // The expand badge applies in every diff mode: from Off/File it opens the
    // hidden diff in full inline, so resolve the visible edit regardless.
    let active_inline_edit_context =
        active_file_diff_context(prepared.as_ref(), scroll, visible_height);

    let visible_end = (scroll + visible_height).min(total_lines);
    let view = VisibleTranscript {
        app,
        prepared: &prepared,
        render_area,
        text_render_area,
        content_area,
        top_band_lines,
        scroll,
        max_scroll,
        visible_end,
        show_native_scrollbar,
        preview_start,
        wrapped_user_prompt_starts,
        wrapped_user_prompt_ends,
        user_prompt_texts,
    };
    if !super::secondary_render_active() && content_area.width > 0 {
        crate::tui::app::client_observation::note_viewport(
            &prepared.header_rows,
            scroll..visible_end,
        );
    }
    let visible_user_start = lower_bound(wrapped_user_indices, scroll);
    let visible_user_end = lower_bound(wrapped_user_indices, visible_end);
    let visible_user_indices: Vec<usize> = wrapped_user_indices
        [visible_user_start..visible_user_end]
        .iter()
        .map(|idx| idx.saturating_sub(scroll))
        .collect();

    let mut visible_lines = prepared.materialize_line_slice(scroll, visible_end);
    let stability_hash = super::frame_metrics::viewport_stability_hash(
        &visible_lines,
        &visible_user_indices,
        content_area.width,
        top_band_lines,
    );
    let visible_streaming_hash =
        if prepared.visible_intersects_section(PreparedSectionKind::Streaming, scroll, visible_end)
        {
            super::hash_text_for_cache(app.streaming_text())
        } else {
            0
        };
    let visible_batch_progress_hash = if prepared.visible_intersects_section(
        PreparedSectionKind::BatchProgress,
        scroll,
        visible_end,
    ) {
        super::prepare::active_batch_progress_hash(app)
    } else {
        0
    };
    let content_margins = compute_visible_margins(
        &visible_lines,
        &visible_user_indices,
        content_area,
        app.centered_mode(),
    );
    let mut margins = visible_margins(&view, &content_margins, viewport_height);

    record_copy_viewport_frame_snapshot(
        prepared.clone(),
        scroll,
        visible_end,
        content_area,
        &content_margins.left_widths,
    );

    let (visible_copy_targets, badge_assignments) = assign_copy_badges(
        &view,
        &visible_lines,
        &mut margins,
        &copy_badge_ui,
        copy_badge_now,
    );
    super::frame_metrics::note_viewport_metrics(super::frame_metrics::ViewportMetrics {
        scroll,
        visible_end,
        visible_lines: visible_lines.len(),
        total_wrapped_lines: total_lines,
        prompt_preview_lines: top_band_lines,
        visible_user_prompts: visible_user_indices.len(),
        visible_copy_targets: badge_assignments.len(),
        content_width: content_area.width,
        stability_hash,
        visible_streaming_hash,
        visible_batch_progress_hash,
    });

    let now_ms = app.now_millis();
    let policy = crate::perf::tui_policy();
    let prompt_anim_enabled = crate::config::config().display.prompt_entry_animation
        && policy.enable_decorative_animations
        && policy.tier.prompt_entry_animation_enabled();
    if prompt_anim_enabled {
        update_prompt_entry_animation(wrapped_user_prompt_starts, scroll, visible_end, now_ms);
    } else {
        record_prompt_viewport(scroll, visible_end);
    }

    let active_prompt_anim = if prompt_anim_enabled {
        active_prompt_entry_animation(now_ms)
    } else {
        None
    };

    if visible_lines.len() < visible_height {
        visible_lines.extend(std::iter::repeat_n(
            Line::from(""),
            visible_height - visible_lines.len(),
        ));
    }

    clear_area(frame, area);

    if let Some(anim) = active_prompt_anim {
        apply_prompt_entry_animation(&mut visible_lines, &view, anim, now_ms);
    }

    refresh_visible_todo_ages(&mut visible_lines, &view, area, now_ms);
    pulse_new_todo_completion(
        &mut visible_lines,
        &view,
        policy.enable_decorative_animations,
        now_ms,
    );

    if let Some(active) = &active_file_context {
        mark_active_file_edit(&mut visible_lines, &view, active);
    }

    draw_expand_badge(
        &mut visible_lines,
        &mut margins,
        &view,
        &active_inline_edit_context,
        &copy_badge_ui,
        copy_badge_now,
        expand_feedback_active,
    );
    draw_copy_badges(
        &mut visible_lines,
        &view,
        badge_assignments,
        visible_copy_targets,
        &copy_badge_ui,
        copy_badge_now,
    );

    highlight_chat_selection(&mut visible_lines, &view);
    blank_image_markers(&mut visible_lines, &view);

    frame.render_widget(Paragraph::new(visible_lines), content_area);

    draw_visible_images(frame, &view);
    prefetch_nearby_images(&view);

    draw_user_prompt_bars(
        frame,
        &view,
        &wrapped_user_indices[visible_user_start..visible_user_end],
    );
    draw_lines_above_indicator(frame, &view);

    if !pinned_todo_area.is_empty() {
        clear_area(frame, pinned_todo_area);
        render_pinned_todo_band(frame, pinned_todo_area, pinned_todo_band);
    }

    draw_prompt_preview(frame, &view);
    draw_jump_to_bottom(frame, &view, &mut margins);

    let chat_scrollbar = scrollbar_area.map(|area| super::NativeScrollbar {
        area,
        scroll,
        total_lines,
        visible_height,
        focused: false,
    });
    if let Some(scrollbar) = chat_scrollbar {
        scrollbar.render(frame);
    }

    // Derive the dock-gating "reliable" width profile for *new* info widgets:
    // the intersection of a small look-ahead windowed minimum (so a fresh widget
    // won't be covered by a wide line one scroll line later) and the settlement
    // profile (only transcript lines whose negative space has stopped changing
    // may host a new widget - never the streaming tail or a re-rendering
    // region). Pinned residents still size to the instantaneous widths.
    margins.right_reliable = windowed_min(&margins.right_widths, INFO_WIDGET_LOOKAHEAD_ROWS);
    if margins.centered {
        margins.left_reliable = windowed_min(&margins.left_widths, INFO_WIDGET_LOOKAHEAD_ROWS);
    }
    info_widget::apply_settlement(&mut margins, content_area.width);

    (margins, chat_scrollbar)
}

#[path = "ui_viewport_margins.rs"]
mod viewport_margins;
pub(super) use viewport_margins::{INFO_WIDGET_LOOKAHEAD_ROWS, windowed_min};

#[path = "ui_viewport_todo_band.rs"]
mod todo_band;
pub(super) use todo_band::PinnedTodoBand;
pub(crate) use todo_band::pinned_todo_band;
#[cfg(test)]
use todo_band::pinned_todo_band_for_payload;
use todo_band::render_pinned_todo_band;

/// The same previous-prompt band for live sessions and resume previews. Work on
/// bounded head/tail graphemes instead of allocating every character in a prompt.
#[path = "ui_viewport/prompt_preview.rs"]
mod prompt_preview;
pub(crate) use prompt_preview::EXPANDED_PROMPT_PREVIEW_COUNT;
use prompt_preview::compute_max_scroll_with_prompt_preview;
use prompt_preview::compute_prompt_preview_line_count;
use prompt_preview::expanded_prompt_preview_items;
pub(crate) use prompt_preview::prompt_history_expanded;
pub(crate) use prompt_preview::prompt_preview_lines;
pub(crate) use prompt_preview::toggle_prompt_history_expanded;

#[cfg(test)]
#[path = "ui_viewport_tests.rs"]
mod tests;
