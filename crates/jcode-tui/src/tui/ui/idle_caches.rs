// Purpose: Release cached frames so an idle client holds less memory and an incremental build can reuse its body in place.
// Invariants: Drop only data the next draw can rebuild. On-disk image artifacts and registered diagrams stay.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/ui/idle_caches.rs
// ├── crates/jcode-tui-markdown/src/highlight.rs
// ├── crates/jcode-tui-mermaid/src/kitty_cleanup.rs
// ├── crates/jcode-tui-messages/src/cache.rs
// ├── crates/jcode-tui-messages/src/prepared.rs
// ├── crates/jcode-tui/src/tui/ui/body_cache.rs
// ├── crates/jcode-tui/src/tui/ui/copy_viewport.rs
// ├── crates/jcode-tui/src/tui/ui/full_prep_cache.rs
// ├── crates/jcode-tui/src/tui/ui/last_frame.rs
// ├── crates/jcode-tui/src/tui/ui_file_diff.rs
// ├── crates/jcode-tui/src/tui/ui_inline_image/payloads.rs
// ├── crates/jcode-tui/src/tui/ui_messages/todo_payload_cache.rs
// ├── crates/jcode-tui/src/tui/ui_pinned.rs
// └── external: std [runtime]
use super::*;

pub(in crate::tui) fn hash_text_for_cache(text: &str) -> u64 {
    let mut hasher = DefaultHasher::new();
    text.hash(&mut hasher);
    std::hash::Hasher::finish(&hasher)
}

/// Drop every frame-level reference to `base` except the caller's, so the
/// incremental body build can mutate it in place. Otherwise `Arc::make_mut`
/// deep-clones the whole wrapped transcript (tens of ms on long sessions) on
/// every appended message.
///
/// The base was just taken out of the body cache because no body entry matched
/// the current key, so any full-prep frame embedding it is keyed on an older
/// transcript and cannot be hit again. The last drawn frame is republished by
/// the draw that triggered this build.
pub(in crate::tui) fn release_frame_refs_to_body(base: &Arc<PreparedMessages>) {
    let holds = |frame: &Arc<PreparedChatFrame>| {
        frame
            .sections
            .iter()
            .any(|section| Arc::ptr_eq(&section.prepared, base))
    };
    if let Ok(mut cache) = full_prep_cache().lock() {
        cache.entries.retain(|entry| !holds(&entry.prepared));
        cache
            .oversized_entries
            .retain(|entry| !holds(&entry.prepared));
    }
    #[cfg(test)]
    TEST_LAST_CHAT_FRAME.with(|slot| {
        let mut slot = slot.borrow_mut();
        if slot.as_ref().is_some_and(holds) {
            *slot = None;
        }
    });
    #[cfg(not(test))]
    if let Ok(mut slot) = last_chat_frame_state().lock()
        && slot.as_ref().is_some_and(holds)
    {
        *slot = None;
    }
}

/// Drop only reconstructible presentation data. Call after retaining a bounded
/// terminal frame so idle repaints cannot immediately recreate these caches.
pub(crate) fn release_idle_render_caches() {
    messages::clear_todo_payload_cache();
    jcode_tui_messages::clear_message_cache();
    jcode_tui_markdown::clear_highlight_cache();
    if let Ok(mut cache) = body_cache().lock() {
        *cache = BodyCacheState::default();
    }
    if let Ok(mut cache) = full_prep_cache().lock() {
        *cache = FullPrepCacheState::default();
    }
    if let Ok(mut cache) = file_diff_ui::file_diff_cache().lock() {
        *cache = Default::default();
    }
    #[cfg(test)]
    TEST_LAST_CHAT_FRAME.with(|slot| *slot.borrow_mut() = None);
    #[cfg(not(test))]
    if let Ok(mut frame) = last_chat_frame_state().lock() {
        *frame = None;
    }
    clear_copy_viewport_snapshot();
    clear_side_panel_render_caches();
    inline_image_ui::clear_staged_payloads();
    // Unlike clear_cache(), this retains on-disk image artifacts and registered
    // diagrams. They are needed to reconstruct exactly the same view on wake.
    crate::tui::mermaid::clear_image_state();
}

#[cfg(test)]
pub(crate) fn idle_render_caches_empty() -> bool {
    let body = body_cache().lock().unwrap();
    let full = full_prep_cache().lock().unwrap();
    body.entries.is_empty()
        && body.oversized_entries.is_empty()
        && full.entries.is_empty()
        && full.oversized_entries.is_empty()
        && last_chat_frame().is_none()
}
