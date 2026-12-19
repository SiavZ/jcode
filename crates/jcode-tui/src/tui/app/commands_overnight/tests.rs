// Purpose: Test overnight poke phase selection for morning report, final wrap and stall diagnostics, and the bounded poke budget.
// Invariants: Each phase poke is requested once, and the budget never exceeds OVERNIGHT_MAX_POKES for long runs.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/commands_overnight/tests.rs
// ├── crates/jcode-app-core/src/overnight.rs
// ├── crates/jcode-tui/src/tui/app/commands_overnight/schedule.rs
// ├── crates/jcode-tui/src/tui/app/runtime_types.rs
// ├── external: chrono [test]
// └── external: std [test]
use super::*;
use chrono::Duration as ChronoDuration;
use std::path::PathBuf;

fn test_manifest_with_times(
    started_at: chrono::DateTime<Utc>,
    target_wake_at: chrono::DateTime<Utc>,
    post_wake_grace_until: chrono::DateTime<Utc>,
) -> crate::overnight::OvernightManifest {
    crate::overnight::OvernightManifest {
        version: 1,
        run_id: "overnight_test".to_string(),
        parent_session_id: "parent".to_string(),
        coordinator_session_id: "session".to_string(),
        coordinator_session_name: "Session".to_string(),
        started_at,
        target_wake_at,
        handoff_ready_at: target_wake_at - ChronoDuration::minutes(30),
        post_wake_grace_until,
        morning_report_posted_at: None,
        completed_at: None,
        cancel_requested_at: None,
        status: OvernightRunStatus::Running,
        mission: Some("test".to_string()),
        working_dir: None,
        provider_name: "mock".to_string(),
        model: "mock-model".to_string(),
        max_agents_guidance: 2,
        process_id: 1,
        run_dir: PathBuf::from("/tmp/overnight_test"),
        events_path: PathBuf::from("/tmp/overnight_test/events.jsonl"),
        human_log_path: PathBuf::from("/tmp/overnight_test/run.log"),
        review_path: PathBuf::from("/tmp/overnight_test/review.html"),
        review_notes_path: PathBuf::from("/tmp/overnight_test/review-notes.md"),
        preflight_path: PathBuf::from("/tmp/overnight_test/preflight.json"),
        task_cards_dir: PathBuf::from("/tmp/overnight_test/task-cards"),
        issue_drafts_dir: PathBuf::from("/tmp/overnight_test/issue-drafts"),
        validation_dir: PathBuf::from("/tmp/overnight_test/validation"),
        last_activity_at: started_at,
    }
}

fn test_state(manifest: &crate::overnight::OvernightManifest) -> OvernightAutoPokeState {
    OvernightAutoPokeState {
        run_id: manifest.run_id.clone(),
        last_fingerprint: OvernightAutoPokeFingerprint {
            run_id: manifest.run_id.clone(),
            status: "running".to_string(),
            last_activity_at: manifest.last_activity_at.to_rfc3339(),
            events_len: 0,
            task_total: 0,
            task_completed: 0,
            task_active: 0,
            task_blocked: 0,
            task_validated: 0,
            session_message_count: 0,
            review_notes_mtime: None,
            validation_files: 0,
        },
        stalled_turns: 0,
        error_turns: 0,
        total_pokes_sent: 0,
        diagnostic_sent: false,
        morning_report_poked: false,
        final_wrap_poked: false,
    }
}

#[test]
fn overnight_poke_phase_requests_morning_report_at_target_once() {
    let now = Utc::now();
    let manifest = test_manifest_with_times(
        now - ChronoDuration::hours(2),
        now - ChronoDuration::minutes(1),
        now + ChronoDuration::hours(1),
    );
    let mut state = test_state(&manifest);
    assert_eq!(
        overnight_poke_phase(&manifest, &state),
        OvernightPokePhase::MorningReport
    );
    state.morning_report_poked = true;
    assert_eq!(
        overnight_poke_phase(&manifest, &state),
        OvernightPokePhase::PostWake
    );
}

#[test]
fn overnight_poke_phase_stops_after_final_wrap_requested() {
    let now = Utc::now();
    let manifest = test_manifest_with_times(
        now - ChronoDuration::hours(4),
        now - ChronoDuration::hours(3),
        now - ChronoDuration::minutes(1),
    );
    let mut state = test_state(&manifest);
    assert_eq!(
        overnight_poke_phase(&manifest, &state),
        OvernightPokePhase::FinalWrap
    );
    state.final_wrap_poked = true;
    assert_eq!(
        overnight_poke_phase(&manifest, &state),
        OvernightPokePhase::FinalDone
    );
}

#[test]
fn overnight_poke_phase_sends_one_diagnostic_on_stall() {
    let now = Utc::now();
    let manifest = test_manifest_with_times(
        now,
        now + ChronoDuration::hours(2),
        now + ChronoDuration::hours(4),
    );
    let mut state = test_state(&manifest);
    state.stalled_turns = 1;
    assert_eq!(
        overnight_poke_phase(&manifest, &state),
        OvernightPokePhase::Diagnostic
    );
    state.diagnostic_sent = true;
    assert_eq!(
        overnight_poke_phase(&manifest, &state),
        OvernightPokePhase::Continue
    );
}

#[test]
fn overnight_poke_budget_is_bounded_by_duration_and_cap() {
    let now = Utc::now();
    let short = test_manifest_with_times(
        now,
        now + ChronoDuration::minutes(30),
        now + ChronoDuration::hours(2),
    );
    assert_eq!(overnight_poke_budget(&short), 4);
    let long = test_manifest_with_times(
        now,
        now + ChronoDuration::hours(72),
        now + ChronoDuration::hours(74),
    );
    assert_eq!(overnight_poke_budget(&long), OVERNIGHT_MAX_POKES);
}
