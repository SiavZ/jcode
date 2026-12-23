// Purpose: Draw the welcome screen, the swarm page or the transcript in the messages area.
// Invariants: A collapsed clear draws nothing and leaves the last real scroll geometry in place.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/ui/draw_frame/transcript_pane.rs
// ├── crates/jcode-tui-messages/src/prepared.rs
// ├── crates/jcode-tui-render/src/chrome.rs
// ├── crates/jcode-tui-render/src/swarm_gallery/member.rs
// ├── crates/jcode-tui/src/tui/info_widget_layout_geometry.rs
// ├── crates/jcode-tui/src/tui/info_widget_swarm_gallery.rs
// ├── crates/jcode-tui/src/tui/onboarding_views.rs
// ├── crates/jcode-tui/src/tui/render_state.rs
// ├── crates/jcode-tui/src/tui/ui/native_scrollbar.rs
// ├── crates/jcode-tui/src/tui/ui_frame_metrics.rs
// ├── crates/jcode-tui/src/tui/ui_onboarding.rs
// ├── crates/jcode-tui/src/tui/ui_viewport.rs
// ├── crates/jcode-tui/src/tui/ui_viewport_todo_band.rs
// ├── external: ratatui [runtime]
// └── external: std [runtime]
use super::*;

/// What occupies the messages area this frame, and the columns it may use.
pub(super) struct TranscriptPane {
    pub(super) messages_area: Rect,
    pub(super) info_dock_width: u16,
    pub(super) chat_scrollbar_visible: bool,
    pub(super) onboarding_welcome: bool,
    pub(super) swarm_page_active: bool,
    pub(super) terminal_clear_collapsed: bool,
    pub(super) side_panel_fullscreen: bool,
}

/// Draw the welcome screen, the swarm page or the transcript.
pub(super) fn draw_transcript_pane(
    frame: &mut Frame,
    app: &dyn TuiState,
    pane: TranscriptPane,
    prepared: &Arc<PreparedChatFrame>,
    pinned_todo_band: viewport::PinnedTodoBand,
) -> (info_widget::Margins, Option<NativeScrollbar>) {
    let TranscriptPane {
        messages_area,
        info_dock_width,
        chat_scrollbar_visible,
        onboarding_welcome,
        swarm_page_active,
        terminal_clear_collapsed,
        side_panel_fullscreen,
    } = pane;
    let mut chat_scrollbar: Option<NativeScrollbar> = None;
    let margins = if onboarding_welcome {
        onboarding::draw_onboarding_welcome(frame, app, messages_area);
        info_widget::Margins {
            right_widths: Vec::new(),
            left_widths: Vec::new(),
            centered: app.centered_mode(),
            ..Default::default()
        }
    } else if swarm_page_active {
        let members = app.inline_swarm_members();
        let spinner_frame =
            (app.animation_elapsed() * jcode_tui_render::swarm_gallery::STRIP_SPINNER_FPS) as usize;
        let lines = super::info_widget::swarm_gallery::render_swarm_page_lines(
            &members,
            app.swarm_panel_selected(),
            spinner_frame,
            messages_area.width as usize,
            messages_area.height as usize,
        );
        clear_area(frame, messages_area);
        frame.render_widget(Paragraph::new(lines), messages_area);
        info_widget::Margins {
            right_widths: Vec::new(),
            left_widths: Vec::new(),
            centered: false,
            ..Default::default()
        }
    } else if terminal_clear_collapsed || side_panel_fullscreen {
        if side_panel_fullscreen {
            clear_area(frame, messages_area);
        }
        // Collapsed terminal-style clear: the messages chunk is zero-height, so
        // there is nothing to draw. Deliberately skip `draw_messages` so it does
        // not publish a zero-height viewport/max-scroll geometry that the scroll
        // handlers would then resolve against; the last real geometry stays
        // authoritative until the first scroll-up restores the full layout.
        info_widget::Margins {
            right_widths: Vec::new(),
            left_widths: Vec::new(),
            centered: app.centered_mode(),
            ..Default::default()
        }
    } else {
        // With the info dock, the transcript is drawn only in the columns
        // left of it (matching the width it was wrapped to).
        let transcript_area = Rect {
            width: messages_area.width.saturating_sub(info_dock_width),
            ..messages_area
        };
        let (margins, scrollbar) = draw_messages(
            frame,
            app,
            transcript_area,
            prepared.clone(),
            chat_scrollbar_visible,
            pinned_todo_band,
        );
        chat_scrollbar = scrollbar;
        margins
    };
    (margins, chat_scrollbar)
}

/// Draw a guided onboarding phase over the whole chat column. Returns whether
/// the frame is finished.
///
/// The guided onboarding phases (login import, OpenAI prompt, continue prompt)
/// are entirely key-driven and own the whole chat column: they render their own
/// telemetry header, a prominent donut, and the welcome body. Suppress the
/// normal chat chrome (status line, input box, notification, idle hint) so the
/// screen stays focused and the donut gets the full height. The resting
/// Suggestions screen keeps the input box so the user can type to start.
pub(super) fn draw_onboarding_takeover(
    frame: &mut Frame,
    app: &dyn TuiState,
    chat_area: Rect,
    onboarding_welcome: bool,
    total_start: Instant,
    prep_start: Instant,
) -> bool {
    let onboarding_takes_over = onboarding_welcome
        && !matches!(
            app.onboarding_welcome_kind(),
            crate::tui::OnboardingWelcomeKind::Suggestions
        );
    if onboarding_takes_over {
        onboarding::draw_onboarding_welcome(frame, app, chat_area);
        finalize_frame_metrics(
            app,
            total_start,
            prep_start.elapsed(),
            total_start.elapsed(),
            None,
        );
        return true;
    }
    false
}
