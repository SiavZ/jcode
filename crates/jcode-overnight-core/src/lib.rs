// Purpose: Parse overnight requests and assemble progress cards, status Markdown and event logs from supplied state.
// Invariants: Reject nonfinite durations and rounded values outside one minute to 72 hours. Bound progress at 100 percent.
// Outbound module/file tree:
// crates/jcode-overnight-core/src/lib.rs
// ├── crates/jcode-overnight-core/src/helper_tests.rs
// ├── crates/jcode-overnight-core/src/model.rs
// ├── crates/jcode-overnight-core/src/prompts.rs
// ├── crates/jcode-overnight-core/src/review.rs
// ├── crates/jcode-overnight-core/src/summary.rs
// ├── external: chrono [runtime]
// ├── external: serde_json [runtime]
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-overnight-core/src/lib.rs
// ├── crates/jcode-app-core/src/overnight.rs
// ├── crates/jcode-app-core/src/overnight/run_control.rs
// └── crates/jcode-overnight-core/src/helper_tests.rs
#![deny(unsafe_code)]
use chrono::{DateTime, Utc};

mod model;
mod prompts;
mod review;
mod summary;

pub use model::*;
pub use review::*;
pub use summary::*;

pub use prompts::{
    build_continuation_prompt, build_coordinator_prompt, build_final_wrapup_prompt,
    build_handoff_ready_prompt, build_morning_report_prompt, build_post_wake_continuation_prompt,
    build_visible_current_session_prompt, prompt_event_summary,
};
use prompts::{next_prompt_label, overnight_phase, relative_time, time_relation_to_target};

pub fn parse_overnight_command(trimmed: &str) -> Option<Result<OvernightCommand, String>> {
    let rest = trimmed.strip_prefix("/overnight")?.trim();
    if rest.is_empty() || rest == "help" || rest == "--help" || rest == "-h" {
        return Some(Ok(OvernightCommand::Help));
    }

    match rest {
        "status" => return Some(Ok(OvernightCommand::Status)),
        "log" => return Some(Ok(OvernightCommand::Log)),
        "review" | "open" => return Some(Ok(OvernightCommand::Review)),
        "cancel" | "stop" => return Some(Ok(OvernightCommand::Cancel)),
        _ => {}
    }

    if rest.starts_with("status ")
        || rest.starts_with("log ")
        || rest.starts_with("review ")
        || rest.starts_with("cancel ")
    {
        return Some(Err(overnight_usage().to_string()));
    }

    let mut parts = rest.splitn(2, char::is_whitespace);
    let duration_raw = parts.next().unwrap_or_default();
    let mission = parts
        .next()
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_string);

    let duration = match parse_duration(duration_raw) {
        Ok(duration) => duration,
        Err(error) => return Some(Err(error)),
    };

    Some(Ok(OvernightCommand::Start { duration, mission }))
}

pub fn overnight_usage() -> &'static str {
    "Usage: `/overnight <hours>[h|m] [mission]`, `/overnight status`, `/overnight log`, `/overnight review`, or `/overnight cancel`"
}

pub fn parse_duration(input: &str) -> std::result::Result<OvernightDuration, String> {
    let raw = input.trim();
    if raw.is_empty() {
        return Err(overnight_usage().to_string());
    }

    let (number, multiplier) = if let Some(hours) = raw.strip_suffix('h') {
        (hours, 60.0)
    } else if let Some(minutes) = raw.strip_suffix('m') {
        (minutes, 1.0)
    } else {
        (raw, 60.0)
    };

    let value: f64 = number.parse().map_err(|_| {
        format!(
            "Invalid overnight duration `{}`. {}",
            raw,
            overnight_usage()
        )
    })?;
    if !value.is_finite() || value <= 0.0 {
        return Err(format!(
            "Invalid overnight duration `{}`. Duration must be greater than zero.",
            raw
        ));
    }
    let minutes = (value * multiplier).round() as u32;
    if minutes == 0 || minutes > 72 * 60 {
        return Err("Overnight duration must be between 1 minute and 72 hours.".to_string());
    }
    Ok(OvernightDuration { minutes })
}

pub fn build_progress_card_from_parts(
    manifest: &OvernightManifest,
    events: &[OvernightEvent],
    preflight: Option<&OvernightPreflight>,
    task_cards: &[OvernightTaskCard],
    now: DateTime<Utc>,
) -> OvernightProgressCard {
    let target_minutes = manifest
        .target_wake_at
        .signed_duration_since(manifest.started_at)
        .num_minutes()
        .max(1) as u32;
    let elapsed_minutes = now
        .signed_duration_since(manifest.started_at)
        .num_minutes()
        .max(0) as u32;
    let progress_percent = ((elapsed_minutes as f32 / target_minutes as f32) * 100.0).min(100.0);
    let latest_event = events
        .iter()
        .rev()
        .find(|event| event.meaningful)
        .or_else(|| events.last());
    let latest_resource = events
        .iter()
        .rev()
        .find(|event| event.kind == "resource_sample")
        .and_then(|event| serde_json::from_value::<ResourceSnapshot>(event.details.clone()).ok())
        .or_else(|| preflight.map(|preflight| preflight.resources.clone()));
    let resources_summary = latest_resource
        .as_ref()
        .map(resource_summary)
        .unwrap_or_else(|| "resources pending".to_string());
    let usage = preflight.map(|preflight| &preflight.usage);
    let usage_projection = usage
        .and_then(|usage| {
            usage
                .projected_end_min_percent
                .zip(usage.projected_end_max_percent)
        })
        .map(|(min, max)| format!("projected {:.0}% to {:.0}%", min, max))
        .unwrap_or_else(|| "projection pending".to_string());
    let task_summary = summarize_task_cards_slice(task_cards);
    let active_task_title = task_cards
        .iter()
        .rev()
        .find(|card| matches!(task_status_bucket(&card.status), "active" | "blocked"))
        .map(task_card_title)
        .or_else(|| task_summary.latest_title.clone());

    OvernightProgressCard {
        run_id: manifest.run_id.clone(),
        status: manifest.status.label().to_string(),
        phase: overnight_phase(manifest, now).to_string(),
        coordinator_session_id: manifest.coordinator_session_id.clone(),
        coordinator_session_name: manifest.coordinator_session_name.clone(),
        elapsed_label: format_minutes(elapsed_minutes),
        target_duration_label: format_minutes(target_minutes),
        progress_percent,
        target_wake_at: manifest.target_wake_at.to_rfc3339(),
        time_relation: time_relation_to_target(manifest, now),
        last_activity_label: relative_time(manifest.last_activity_at, now),
        next_prompt_label: next_prompt_label(manifest, now),
        usage_risk: usage
            .map(|usage| usage.risk.clone())
            .unwrap_or_else(|| "pending".to_string()),
        usage_confidence: usage
            .map(|usage| usage.confidence.clone())
            .unwrap_or_else(|| "pending".to_string()),
        usage_projection,
        resources_summary,
        latest_event_kind: latest_event.map(|event| event.kind.clone()),
        latest_event_summary: latest_event.map(|event| event.summary.clone()),
        task_summary,
        active_task_title,
        review_path: manifest.review_path.display().to_string(),
        log_path: manifest.human_log_path.display().to_string(),
        run_dir: manifest.run_dir.display().to_string(),
        completed_at: manifest.completed_at.map(|at| at.to_rfc3339()),
    }
}

pub fn format_status_markdown_from_summary(
    manifest: &OvernightManifest,
    task_summary: &OvernightTaskCardSummary,
    now: DateTime<Utc>,
) -> String {
    let remaining = manifest
        .target_wake_at
        .signed_duration_since(now)
        .num_minutes();
    let remaining_line = if remaining >= 0 {
        format!("Target wake time in {}.", format_minutes(remaining as u32))
    } else {
        format!(
            "Target wake time passed {} ago.",
            format_minutes((-remaining) as u32)
        )
    };
    format!(
        "🌙 **Overnight run `{}`**\n\nStatus: **{}**\nCoordinator: `{}` ({})\n{}\nTask cards: **{} complete**, **{} active**, **{} blocked**, **{} deferred** ({} total, {} validated)\nPost-wake soft grace until: `{}`\nLast meaningful activity: {}\nReview: `{}`\nLog: `{}`",
        manifest.run_id,
        manifest.status.label(),
        manifest.coordinator_session_id,
        manifest.coordinator_session_name,
        remaining_line,
        task_summary.counts.completed,
        task_summary.counts.active,
        task_summary.counts.blocked,
        task_summary.counts.deferred,
        task_summary.total,
        task_summary.validated,
        manifest.post_wake_grace_until.to_rfc3339(),
        manifest.last_activity_at.to_rfc3339(),
        manifest.review_path.display(),
        manifest.human_log_path.display()
    )
}

pub fn format_log_markdown_from_events(
    manifest: &OvernightManifest,
    events: &[OvernightEvent],
    max_lines: usize,
) -> String {
    let start = events.len().saturating_sub(max_lines);
    let mut out = format!("🌙 **Overnight log `{}`**\n\n", manifest.run_id);
    for event in &events[start..] {
        out.push_str(&format!(
            "- `{}` **{}**: {}\n",
            event.timestamp.format("%H:%M:%S"),
            event.kind,
            event.summary
        ));
    }
    if events.is_empty() {
        out.push_str("No events recorded yet.\n");
    }
    out.push_str(&format!(
        "\nFull log: `{}`",
        manifest.human_log_path.display()
    ));
    out
}

#[cfg(test)]
mod helper_tests;
