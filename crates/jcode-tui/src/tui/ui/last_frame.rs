// Purpose: Publish the areas, prepared transcript and prompt window of the frame the renderer last drew.
// Invariants: A secondary render never replaces the live session geometry. Tests keep this state per thread.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/ui/last_frame.rs
// ├── crates/jcode-tui-messages/src/prepared.rs
// ├── crates/jcode-tui/src/tui/render_state.rs
// ├── crates/jcode-tui/src/tui/ui/secondary_render.rs
// ├── external: ratatui [runtime]
// └── external: std [runtime]
use super::*;

#[cfg(test)]
thread_local! {
    pub(super) static TEST_LAST_LAYOUT: RefCell<Option<LayoutSnapshot>> = const { RefCell::new(None) };
    pub(super) static TEST_LAST_CHAT_FRAME: RefCell<Option<Arc<PreparedChatFrame>>> = const { RefCell::new(None) };
    pub(super) static TEST_LAST_STATUS_AREA: RefCell<Option<Rect>> = const { RefCell::new(None) };
    pub(super) static TEST_PROMPT_VIEWPORT_STATE: RefCell<PromptViewportState> = RefCell::new(PromptViewportState::default());
}

#[cfg(not(test))]
static LAST_STATUS_AREA: OnceLock<Mutex<Option<Rect>>> = OnceLock::new();

#[cfg(not(test))]
pub(super) fn last_status_area_state() -> &'static Mutex<Option<Rect>> {
    LAST_STATUS_AREA.get_or_init(|| Mutex::new(None))
}

pub(crate) fn record_status_area(area: Rect) {
    if secondary_render_active() {
        return;
    }
    #[cfg(test)]
    {
        TEST_LAST_STATUS_AREA.with(|snapshot| {
            *snapshot.borrow_mut() = Some(area);
        });
        return;
    }
    #[cfg(not(test))]
    {
        if let Ok(mut snapshot) = last_status_area_state().lock() {
            *snapshot = Some(area);
        }
    }
}

pub(crate) fn last_status_area() -> Option<Rect> {
    #[cfg(test)]
    {
        return TEST_LAST_STATUS_AREA.with(|snapshot| *snapshot.borrow());
    }
    #[cfg(not(test))]
    {
        last_status_area_state()
            .lock()
            .ok()
            .and_then(|snapshot| *snapshot)
    }
}

#[derive(Clone, Copy, Debug)]
pub struct LayoutSnapshot {
    pub messages_area: Rect,
    pub diagram_area: Option<Rect>,
    pub diff_pane_area: Option<Rect>,
    pub input_area: Option<Rect>,
}

#[cfg(not(test))]
static LAST_LAYOUT: OnceLock<Mutex<Option<LayoutSnapshot>>> = OnceLock::new();

/// The prepared transcript frame the renderer last drew. The retained frame
/// *is* the published geometry: it carries per-item row ranges and totals, so
/// handlers outside `draw` can resolve a viewport anchor against it.
#[cfg(not(test))]
static LAST_CHAT_FRAME: OnceLock<Mutex<Option<Arc<PreparedChatFrame>>>> = OnceLock::new();

#[cfg(not(test))]
pub(super) fn last_chat_frame_state() -> &'static Mutex<Option<Arc<PreparedChatFrame>>> {
    LAST_CHAT_FRAME.get_or_init(|| Mutex::new(None))
}

#[cfg(not(test))]
pub(super) fn last_layout_state() -> &'static Mutex<Option<LayoutSnapshot>> {
    LAST_LAYOUT.get_or_init(|| Mutex::new(None))
}

pub fn record_layout_snapshot(
    messages_area: Rect,
    diagram_area: Option<Rect>,
    diff_pane_area: Option<Rect>,
    input_area: Option<Rect>,
) {
    if secondary_render_active() {
        return;
    }
    #[cfg(test)]
    {
        TEST_LAST_LAYOUT.with(|snapshot| {
            *snapshot.borrow_mut() = Some(LayoutSnapshot {
                messages_area,
                diagram_area,
                diff_pane_area,
                input_area,
            });
        });
        return;
    }
    #[cfg(not(test))]
    {
        if let Ok(mut snapshot) = last_layout_state().lock() {
            *snapshot = Some(LayoutSnapshot {
                messages_area,
                diagram_area,
                diff_pane_area,
                input_area,
            });
        }
    }
}

pub fn last_layout_snapshot() -> Option<LayoutSnapshot> {
    #[cfg(test)]
    {
        return TEST_LAST_LAYOUT.with(|snapshot| *snapshot.borrow());
    }
    #[cfg(not(test))]
    {
        last_layout_state()
            .lock()
            .ok()
            .and_then(|snapshot| *snapshot)
    }
}

/// First post-clear line while following the tail. Keep the full prepared
/// transcript for scrollback, copying, and prompt navigation.
pub(super) fn terminal_clear_start(
    app: &dyn TuiState,
    prepared: &PreparedChatFrame,
) -> Option<usize> {
    if app.auto_scroll_paused() || app.pending_history_anchor_lines_from_bottom().is_some() {
        return None;
    }
    let index = app
        .display_messages()
        .iter()
        .rposition(|msg| msg.role == "spacer")?;
    let body = prepared
        .sections
        .iter()
        .find(|section| section.kind == PreparedSectionKind::Body)?;
    let boundary = body.prepared.message_boundaries.get(index)?;
    Some(body.line_start + boundary.wrapped_len)
}

/// Record the prepared transcript frame the renderer just drew.
pub(crate) fn set_last_chat_frame(frame: Arc<PreparedChatFrame>) {
    if secondary_render_active() {
        SECONDARY_FRAME.with(|slot| *slot.borrow_mut() = Some(frame));
        return;
    }
    #[cfg(test)]
    {
        TEST_LAST_CHAT_FRAME.with(|slot| *slot.borrow_mut() = Some(frame));
        return;
    }
    #[cfg(not(test))]
    {
        if let Ok(mut slot) = last_chat_frame_state().lock() {
            *slot = Some(frame);
        }
    }
}

/// The prepared transcript frame the renderer last drew, if any.
// First production consumer lands in epic #1411 phase 4/5a.
#[cfg_attr(not(test), allow(dead_code))]
pub(crate) fn last_chat_frame() -> Option<Arc<PreparedChatFrame>> {
    #[cfg(test)]
    {
        return TEST_LAST_CHAT_FRAME.with(|slot| slot.borrow().clone());
    }
    #[cfg(not(test))]
    {
        last_chat_frame_state()
            .lock()
            .ok()
            .and_then(|slot| slot.clone())
    }
}

#[derive(Clone, Copy)]
pub(super) struct PromptViewportAnimation {
    pub(super) line_idx: usize,
    pub(super) start_ms: u64,
}

#[derive(Clone, Copy, Default)]
pub(super) struct PromptViewportState {
    pub(super) initialized: bool,
    pub(super) last_visible_start: usize,
    pub(super) last_visible_end: usize,
    pub(super) active: Option<PromptViewportAnimation>,
}

pub(super) const PROMPT_ENTRY_ANIMATION_MS: u64 = 450;

#[cfg(not(test))]
static PROMPT_VIEWPORT_STATE: OnceLock<Mutex<PromptViewportState>> = OnceLock::new();

#[cfg(not(test))]
pub(super) fn prompt_viewport_state() -> &'static Mutex<PromptViewportState> {
    PROMPT_VIEWPORT_STATE.get_or_init(|| Mutex::new(PromptViewportState::default()))
}
