// Purpose: Draw the overlay that replaces the whole frame and finish the frame metrics for it.
// Invariants: The first open overlay wins and nothing else is drawn in that frame.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/ui/draw_frame/full_screen.rs
// ├── crates/jcode-tui/src/tui/render_state.rs
// ├── crates/jcode-tui/src/tui/ui_frame_metrics.rs
// ├── crates/jcode-tui/src/tui/ui_overlays.rs
// ├── crates/jcode-tui/src/tui/ui_overlays/help.rs
// ├── crates/jcode-tui/src/tui/ui_panel_image_preview.rs
// ├── external: ratatui [runtime]
// └── external: std [runtime]
use super::*;

/// Draw the overlay that replaces the whole frame, if one is open. Returns
/// whether the frame is finished.
pub(super) fn draw_full_screen_overlay(
    frame: &mut Frame,
    app: &dyn TuiState,
    area: Rect,
    total_start: Instant,
) -> bool {
    if let Some(hash) = app.panel_image_preview() {
        panel_image_preview::draw_preview(frame, area, hash);
        finalize_frame_metrics(
            app,
            total_start,
            Duration::ZERO,
            total_start.elapsed(),
            None,
        );
        return true;
    }

    if let Some(overlay) = app.commit_log_overlay() {
        overlays::draw_commit_log_overlay(frame, area, overlay);
        finalize_frame_metrics(
            app,
            total_start,
            Duration::ZERO,
            total_start.elapsed(),
            None,
        );
        return true;
    }

    if let Some(scroll) = app.changelog_scroll() {
        overlays::draw_changelog_overlay(frame, area, scroll, app);
        finalize_frame_metrics(
            app,
            total_start,
            Duration::ZERO,
            total_start.elapsed(),
            None,
        );
        return true;
    }

    if let Some(scroll) = app.help_scroll() {
        overlays::draw_help_overlay(frame, area, scroll, app);
        finalize_frame_metrics(
            app,
            total_start,
            Duration::ZERO,
            total_start.elapsed(),
            None,
        );
        return true;
    }

    if let Some((scroll, content)) = app.model_status_overlay() {
        overlays::draw_model_status_overlay(frame, area, scroll, content);
        finalize_frame_metrics(
            app,
            total_start,
            Duration::ZERO,
            total_start.elapsed(),
            None,
        );
        return true;
    }

    if let Some(picker_cell) = app.session_picker_overlay() {
        let mut picker = picker_cell.borrow_mut();
        picker.render(frame);
        finalize_frame_metrics(
            app,
            total_start,
            Duration::ZERO,
            total_start.elapsed(),
            None,
        );
        return true;
    }

    if let Some(picker_cell) = app.login_picker_overlay() {
        let mut picker = picker_cell.borrow_mut();
        picker.render(frame);
        finalize_frame_metrics(
            app,
            total_start,
            Duration::ZERO,
            total_start.elapsed(),
            None,
        );
        return true;
    }

    // The `/mcp` and `/skills` dialogs are drawn below the transcript, in
    // place of the input (see `dialog_height`), like Claude Code.

    if let Some(picker_cell) = app.account_picker_overlay() {
        let mut picker = picker_cell.borrow_mut();
        picker.render(frame);
        finalize_frame_metrics(
            app,
            total_start,
            Duration::ZERO,
            total_start.elapsed(),
            None,
        );
        return true;
    }

    false
}
