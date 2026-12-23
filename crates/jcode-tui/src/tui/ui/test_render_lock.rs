// Purpose: Serialize tests that use process-wide render state and reset that state between them.
// Invariants: Test builds only. A thread that already holds the lock does not take it again, and the environment lock is taken first.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/ui/test_render_lock.rs
// ├── crates/jcode-tui/src/tui/render_state.rs
// ├── crates/jcode-tui/src/tui/ui/copy_viewport.rs
// ├── crates/jcode-tui/src/tui/ui/last_frame.rs
// ├── crates/jcode-tui/src/tui/ui/render_metrics.rs
// ├── crates/jcode-tui/src/tui/ui/visible_copy_targets.rs
// ├── crates/jcode-tui/src/tui/ui_frame_metrics/flicker.rs
// ├── crates/jcode-tui/src/tui/ui_onboarding.rs
// ├── external: ratatui [test]
// └── external: std [test]
use super::*;

/// The one lock guarding process-global render state in tests.
///
/// Render snapshots, scroll metrics, flicker history, and prompt positions all
/// live in process globals, so *every* test that renders must serialize on the
/// same mutex. Two separate helpers previously each defined their own private
/// lock, which serialized nothing between them and produced failures that
/// appeared only under parallelism (same root cause as issue #593). Both now
/// delegate here.
///
/// Lock hierarchy: tests needing both `storage::lock_test_env` and this lock
/// must acquire the environment lock first. App construction resets render
/// state while an environment-scoping helper may already hold that lock.
/// Taking environment after render would deadlock against that reset.
#[cfg(test)]
pub(crate) fn render_state_test_lock() -> RenderStateTestGuard {
    static LOCK: std::sync::OnceLock<std::sync::Mutex<()>> = std::sync::OnceLock::new();
    let guard = LOCK
        .get_or_init(|| std::sync::Mutex::new(()))
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    RENDER_STATE_LOCK_HELD.with(|held| held.set(true));
    RenderStateTestGuard { _guard: guard }
}

/// Guard for [`render_state_test_lock`] that also records ownership on this
/// thread, so a nested `clear_test_render_state_for_tests` can tell it is
/// already inside the lock instead of deadlocking on it.
#[cfg(test)]
pub(crate) struct RenderStateTestGuard {
    _guard: std::sync::MutexGuard<'static, ()>,
}

#[cfg(test)]
impl Drop for RenderStateTestGuard {
    fn drop(&mut self) {
        RENDER_STATE_LOCK_HELD.with(|held| held.set(false));
    }
}

/// Take the render-state lock unless this thread already holds it.
///
/// `clear_test_render_state_for_tests` mutates the same globals the lock
/// protects, but it is called from both locked contexts (rendering tests) and
/// unlocked ones (`create_test_app`, used by ~570 tests). Acquiring
/// unconditionally would deadlock the former; not acquiring at all lets the
/// latter wipe state from under the former, which is the race behind
/// jcode-tui's intermittent layout failures.
///
/// Tracking ownership per thread lets one function serve both: the outermost
/// holder owns the guard, and nested calls become no-ops.
#[cfg(test)]
fn with_render_state_lock<T>(body: impl FnOnce() -> T) -> T {
    if render_state_lock_held() {
        return body();
    }

    let _guard = render_state_test_lock();
    body()
}

#[cfg(test)]
thread_local! {
    /// Whether this thread currently holds the render-state lock. Set by
    /// [`render_state_test_lock`]'s guard so nested clears can detect it.
    static RENDER_STATE_LOCK_HELD: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

#[cfg(test)]
fn render_state_lock_held() -> bool {
    RENDER_STATE_LOCK_HELD.with(|held| held.get())
}

#[cfg(test)]
pub(crate) fn clear_test_render_state_for_tests() {
    with_render_state_lock(clear_test_render_state_locked)
}

/// The actual reset, run with the render-state lock held.
#[cfg(test)]
fn clear_test_render_state_locked() {
    set_last_max_scroll(0);
    set_pinned_pane_total_lines(0);
    set_last_diff_pane_effective_scroll(0);
    set_last_diff_pane_max_scroll(0);
    set_last_total_wrapped_lines(0);
    set_last_resolved_chat_scroll(0);
    TEST_TAIL_FOLLOW_SNAP_PENDING.with(|cell| cell.set(false));
    // Flicker events recorded by sibling tests add a "⚠ flicker detected"
    // notification line to subsequent renders, shifting every layout-sensitive
    // assertion (click mapping, snapshot rows).
    frame_metrics::clear_flicker_frame_history_for_tests();
    TEST_LAST_LAYOUT.with(|snapshot| {
        *snapshot.borrow_mut() = None;
    });
    TEST_LAST_CHAT_FRAME.with(|slot| {
        *slot.borrow_mut() = None;
    });
    TEST_LAST_STATUS_AREA.with(|snapshot| {
        *snapshot.borrow_mut() = None;
    });
    set_visible_copy_targets(Vec::new());
    clear_copy_viewport_snapshot();

    TEST_PROMPT_VIEWPORT_STATE.with(|state| {
        *state.borrow_mut() = PromptViewportState::default();
    });
}

/// Test-only: render just the onboarding welcome screen into `area`, using the
/// exact same code path the live UI uses. Lets onboarding golden/snapshot tests
/// capture the rendered copy without reaching into the private `onboarding`
/// submodule.
#[cfg(test)]
pub(crate) fn draw_onboarding_welcome_for_tests(
    frame: &mut ratatui::Frame,
    app: &dyn crate::tui::TuiState,
    area: ratatui::layout::Rect,
) {
    onboarding::draw_onboarding_welcome(frame, app, area);
}
