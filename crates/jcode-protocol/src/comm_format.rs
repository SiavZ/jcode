// Purpose: Format plans, channels, context and awaited output and select eligible cleanup targets.
// Invariants: Exclude the owner, honor requested statuses and ownership, and truncate reports on character boundaries.
// Outbound module/file tree:
// crates/jcode-protocol/src/comm_format.rs
// ├── crates/jcode-protocol/src/comm_format/members.rs
// ├── crates/jcode-protocol/src/history.rs
// ├── crates/jcode-protocol/src/plan_status.rs
// ├── crates/jcode-protocol/src/swarm_status.rs
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-protocol/src/comm_format.rs
// ├── crates/jcode-app-core/src/server/comm_await.rs
// ├── crates/jcode-app-core/src/server/comm_await/watcher.rs
// ├── crates/jcode-protocol/src/lib.rs
// └── crates/jcode-protocol/src/protocol_tests/comm_format_awaited.rs
use std::collections::{HashMap, HashSet};

use super::{
    AgentInfo, AwaitedMemberStatus, ContextEntry, HistoryMessage, PlanGraphStatus, SwarmChannelInfo,
};

mod members;
pub use members::*;

pub fn format_comm_plan_followup(summary: &PlanGraphStatus) -> String {
    let mut parts = Vec::new();
    parts.push(format!("active={}", summary.active_ids.len()));
    if !summary.next_ready_ids.is_empty() {
        parts.push(format!("next={}", summary.next_ready_ids.join(", ")));
    }
    if !summary.newly_ready_ids.is_empty() {
        parts.push(format!(
            "newly_ready={}",
            summary.newly_ready_ids.join(", ")
        ));
    }
    parts.join(" · ")
}

pub fn default_comm_cleanup_target_statuses() -> Vec<String> {
    vec![
        "ready".to_string(),
        "completed".to_string(),
        "failed".to_string(),
        "stopped".to_string(),
        "crashed".to_string(),
    ]
}

pub fn default_comm_run_await_statuses() -> Vec<String> {
    vec![
        "ready".to_string(),
        "completed".to_string(),
        "failed".to_string(),
        "stopped".to_string(),
        "crashed".to_string(),
    ]
}

pub fn default_comm_await_target_statuses() -> Vec<String> {
    vec![
        "ready".to_string(),
        "completed".to_string(),
        "stopped".to_string(),
        "failed".to_string(),
        "crashed".to_string(),
    ]
}

pub fn comm_cleanup_candidate_session_ids(
    owner_session_id: &str,
    members: &[AgentInfo],
    target_status: &[String],
    requested_session_ids: &[String],
    force: bool,
) -> Vec<String> {
    let status_filter: HashSet<&str> = target_status.iter().map(String::as_str).collect();
    let requested: HashSet<&str> = requested_session_ids.iter().map(String::as_str).collect();
    let restrict_to_requested = !requested.is_empty();
    let mut ids = members
        .iter()
        .filter(|member| member.session_id != owner_session_id)
        .filter(|member| !restrict_to_requested || requested.contains(member.session_id.as_str()))
        .filter(|member| {
            member
                .status
                .as_deref()
                .is_some_and(|status| status_filter.contains(status))
        })
        .filter(|member| {
            force || member.report_back_to_session_id.as_deref() == Some(owner_session_id)
        })
        .map(|member| member.session_id.clone())
        .collect::<Vec<_>>();
    ids.sort();
    ids
}

pub fn format_comm_context_entries(entries: &[ContextEntry]) -> String {
    if entries.is_empty() {
        "No shared context found.".to_string()
    } else {
        let mut output = String::from("Shared context from other agents:\n\n");
        for entry in entries {
            let from = entry.from_name.as_deref().unwrap_or(&entry.from_session);
            output.push_str(&format!(
                "  {} (from {}): {}\n",
                entry.key, from, entry.value
            ));
        }
        output
    }
}

pub fn format_comm_plan_status(summary: &PlanGraphStatus) -> String {
    let swarm_id = summary.swarm_id.as_deref().unwrap_or("unknown");
    let mut output = format!(
        "Plan status for swarm {}\n\n  Version: {}\n  Items: {}\n",
        swarm_id, summary.version, summary.item_count
    );
    output.push_str(&format!(
        "  Ready: {}\n",
        if summary.ready_ids.is_empty() {
            "(none)".to_string()
        } else {
            summary.ready_ids.join(", ")
        }
    ));
    output.push_str(&format!(
        "  Next up: {}\n",
        if summary.next_ready_ids.is_empty() {
            "(none)".to_string()
        } else {
            summary.next_ready_ids.join(", ")
        }
    ));
    if !summary.newly_ready_ids.is_empty() {
        output.push_str(&format!(
            "  Newly ready: {}\n",
            summary.newly_ready_ids.join(", ")
        ));
    }
    if !summary.blocked_ids.is_empty() {
        output.push_str(&format!("  Blocked: {}\n", summary.blocked_ids.join(", ")));
    }
    if !summary.active_ids.is_empty() {
        output.push_str(&format!("  Active: {}\n", summary.active_ids.join(", ")));
    }
    if !summary.completed_ids.is_empty() {
        output.push_str(&format!(
            "  Completed: {}\n",
            summary.completed_ids.join(", ")
        ));
    }
    if !summary.failed_ids.is_empty() {
        output.push_str(&format!(
            "  Failed (terminal without completing): {}\n",
            summary.failed_ids.join(", ")
        ));
        // Recorded failure reasons (from the durable task progress): a run
        // that burned nodes on e.g. a 401 credential wave must explain itself
        // here instead of only listing ids.
        for id in &summary.failed_ids {
            if let Some(reason) = summary.failed_reasons.get(id) {
                output.push_str(&format!("    {}: {}\n", id, reason));
            }
        }
    }
    if !summary.cycle_ids.is_empty() {
        output.push_str(&format!("  Cycles: {}\n", summary.cycle_ids.join(", ")));
    }
    if !summary.unresolved_dependency_ids.is_empty() {
        output.push_str(&format!(
            "  Missing deps: {}\n",
            summary.unresolved_dependency_ids.join(", ")
        ));
    }

    output
}

pub fn format_comm_context_history(target: &str, messages: &[HistoryMessage]) -> String {
    if messages.is_empty() {
        format!("No conversation history for {}", target)
    } else {
        let mut output = format!(
            "Conversation context for {} ({} messages):\n\n",
            target,
            messages.len()
        );
        for msg in messages {
            let truncated = truncate_history_content(&msg.content, 500);
            output.push_str(&format!("[{}] {}\n\n", msg.role, truncated));
        }
        output
    }
}

/// Truncate on a char boundary. Byte slicing panics when the cut lands inside a
/// multibyte code point (see #573).
fn truncate_history_content(content: &str, max_chars: usize) -> String {
    let mut chars = content.chars();
    let truncated: String = chars.by_ref().take(max_chars).collect();
    if chars.next().is_some() {
        format!("{truncated}...")
    } else {
        truncated
    }
}

pub fn truncate_comm_completion_report(report: &str) -> String {
    const MAX_REPORT_CHARS: usize = 4000;
    let report = report.trim();
    if report.chars().count() <= MAX_REPORT_CHARS {
        return report.to_string();
    }
    let suffix = "\n\n[Report truncated by jcode.]";
    let keep = MAX_REPORT_CHARS.saturating_sub(suffix.chars().count());
    let mut out: String = report.chars().take(keep).collect();
    out.push_str(suffix);
    out
}

pub fn latest_assistant_comm_report(messages: &[HistoryMessage]) -> Option<String> {
    messages.iter().rev().find_map(|message| {
        if message.role != "assistant" {
            return None;
        }
        let report = message.content.trim();
        (!report.is_empty()).then(|| truncate_comm_completion_report(report))
    })
}

pub fn resolve_optional_comm_target_session(
    target: Option<String>,
    current_session: &str,
) -> String {
    match target {
        Some(target) if target == "current" => current_session.to_string(),
        Some(target) => target,
        None => current_session.to_string(),
    }
}

pub fn format_comm_awaited_members_with_reports(
    completed: bool,
    summary: &str,
    members: &[AwaitedMemberStatus],
    reports: &HashMap<String, String>,
) -> String {
    // An any-mode wait can complete while some members are still pending, so
    // only claim "All members done" when every member actually matched.
    let all_done = members.iter().all(|member| member.done);
    let mut output = if completed && all_done {
        format!("All members done. {}\n", summary)
    } else if completed {
        format!("Await satisfied. {}\n", summary)
    } else {
        format!("Await incomplete. {}\n", summary)
    };

    if !members.is_empty() {
        let duplicate_names = duplicate_comm_friendly_names(
            members.iter().map(|member| member.friendly_name.as_deref()),
        );
        output.push_str("\nMember statuses:\n");
        for member in members {
            let name = comm_display_friendly_name(
                member.friendly_name.as_deref(),
                &member.session_id,
                &duplicate_names,
            );
            let icon = if member.done { "✓" } else { "✗" };
            output.push_str(&format!("  {} {} ({})\n", icon, name, member.status));
        }
    }

    let mut report_members: Vec<_> = members
        .iter()
        .filter_map(|member| {
            member
                .completion_report
                .as_ref()
                .or_else(|| reports.get(&member.session_id))
                .map(|report| (member, report))
        })
        .collect();
    report_members.sort_by(|(left, _), (right, _)| left.session_id.cmp(&right.session_id));
    if !report_members.is_empty() {
        let duplicate_names = duplicate_comm_friendly_names(
            members.iter().map(|member| member.friendly_name.as_deref()),
        );
        output.push_str("\nRecent outputs:\n");
        for (member, report) in report_members {
            let name = comm_display_friendly_name(
                member.friendly_name.as_deref(),
                &member.session_id,
                &duplicate_names,
            );
            output.push_str(&format!(
                "\n--- {} ({}) ---\n{}\n",
                name, member.status, report
            ));
        }
    }

    output
}

pub fn format_comm_channels(channels: &[SwarmChannelInfo]) -> String {
    if channels.is_empty() {
        "No swarm channels found.".to_string()
    } else {
        let mut output = String::from("Swarm channels:\n\n");
        for channel in channels {
            output.push_str(&format!(
                "  #{} — {} subscriber{}\n",
                channel.channel,
                channel.member_count,
                if channel.member_count == 1 { "" } else { "s" }
            ));
        }
        output
    }
}

#[cfg(test)]
mod truncation_tests {
    use super::*;

    #[test]
    fn roster_distinguishes_zero_tokens_from_missing_totals() {
        let mut worker = AgentInfo {
            session_id: "worker".to_string(),
            recent_window_secs: Some(10),
            recent_output_tokens: Some(0),
            ..Default::default()
        };
        let roster = format_comm_members("coordinator", std::slice::from_ref(&worker));
        assert!(!roster.contains(" tok/"));
        assert!(!roster.contains(" tok total"));

        worker.recent_total_tokens = Some(0);
        worker.cumulative_total_tokens = Some(0);
        let roster = format_comm_members("coordinator", &[worker]);
        assert!(roster.contains("0 tok/10s"));
        assert!(roster.contains("0 tok total"));
    }

    #[test]
    fn worker_output_uses_recent_output_headings() {
        let roster = format_comm_members(
            "coordinator",
            &[AgentInfo {
                session_id: "worker".to_string(),
                latest_completion_report: Some("Tests passed.".to_string()),
                ..Default::default()
            }],
        );
        assert!(roster.contains("Recent output: Tests passed."));
        assert!(!roster.contains("Report:"));

        let awaited = format_comm_awaited_members_with_reports(
            true,
            "All members done",
            &[AwaitedMemberStatus {
                session_id: "worker".to_string(),
                friendly_name: None,
                status: "completed".to_string(),
                done: true,
                completion_report: Some("Tests passed.".to_string()),
            }],
            &HashMap::new(),
        );
        assert!(awaited.contains("Recent outputs:"));
        assert!(!awaited.contains("Completion reports:"));
    }

    #[test]
    fn history_truncation_handles_multibyte_boundaries() {
        // 600 Vietnamese chars: byte index 500 lands inside a code point.
        let content = "ủ".repeat(600);
        let out = truncate_history_content(&content, 500);
        assert!(out.ends_with("..."));
        assert_eq!(out.trim_end_matches('.').chars().count(), 500);
    }

    #[test]
    fn history_truncation_keeps_short_content_verbatim() {
        assert_eq!(truncate_history_content("hello ủ", 500), "hello ủ");
    }

    #[test]
    fn format_comm_context_history_does_not_panic_on_multibyte() {
        // Craft content whose byte index 500 lands strictly inside a code point:
        // 499 ASCII bytes then a 3-byte char occupying bytes 499..502.
        let content = format!("{}{}", "a".repeat(499), "ủ".repeat(50));
        assert!(
            !content.is_char_boundary(500),
            "probe must straddle a code point"
        );
        let messages = vec![HistoryMessage {
            response_stats: None,
            role: "user".to_string(),
            content,
            tool_calls: None,
            tool_data: None,
        }];
        let out = format_comm_context_history("worker", &messages);
        assert!(out.contains("[user]"));
    }
}
