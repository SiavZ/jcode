// Purpose: Hold the scroll position and click areas of the pinned todo band and card.
// Invariants: The areas belong to the last frame that drew them and are cleared before the next one. A secondary render never publishes them.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/ui_viewport/pinned_todo_areas.rs
// ├── crates/jcode-base/src/config.rs
// ├── crates/jcode-tui-render/src/lib.rs
// ├── crates/jcode-tui/src/tui/mod.rs
// ├── crates/jcode-tui/src/tui/render_state.rs
// ├── crates/jcode-tui/src/tui/ui/secondary_render.rs
// ├── crates/jcode-tui/src/tui/ui_messages/todo_palette.rs
// ├── crates/jcode-tui/src/tui/ui_viewport_pinned_todo.rs
// ├── crates/jcode-tui/src/tui/ui_viewport_todo_band.rs
// ├── external: ratatui [runtime]
// └── external: std [runtime]
use super::*;

static PINNED_TODO_SCROLL: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
static PINNED_TODO_MAX_SCROLL: std::sync::atomic::AtomicUsize =
    std::sync::atomic::AtomicUsize::new(0);
/// Max scroll computed by the most recent band build. Only the live viewport
/// render publishes it, since layout probes build bands at other heights.
pub(super) static PINNED_TODO_LAST_MAX: std::sync::atomic::AtomicUsize =
    std::sync::atomic::AtomicUsize::new(0);
static PINNED_TODO_BAND_AREA: std::sync::Mutex<Option<Rect>> = std::sync::Mutex::new(None);

pub(super) fn pinned_todo_scroll() -> usize {
    PINNED_TODO_SCROLL.load(std::sync::atomic::Ordering::Relaxed)
}

fn publish_pinned_todo_scroll(band_area: Option<Rect>) {
    if super::secondary_render_active() {
        return;
    }
    let max = PINNED_TODO_LAST_MAX.load(std::sync::atomic::Ordering::Relaxed);
    PINNED_TODO_MAX_SCROLL.store(max, std::sync::atomic::Ordering::Relaxed);
    if pinned_todo_scroll() > max {
        PINNED_TODO_SCROLL.store(max, std::sync::atomic::Ordering::Relaxed);
    }
    set_pinned_todo_band_area(band_area);
}

#[cfg(test)]
pub(crate) fn publish_pinned_todo_scroll_for_test() {
    publish_pinned_todo_scroll(None);
}

/// Scroll the expanded pinned todo band. Returns true when the offset changed.
pub(crate) fn scroll_pinned_todos(delta: isize) -> bool {
    let max = PINNED_TODO_MAX_SCROLL.load(std::sync::atomic::Ordering::Relaxed);
    let current = pinned_todo_scroll();
    let next = current.saturating_add_signed(delta).min(max);
    PINNED_TODO_SCROLL.store(next, std::sync::atomic::Ordering::Relaxed);
    next != current
}

pub(crate) fn reset_pinned_todo_scroll() {
    PINNED_TODO_SCROLL.store(0, std::sync::atomic::Ordering::Relaxed);
    PINNED_TODO_MAX_SCROLL.store(0, std::sync::atomic::Ordering::Relaxed);
}

fn set_pinned_todo_band_area(area: Option<Rect>) {
    if super::secondary_render_active() {
        return;
    }
    if let Ok(mut current) = PINNED_TODO_BAND_AREA.lock() {
        *current = area;
    }
}

/// Screen rect of the pinned todo band, when it is scrollable (expanded with overflow).
pub(crate) fn pinned_todo_scroll_area() -> Option<Rect> {
    if PINNED_TODO_MAX_SCROLL.load(std::sync::atomic::Ordering::Relaxed) == 0 {
        return None;
    }
    PINNED_TODO_BAND_AREA.lock().ok().and_then(|area| *area)
}

static PINNED_TODO_MORE_AREA: std::sync::Mutex<Option<Rect>> = std::sync::Mutex::new(None);
static PINNED_TODO_CARD_AREA: std::sync::Mutex<Option<Rect>> = std::sync::Mutex::new(None);

pub(in crate::tui::ui) fn set_pinned_todo_more_area(area: Option<Rect>) {
    if super::secondary_render_active() {
        return;
    }
    if let Ok(mut current) = PINNED_TODO_MORE_AREA.lock() {
        *current = area;
    }
}

#[cfg(test)]
pub(crate) fn set_pinned_todo_more_area_for_test(area: Option<Rect>) {
    set_pinned_todo_more_area(area);
}

pub(crate) fn pinned_todo_more_area() -> Option<Rect> {
    *PINNED_TODO_MORE_AREA
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

pub(in crate::tui::ui) fn set_pinned_todo_card_area(area: Option<Rect>) {
    if super::secondary_render_active() {
        return;
    }
    if let Ok(mut current) = PINNED_TODO_CARD_AREA.lock() {
        *current = area;
    }
}

#[cfg(test)]
pub(crate) fn set_pinned_todo_card_area_for_test(area: Option<Rect>) {
    set_pinned_todo_card_area(area);
}

pub(crate) fn clear_pinned_todo_click_areas() {
    set_pinned_todo_more_area(None);
    set_pinned_todo_card_area(None);
}

pub(crate) fn pinned_todo_card_area() -> Option<Rect> {
    *PINNED_TODO_CARD_AREA
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

pub(in crate::tui::ui) fn interaction_geometry() -> (
    Option<Rect>,
    Option<Rect>,
    Option<Rect>,
    usize,
    usize,
    usize,
) {
    use std::sync::atomic::Ordering::Relaxed;
    (
        *PINNED_TODO_BAND_AREA
            .lock()
            .unwrap_or_else(|e| e.into_inner()),
        pinned_todo_more_area(),
        pinned_todo_card_area(),
        PINNED_TODO_SCROLL.load(Relaxed),
        PINNED_TODO_MAX_SCROLL.load(Relaxed),
        PINNED_TODO_LAST_MAX.load(Relaxed),
    )
}

pub(in crate::tui::ui) fn restore_interaction_geometry(
    (band, more, card, scroll, max, last): (
        Option<Rect>,
        Option<Rect>,
        Option<Rect>,
        usize,
        usize,
        usize,
    ),
) {
    use std::sync::atomic::Ordering::Relaxed;
    set_pinned_todo_band_area(band);
    set_pinned_todo_more_area(more);
    set_pinned_todo_card_area(card);
    PINNED_TODO_SCROLL.store(scroll, Relaxed);
    PINNED_TODO_MAX_SCROLL.store(max, Relaxed);
    PINNED_TODO_LAST_MAX.store(last, Relaxed);
}

/// Place the pinned todo band and publish its click and scroll areas.
pub(super) fn publish_pinned_todo_areas(
    render_area: Rect,
    text_render_area: Rect,
    prompt_preview_lines: u16,
    pinned_todo_band: &PinnedTodoBand,
) -> Rect {
    let pinned_todo_area = super::viewport_pinned_todo::clipped_band_area(
        render_area,
        text_render_area,
        prompt_preview_lines,
        usize::from(pinned_todo_band.height()),
    );
    set_pinned_todo_more_area(
        pinned_todo_band
            .more_line
            .filter(|&line| {
                line < pinned_todo_band
                    .card_height()
                    .min(pinned_todo_area.height)
                    .saturating_sub(if pinned_todo_band.framed { 2 } else { 0 })
                    as usize
            })
            .map(|line| Rect {
                x: pinned_todo_area
                    .x
                    .saturating_add(if pinned_todo_band.framed { 2 } else { 0 }),
                y: pinned_todo_area
                    .y
                    .saturating_add(u16::from(pinned_todo_band.framed))
                    .saturating_add(line as u16),
                width: pinned_todo_area
                    .width
                    .saturating_sub(if pinned_todo_band.framed { 4 } else { 0 }),
                height: 1,
            }),
    );
    let card_height = pinned_todo_band.card_height().min(pinned_todo_area.height);
    set_pinned_todo_card_area((card_height > 0).then_some(Rect {
        height: card_height,
        ..pinned_todo_area
    }));
    publish_pinned_todo_scroll((card_height > 0).then_some(Rect {
        height: card_height,
        ..pinned_todo_area
    }));
    pinned_todo_area
}

#[cfg(test)]
pub(crate) fn pinned_todo_band_lines_for_payload(
    payload: Option<&str>,
    expanded: bool,
    diff_mode: crate::config::DiffDisplayMode,
    width: u16,
    viewport_height: u16,
) -> (Vec<Line<'static>>, Option<usize>) {
    let band = pinned_todo_band_for_payload(
        payload,
        expanded,
        diff_mode,
        width,
        viewport_height,
        Vec::new(),
        0,
    );
    let more = band.more_line.map(|line| line + usize::from(band.framed));
    let lines = if band.card.is_empty() || !band.framed {
        band.card
    } else {
        super::box_utils::render_rounded_box(
            band.title.trim(),
            band.card,
            usize::from(width),
            Style::default().fg(super::messages::todo_border_color()),
        )
    };
    (lines, more)
}

#[cfg(test)]
pub(crate) fn pinned_todo_band_lines(
    app: &dyn TuiState,
    width: u16,
    height: u16,
) -> (Vec<Line<'static>>, Option<usize>) {
    let band = pinned_todo_band(app, width, height, 0);
    let more = band.more_line.map(|line| line + usize::from(band.framed));
    let mut lines = if band.card.is_empty() || !band.framed {
        band.card
    } else {
        super::box_utils::render_rounded_box(
            band.title.trim(),
            band.card,
            usize::from(width),
            Style::default().fg(super::messages::todo_border_color()),
        )
    };
    lines.extend(band.tasks);
    (lines, more)
}
