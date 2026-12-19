// Purpose: Count task outcomes, validation and risk and format compact time, resource, Git and preflight summaries.
// Invariants: Retain unknown statuses and use the final supplied card for the latest task label.
// Outbound module/file tree:
// crates/jcode-overnight-core/src/summary.rs
// └── crates/jcode-overnight-core/src/model.rs
// Inbound consuming file tree:
// crates/jcode-overnight-core/src/summary.rs
// ├── crates/jcode-overnight-core/src/helper_tests.rs
// ├── crates/jcode-overnight-core/src/lib.rs
// ├── crates/jcode-overnight-core/src/prompts.rs
// └── crates/jcode-overnight-core/src/review.rs
use crate::model::*;

pub fn summarize_task_cards_slice(cards: &[OvernightTaskCard]) -> OvernightTaskCardSummary {
    let mut summary = OvernightTaskCardSummary {
        total: cards.len(),
        ..Default::default()
    };
    for card in cards {
        match task_status_bucket(&card.status) {
            "completed" => summary.counts.completed += 1,
            "active" => summary.counts.active += 1,
            "blocked" => summary.counts.blocked += 1,
            "deferred" => summary.counts.deferred += 1,
            "failed" => summary.counts.failed += 1,
            "skipped" => summary.counts.skipped += 1,
            _ => summary.counts.unknown += 1,
        }
        if task_card_validated(card) {
            summary.validated += 1;
        }
        if card
            .risk
            .as_deref()
            .map(|risk| risk.to_ascii_lowercase().contains("high"))
            .unwrap_or(false)
        {
            summary.high_risk += 1;
        }
    }
    if let Some(latest) = cards.last() {
        summary.latest_title = Some(task_card_title(latest));
        summary.latest_status = Some(if latest.status.trim().is_empty() {
            "unknown".to_string()
        } else {
            latest.status.clone()
        });
    }
    summary
}

pub fn task_card_title(card: &OvernightTaskCard) -> String {
    if !card.title.trim().is_empty() {
        card.title.clone()
    } else if !card.id.trim().is_empty() {
        card.id.clone()
    } else {
        "untitled task".to_string()
    }
}

pub fn task_status_bucket(status: &str) -> &'static str {
    let normalized = status.trim().to_ascii_lowercase().replace(['-', ' '], "_");
    match normalized.as_str() {
        "done" | "complete" | "completed" | "fixed" | "validated" | "merged" => "completed",
        "active" | "running" | "in_progress" | "working" | "verifying" | "planned" => "active",
        "blocked" | "needs_user" | "waiting" => "blocked",
        "deferred" | "queued" | "backlog" | "todo" => "deferred",
        "failed" | "error" | "abandoned" => "failed",
        "skipped" | "rejected" | "not_started" => "skipped",
        _ => "unknown",
    }
}

pub fn task_card_validated(card: &OvernightTaskCard) -> bool {
    let Some(result) = &card.validation.result else {
        return false;
    };
    let result = result.to_ascii_lowercase();
    result.contains("pass")
        || result.contains("success")
        || result.contains("validated")
        || result == "ok"
}

pub fn resource_summary(snapshot: &ResourceSnapshot) -> String {
    let memory = snapshot
        .memory_used_percent
        .map(|pct| format!("RAM {:.0}%", pct))
        .unwrap_or_else(|| "RAM unknown".to_string());
    let load = snapshot
        .load_one
        .zip(snapshot.cpu_count)
        .map(|(load, cpus)| format!("load {:.1}/{}", load, cpus))
        .unwrap_or_else(|| "load unknown".to_string());
    let battery = snapshot
        .battery_percent
        .map(|pct| match &snapshot.battery_status {
            Some(status) => format!("battery {pct}% {status}"),
            None => format!("battery {pct}%"),
        })
        .unwrap_or_else(|| "battery unknown".to_string());
    format!("{}, {}, {}", memory, load, battery)
}

pub fn git_summary(snapshot: &GitSnapshot) -> String {
    if let Some(error) = snapshot.error.as_ref() {
        return format!("git unavailable ({})", error);
    }
    let dirty = snapshot.dirty_count.unwrap_or(0);
    let branch = snapshot.branch.as_deref().unwrap_or("unknown branch");
    if dirty == 0 {
        format!("{} clean", branch)
    } else {
        format!(
            "{} with {} dirty file{}",
            branch,
            dirty,
            if dirty == 1 { "" } else { "s" }
        )
    }
}

pub fn format_minutes(minutes: u32) -> String {
    if minutes < 60 {
        return format!("{}m", minutes);
    }
    let hours = minutes / 60;
    let mins = minutes % 60;
    if mins == 0 {
        format!("{}h", hours)
    } else {
        format!("{}h {}m", hours, mins)
    }
}

pub fn preflight_summary(preflight: &OvernightPreflight) -> String {
    format!(
        "Usage risk: {} (confidence: {}). Projected end: {}. Resources: {}. Git: {}.",
        preflight.usage.risk,
        preflight.usage.confidence,
        match (
            preflight.usage.projected_end_min_percent,
            preflight.usage.projected_end_max_percent,
        ) {
            (Some(min), Some(max)) => format!("{:.0}% to {:.0}%", min, max),
            _ => "unknown".to_string(),
        },
        resource_summary(&preflight.resources),
        git_summary(&preflight.git),
    )
}
