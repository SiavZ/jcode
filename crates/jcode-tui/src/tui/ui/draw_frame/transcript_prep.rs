// Purpose: Prepare the transcript at the width its scrollbar decision allows, and pick the diagram aspect ratio.
// Invariants: A steady frame prepares one width. The second width is prepared only when the scrollbar may appear or disappear.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/ui/draw_frame/transcript_prep.rs
// ├── crates/jcode-tui-mermaid/src/geometry.rs
// ├── crates/jcode-tui-messages/src/prepared.rs
// ├── crates/jcode-tui/src/tui/render_state.rs
// ├── crates/jcode-tui/src/tui/ui/overflow.rs
// ├── crates/jcode-tui/src/tui/ui/render_metrics.rs
// ├── crates/jcode-tui/src/tui/ui_diagram_pane.rs
// ├── crates/jcode-tui/src/tui/ui_frame_metrics/perf_stats.rs
// ├── crates/jcode-tui/src/tui/ui_interactive_state.rs
// ├── external: ratatui [runtime]
// └── external: std [runtime]
use super::*;
use crate::tui::ui::diagram_pane::pinned_diagram_preferred_aspect_ratio;

/// The prepared transcript and the scrollbar decision it was wrapped for.
pub(super) struct TranscriptPrep {
    pub(super) prepared: Arc<PreparedChatFrame>,
    pub(super) chat_scrollbar_visible: bool,
    pub(super) initial_content_height: usize,
}

/// Pick the aspect ratio transcript diagrams are rendered for.
pub(super) fn transcript_mermaid_aspect(
    panes: &PaneLayout,
    wide_prepare_width: u16,
) -> Option<f32> {
    let PaneLayout {
        pane_position,
        chat_area,
        diagram_area,
        ..
    } = *panes;
    let pinned_mermaid_aspect_ratio =
        diagram_area.and_then(|area| pinned_diagram_preferred_aspect_ratio(area, pane_position));
    let aspect_start = Instant::now();
    // Aspect-ratio goal for transcript mermaid renders (deferred and
    // synchronous): the pinned pane's aspect wins when the pane is open so
    // inline and pane share one cached PNG; otherwise a terminal-friendly
    // inline goal keeps diagrams within a readable-height budget. Best-effort:
    // falls back to None (today's 4:3 sizing) when font geometry is unknown.
    let transcript_mermaid_aspect_ratio = mermaid::transcript_preferred_aspect_ratio(
        pinned_mermaid_aspect_ratio,
        wide_prepare_width,
        chat_area.height,
    );
    note_prep_aspect(aspect_start.elapsed());
    transcript_mermaid_aspect_ratio
}

/// Prepare the transcript at the width its scrollbar decision allows.
pub(super) fn prepare_transcript(
    app: &dyn TuiState,
    chat_area: Rect,
    wide_prepare_width: u16,
    narrow_prepare_width: u16,
    fixed_height: u16,
    prepare_at: impl Fn(u16) -> Arc<PreparedChatFrame>,
) -> TranscriptPrep {
    let available_height = chat_area.height;
    let overflows = |prepared: &PreparedChatFrame| {
        interactive_state::transcript_overflows(prepared, fixed_height, available_height)
    };

    // Resolving native-scrollbar overflow can require wrapping the transcript at
    // two different widths (the wide layout, and one column narrower to reserve a
    // scrollbar column). Preparing both every frame doubles the most expensive work
    // and thrashes the prep caches on long transcripts during streaming. Use the
    // previous frame's scrollbar decision as hysteresis so the steady state only
    // prepares a single width; the second width is only built at a visibility
    // transition. This is safe because narrow wraps at least as much as wide, so
    // "narrow fits" implies "wide fits".
    let scrollbar_enabled = app.chat_native_scrollbar() && chat_area.width > 1;
    let initial_content_height;
    let (prepared, chat_scrollbar_visible) = if !scrollbar_enabled {
        let prepared_wide = prepare_at(wide_prepare_width);
        initial_content_height = prepared_wide.total_wrapped_lines().max(1);
        (prepared_wide, false)
    } else if last_chat_scrollbar_visible()
        || transcript_definitely_overflows(
            app.display_messages(),
            available_height.saturating_sub(fixed_height) as usize,
        )
    {
        // Prior visibility or the source-row lower bound suggests starting
        // narrow. Still check the actual layout before keeping the scrollbar.
        let prepared_narrow = prepare_at(narrow_prepare_width);
        initial_content_height = prepared_narrow.total_wrapped_lines().max(1);
        if overflows(&prepared_narrow) {
            (prepared_narrow, true)
        } else {
            // Content shrank enough to fit even at the narrower width, so the wide
            // layout (which wraps no more) also fits: drop the scrollbar.
            (prepare_at(wide_prepare_width), false)
        }
    } else {
        // No scrollbar last frame: prepare the wide layout first. Only when it
        // overflows do we evaluate the narrow layout to decide on the scrollbar.
        let prepared_wide = prepare_at(wide_prepare_width);
        initial_content_height = prepared_wide.total_wrapped_lines().max(1);
        if !overflows(&prepared_wide) {
            (prepared_wide, false)
        } else {
            let prepared_narrow = prepare_at(narrow_prepare_width);
            if overflows(&prepared_narrow) {
                (prepared_narrow, true)
            } else {
                // Reserving a scrollbar column changed the wrapped content enough to
                // make it fit. Prefer the wide layout without the native scrollbar so
                // the UI does not oscillate between two self-contradictory states
                // across consecutive frames.
                (prepared_wide, false)
            }
        }
    };
    TranscriptPrep {
        prepared,
        chat_scrollbar_visible,
        initial_content_height,
    }
}
