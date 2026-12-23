// Purpose: Mark draws of a non-live view and keep their geometry and frame apart from the live session.
// Invariants: The flag is per thread and is restored when the render ends, also after a panic.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/ui/secondary_render.rs
// ├── crates/jcode-tui-messages/src/prepared.rs
// └── external: std [runtime]
use super::*;

thread_local! {
    static SECONDARY_RENDER: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    pub(super) static SECONDARY_FRAME: std::cell::RefCell<Option<Arc<PreparedChatFrame>>> =
        const { std::cell::RefCell::new(None) };
    static SECONDARY_GEOMETRY: std::cell::Cell<SecondaryGeometry> =
        const { std::cell::Cell::new(SecondaryGeometry { max_scroll: 0, scroll: 0, total_lines: 0, viewport_height: 0 }) };
}

/// Transcript geometry a secondary render resolved. The live session's
/// globals stay untouched, so embedders read their own results from here.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct SecondaryGeometry {
    pub max_scroll: usize,
    pub scroll: usize,
    pub total_lines: usize,
    pub viewport_height: usize,
}

pub(super) fn note_secondary_geometry(update: impl FnOnce(&mut SecondaryGeometry)) {
    SECONDARY_GEOMETRY.with(|cell| {
        let mut geometry = cell.get();
        update(&mut geometry);
        cell.set(geometry);
    });
}

/// True while drawing a non-live view (for example the resume preview).
/// Such renders must not publish layout, scroll, copy, or status state that
/// the live session's input handling reads back.
pub(crate) fn secondary_render_active() -> bool {
    SECONDARY_RENDER.with(std::cell::Cell::get)
}

/// Run `f` with secondary-render isolation enabled on this thread.
/// Returns the geometry the render resolved alongside `f`'s result.
pub(crate) fn with_secondary_render<R>(f: impl FnOnce() -> R) -> (R, SecondaryGeometry) {
    struct Reset(bool);
    impl Drop for Reset {
        fn drop(&mut self) {
            SECONDARY_RENDER.with(|c| c.set(self.0));
        }
    }
    SECONDARY_GEOMETRY.with(|cell| cell.set(SecondaryGeometry::default()));
    SECONDARY_FRAME.with(|slot| slot.borrow_mut().take());
    let _reset = Reset(SECONDARY_RENDER.with(|c| c.replace(true)));
    let result = f();
    (result, SECONDARY_GEOMETRY.with(std::cell::Cell::get))
}

/// The prepared transcript the most recent secondary render drew.
pub(crate) fn take_secondary_chat_frame() -> Option<Arc<PreparedChatFrame>> {
    SECONDARY_FRAME.with(|slot| slot.borrow_mut().take())
}
