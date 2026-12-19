// Purpose: Choose the overnight auto-poke phase, label run status and build the phase-specific poke message and poke budget.
// Invariants: A pending stall diagnostic takes precedence over every time phase, and the poke budget is clamped between 4 and OVERNIGHT_MAX_POKES.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/commands_overnight/schedule.rs
// ├── crates/jcode-app-core/src/overnight.rs
// ├── crates/jcode-tui/src/tui/app/runtime_types.rs
// └── external: chrono [runtime]
use super::*;

pub(super) const OVERNIGHT_MAX_POKES: u16 = 48;
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum OvernightPokePhase {
    Continue,
    Diagnostic,
    Handoff,
    MorningReport,
    PostWake,
    FinalWrap,
    FinalDone,
}

pub(super) fn overnight_poke_phase(
    manifest: &crate::overnight::OvernightManifest,
    state: &OvernightAutoPokeState,
) -> OvernightPokePhase {
    let now = Utc::now();
    if state.stalled_turns > 0 && !state.diagnostic_sent {
        return OvernightPokePhase::Diagnostic;
    }
    if now >= manifest.post_wake_grace_until {
        return if state.final_wrap_poked {
            OvernightPokePhase::FinalDone
        } else {
            OvernightPokePhase::FinalWrap
        };
    }
    if now >= manifest.target_wake_at {
        return if !state.morning_report_poked && manifest.morning_report_posted_at.is_none() {
            OvernightPokePhase::MorningReport
        } else {
            OvernightPokePhase::PostWake
        };
    }
    if now >= manifest.handoff_ready_at {
        return OvernightPokePhase::Handoff;
    }
    OvernightPokePhase::Continue
}

pub(super) fn overnight_phase_label(phase: OvernightPokePhase) -> &'static str {
    match phase {
        OvernightPokePhase::Continue => "continuation",
        OvernightPokePhase::Diagnostic => "diagnostic no-progress check",
        OvernightPokePhase::Handoff => "handoff-ready reminder",
        OvernightPokePhase::MorningReport => "morning report",
        OvernightPokePhase::PostWake => "post-wake continuation",
        OvernightPokePhase::FinalWrap => "final wrap-up",
        OvernightPokePhase::FinalDone => "complete",
    }
}

pub(super) fn overnight_status_label(status: &OvernightRunStatus) -> &'static str {
    match status {
        OvernightRunStatus::Running => "running",
        OvernightRunStatus::CancelRequested => "cancel requested",
        OvernightRunStatus::Completed => "completed",
        OvernightRunStatus::Failed => "failed",
    }
}

pub(super) fn build_overnight_poke_message(
    manifest: &crate::overnight::OvernightManifest,
    phase: OvernightPokePhase,
    stalled_turns: u8,
) -> String {
    let prefix = format!(
        "Overnight auto-poke for run `{}`. First inspect manifest `{}`, review notes `{}`, task cards `{}`, validation `{}`, and git/todo state. Keep artifacts current before stopping. ",
        manifest.run_id,
        manifest.run_dir.join("manifest.json").display(),
        manifest.review_notes_path.display(),
        manifest.task_cards_dir.display(),
        manifest.validation_dir.display(),
    );
    let body = match phase {
        OvernightPokePhase::Diagnostic => format!(
            "The auto-poke guard detected {} no-progress turn(s). Do not continue blindly. Diagnose why progress stalled: blocked task, missing credentials, failing tool, context/model issue, or unclear next step. Either recover with one small verifiable task, or mark the run/task blocked and stop.",
            stalled_turns
        ),
        OvernightPokePhase::Handoff => "Enter handoff-ready mode. Update review notes, task cards, validation evidence, dirty repo state, risks, skipped work, and next steps. Avoid starting large or risky new work.".to_string(),
        OvernightPokePhase::MorningReport => "Target wake time reached. Post the morning report now before starting any new work. Include completed work, current state, validation, files changed, risks, and next steps. Set `morning_report_posted_at` in the manifest when done.".to_string(),
        OvernightPokePhase::PostWake => "Post-wake continuation. Continue only bounded, safe, verifiable work that is in progress or clearly high-value. Do not start broad/risky new changes. Keep artifacts current.".to_string(),
        OvernightPokePhase::FinalWrap | OvernightPokePhase::FinalDone => "Final wrap-up. Stop starting new work. Finish immediate cleanup only, update review notes/task cards/review page with final evidence and risks, then mark the manifest completed.".to_string(),
        OvernightPokePhase::Continue => "Continue the overnight run. If the previous task is done, choose the next highest-confidence bounded task. If blocked, record why and switch to another useful task. Prove/reproduce before fixing, validate after, and update task cards/review notes.".to_string(),
    };
    format!("{}{}", prefix, body)
}

pub(super) fn overnight_poke_budget(manifest: &crate::overnight::OvernightManifest) -> u16 {
    let duration_hours = manifest
        .target_wake_at
        .signed_duration_since(manifest.started_at)
        .num_minutes()
        .max(1) as f32
        / 60.0;
    ((duration_hours.ceil() as u16).saturating_mul(4)).clamp(4, OVERNIGHT_MAX_POKES)
}
