// Purpose: Check reason table coverage, unknown labels and the cadence for static notices.
// Invariants: Serialize access to the shared reason slot and keep static chrome slower than animation.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/redraw_schedule/tests.rs
// ├── crates/jcode-tui/src/tui/redraw_schedule.rs
// ├── crates/jcode-tui/src/tui/redraw_schedule/cadence.rs
// └── crates/jcode-tui/src/tui/redraw_schedule/reasons.rs
use super::cadence::fps_to_duration;
use super::reasons::FULL_FRAME_REDRAW_REASONS;

use super::*;

/// Both tests mutate the single process-wide reason slot, so they must not
/// interleave.
fn reason_slot_lock() -> std::sync::MutexGuard<'static, ()> {
    static LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
    LOCK.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// Reasons are recorded by index into a fixed table, so a name that is not
/// in the table would silently record nothing. Pin every reason the code
/// actually passes so a rename cannot quietly blind the diagnostics.
#[test]
fn every_recorded_reason_is_in_the_reason_table() {
    let _lock = reason_slot_lock();
    for reason in [
        "processing",
        "streaming",
        "tail_catchup",
        "status_notice",
        "learn_hint",
        "mouse_scroll_animation",
        "copy_autoscroll",
        "notification",
        "rate_limit_countdown",
        "remote_startup",
        "status_animation",
        "swarm_spinner",
        "session_picker_spinner",
        "session_picker_preview",
    ] {
        assert!(
            FULL_FRAME_REDRAW_REASONS.contains(&reason),
            "{reason} is recorded but missing from FULL_FRAME_REDRAW_REASONS"
        );
        record_full_frame_redraw_reason(reason);
        assert_eq!(
            last_full_frame_redraw_reason(),
            Some(reason),
            "{reason} did not round-trip through the reason slot"
        );
    }
}

#[test]
fn unknown_reasons_do_not_corrupt_the_reason_slot() {
    let _lock = reason_slot_lock();
    record_full_frame_redraw_reason("notification");
    record_full_frame_redraw_reason("not-a-real-reason");
    assert_eq!(last_full_frame_redraw_reason(), Some("notification"));
}

/// The static-chrome cadence has to be fast enough to retire a notice
/// promptly (notices expire after 3s) while being far slower than the
/// animation cadence that caused the lag.
///
/// The behavioral gate (a notice must not pull a real state to animation
/// cadence) lives in `ui_tests::basic::redraw_cadence`, which can build a
/// full `TuiState`.
#[test]
fn static_chrome_cadence_retires_notices_without_animation_cost() {
    assert!(
        REDRAW_IDLE <= Duration::from_millis(250),
        "a notice must retire within a frame or two of its 3s expiry"
    );
    assert!(
        REDRAW_IDLE >= fps_to_duration(60) * 4,
        "static chrome must cost far fewer frames than animation cadence"
    );
}
