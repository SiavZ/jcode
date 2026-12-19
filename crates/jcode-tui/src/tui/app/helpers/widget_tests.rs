// Purpose: Check countdown formatting, session reminder filtering and todo cache invalidation.
// Invariants: Hold the environment lock across temporary home changes and verify backdating near a clock epoch.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/helpers/widget_tests.rs
// ├── crates/jcode-app-core/src/ambient.rs
// ├── crates/jcode-app-core/src/ambient/manager.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-tui/src/tui/app/helpers/widget_cache.rs
// ├── crates/jcode-tui/src/tui/app/helpers_environment.rs
// ├── crates/jcode-tui/src/tui/app/helpers_tests.rs
// ├── external: chrono [test]
// └── external: tempfile [test]
use super::super::{format_countdown_until, gather_ambient_info_inner};
use super::EnvVarGuard;
use crate::ambient::{AmbientManager, Priority, ScheduleRequest, ScheduleTarget};
use chrono::{Duration as ChronoDuration, Utc};
#[test]
fn format_countdown_until_handles_subminute_and_minutes() {
    let soon = Utc::now() + ChronoDuration::seconds(25);
    let medium = Utc::now() + ChronoDuration::minutes(2) + ChronoDuration::seconds(15);

    let soon_text = format_countdown_until(soon);
    let medium_text = format_countdown_until(medium);

    assert!(soon_text.starts_with("in "));
    assert!(soon_text.ends_with('s'));
    assert!(medium_text.starts_with("in 2m"));
}

#[test]
fn gather_ambient_info_filters_to_session_reminders_when_ambient_disabled() {
    let _env_lock = crate::storage::lock_test_env();
    let temp = tempfile::tempdir().expect("tempdir");
    let _home = EnvVarGuard::set_path("JCODE_HOME", temp.path());

    let mut manager = AmbientManager::new().expect("ambient manager");
    let first_due = Utc::now() + ChronoDuration::minutes(5);
    let second_due = Utc::now() + ChronoDuration::minutes(10);

    manager
        .schedule(ScheduleRequest {
            wake_in_minutes: None,
            wake_at: Some(first_due),
            context: "ambient context".to_string(),
            priority: Priority::Normal,
            target: ScheduleTarget::Ambient,
            created_by_session: "ambient".to_string(),
            working_dir: None,
            task_description: Some("ambient work".to_string()),
            relevant_files: Vec::new(),
            git_branch: None,
            additional_context: None,
        })
        .expect("schedule ambient item");
    manager
        .schedule(ScheduleRequest {
            wake_in_minutes: None,
            wake_at: Some(first_due),
            context: "first context".to_string(),
            priority: Priority::Normal,
            target: ScheduleTarget::Session {
                session_id: "session_1".to_string(),
            },
            created_by_session: "session_1".to_string(),
            working_dir: None,
            task_description: Some("first reminder".to_string()),
            relevant_files: Vec::new(),
            git_branch: None,
            additional_context: None,
        })
        .expect("schedule first reminder");
    manager
        .schedule(ScheduleRequest {
            wake_in_minutes: None,
            wake_at: Some(second_due),
            context: "second context".to_string(),
            priority: Priority::Normal,
            target: ScheduleTarget::Session {
                session_id: "session_1".to_string(),
            },
            created_by_session: "session_1".to_string(),
            working_dir: None,
            task_description: Some("second reminder".to_string()),
            relevant_files: Vec::new(),
            git_branch: None,
            additional_context: None,
        })
        .expect("schedule second reminder");

    // This test exercises queue filtering, not the stale-while-revalidate cache.
    // Read synchronously while the temporary JCODE_HOME and its files are pinned:
    // an unrelated in-flight cache refresh can otherwise overwrite the cleared
    // process-global cache with data loaded under another test's JCODE_HOME.
    let info = gather_ambient_info_inner(false).expect("ambient info");
    assert!(info.show_widget);
    assert_eq!(info.queue_count, 3);
    assert_eq!(info.reminder_count, 2);
    assert_eq!(
        info.next_reminder_preview.as_deref(),
        Some("first reminder")
    );
    assert!(
        info.next_reminder_wake
            .as_deref()
            .is_some_and(|text| text.starts_with("in 4m") || text.starts_with("in 5m"))
    );
}

#[test]
fn invalidate_todos_cache_backdates_entry_so_next_gather_refetches() {
    use super::super::{
        clear_todos_cache_for_tests, gather_todos_and_goals_for_session, invalidate_todos_cache,
        todos_cache_entry_age_for_tests,
    };

    let _env_lock = crate::storage::lock_test_env();
    let temp = tempfile::tempdir().expect("tempdir");
    let _home = EnvVarGuard::set_path("JCODE_HOME", temp.path());
    clear_todos_cache_for_tests();

    let session_id = "freshness-test-session";

    // No entry yet.
    assert_eq!(todos_cache_entry_age_for_tests(session_id), None);

    // First gather seeds the cache entry (and spawns the initial fetch). The
    // entry exists immediately, marked as actively refreshing / freshly stamped.
    let _ = gather_todos_and_goals_for_session(Some(session_id));
    let before = todos_cache_entry_age_for_tests(session_id);
    assert!(before.is_some(), "first gather must seed a cache entry");

    // Let the background fetch settle so we have a non-refreshing, fresh entry.
    std::thread::sleep(std::time::Duration::from_millis(50));
    let _ = gather_todos_and_goals_for_session(Some(session_id));
    std::thread::sleep(std::time::Duration::from_millis(50));
    let settled = todos_cache_entry_age_for_tests(session_id)
        .expect("entry should exist after gather settles");
    assert!(
        settled.0 < 5,
        "a freshly fetched entry should be recent, got age={}s",
        settled.0
    );

    // Invalidation backdates the timestamp far past the TTL and clears the
    // refreshing flag, so the next gather treats it as expired and refetches.
    invalidate_todos_cache(session_id);
    let after = todos_cache_entry_age_for_tests(session_id)
        .expect("entry should still exist after invalidation");
    assert!(
        after.0 >= 1000,
        "invalidation must backdate the entry well past the 1s TTL, got age={}s",
        after.0
    );
    assert!(
        !after.1,
        "invalidation must clear the refreshing flag so the next gather refetches"
    );
}

/// Regression for issue #424: `Instant::now() - Duration` panics with
/// "overflow when subtracting duration from instant" when the monotonic clock
/// epoch (boot time) is more recent than the backdate amount. `backdated_now`
/// must saturate instead of panicking, and still return a value in the past
/// when possible so TTL checks treat the entry as expired.
#[test]
fn backdated_now_never_panics_and_prefers_past_instants() {
    use std::time::{Duration, Instant};

    let now = Instant::now();

    // Typical case: small backdate should land in the past.
    let recent = super::super::backdated_now(Duration::from_millis(10));
    assert!(recent <= now, "backdated instant must not be in the future");

    // Huge backdate (longer than any plausible uptime) must not panic and
    // must still return something no later than now.
    let ancient = super::super::backdated_now(Duration::from_secs(60 * 60 * 24 * 365 * 100));
    assert!(
        ancient <= now,
        "saturated backdate must not be in the future"
    );

    // Zero backdate is a no-op.
    let zero = super::super::backdated_now(Duration::ZERO);
    assert!(zero <= Instant::now());
}
