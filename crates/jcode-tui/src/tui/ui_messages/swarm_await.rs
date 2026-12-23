// Purpose: Summarize and render the result of waiting for swarm agents.
// Invariants: Show each agent state once and keep the summary on one row.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/ui_messages/swarm_await.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-tui-messages/src/cache.rs
// ├── crates/jcode-tui-render/src/lib.rs
// ├── crates/jcode-tui-style/src/theme.rs
// ├── crates/jcode-tui/src/tui/markdown.rs
// └── crates/jcode-tui/src/tui/ui_messages/todo_palette.rs
use super::*;

pub(crate) fn compact_swarm_await_summary(message: &str) -> String {
    let body = message
        .trim()
        .strip_prefix("🐝 **Swarm await finished**")
        .map(str::trim)
        .unwrap_or_else(|| message.trim());
    // Preserve wait-level recovery/timeout results independently of member
    // statuses. Recovery deduplicates workers, so member counts cannot stand in
    // for the number of waits recovered after a restart.
    let header = body
        .lines()
        .take_while(|line| {
            !matches!(
                line.trim(),
                "Member statuses:" | "Recent outputs:" | "Completion reports:"
            )
        })
        .collect::<Vec<_>>()
        .join("\n");
    let recovered = header
        .split_once("Recovered ")
        .and_then(|(_, rest)| rest.split_once(" swarm wait(s) after restart: "))
        .and_then(|(count, rest)| {
            let parse_count = |text: &str| match text.parse::<usize>() {
                Ok(count) => Some(count),
                Err(error) => {
                    crate::logging::debug(&format!("Invalid recovered swarm wait count: {error}"));
                    None
                }
            };
            let count = parse_count(count)?;
            let (completed, rest) = rest.split_once(" completed, ")?;
            let completed = parse_count(completed)?;
            let (timed_out, _) = rest.split_once(" timed out.")?;
            let timed_out = parse_count(timed_out)?;
            Some(format!(
                "recovered {count} waits · {completed} completed, {timed_out} timed out"
            ))
        });
    let wait_outcome = recovered.or_else(|| {
        header
            .contains("Timed out.")
            .then(|| "timed out".to_string())
    });
    let mut done = 0usize;
    let mut total = 0usize;
    let mut in_statuses = false;
    // A checkmark means the await target matched, not that the worker succeeded.
    let mut outcomes = std::collections::BTreeMap::<&str, usize>::new();
    let mut unmatched = Vec::<(String, &str)>::new();

    for line in body.lines() {
        let line = line.trim();
        if line == "Member statuses:" {
            in_statuses = true;
            continue;
        }
        if in_statuses
            && (line == "Recent outputs:"
                || line == "Completion reports:"
                || line.ends_with("reports:"))
        {
            break;
        }
        if !in_statuses || line.is_empty() {
            continue;
        }
        if line.starts_with('✓') || line.starts_with('✗') {
            total += 1;
            let status = line
                .rsplit_once(" (")
                .and_then(|(_, status)| status.strip_suffix(')'))
                .unwrap_or("unknown");
            let status = match status {
                "completed" | "ready" | "failed" | "stopped" | "running" | "busy" | "pending"
                | "blocked" | "cancelled" => status,
                _ => "unknown",
            };
            // Old recovered notifications incorrectly checkmarked unknown
            // workers. Do not perpetuate that false match in persisted history.
            let matched = line.starts_with('✓') && status != "unknown";
            done += usize::from(matched);
            if !matched {
                let name = line
                    .trim_start_matches(['✓', '✗'])
                    .trim()
                    .rsplit_once(" (")
                    .map(|(name, _)| name.trim())
                    .unwrap_or("?");
                unmatched.push((name.to_string(), status));
            }
            *outcomes.entry(status).or_default() += 1;
        }
    }

    let member_outcome = if total > 0 {
        let outcomes = outcomes
            .into_iter()
            .map(|(status, count)| format!("{count} {status}"))
            .collect::<Vec<_>>()
            .join(", ");
        format!("{done}/{total} matched · {outcomes}")
    } else {
        "outcome unknown".to_string()
    };
    // A timeout while every unmatched worker is still active is the healthy
    // case: show who is still working rather than an alarming "timed out".
    let still_working = !unmatched.is_empty()
        && unmatched
            .iter()
            .all(|(_, status)| matches!(*status, "running" | "busy" | "pending"));
    let wait_outcome = match wait_outcome {
        Some(outcome) if outcome == "timed out" && still_working => Some(format!(
            "still working: {}",
            unmatched
                .iter()
                .map(|(name, status)| format!("{name} {status}"))
                .collect::<Vec<_>>()
                .join(", ")
        )),
        other => other,
    };
    match wait_outcome {
        Some(wait_outcome) if total == 0 => {
            format!("{wait_outcome} · member outcome unknown")
        }
        Some(wait_outcome) => format!("{wait_outcome} · {member_outcome}"),
        None => member_outcome,
    }
}

fn style_swarm_await_token(token: &str) -> Style {
    let trimmed = token.trim();
    if trimmed == "timed out"
        || trimmed.ends_with(" timed out")
        || trimmed.ends_with(" blocked")
        || trimmed.starts_with("interrupted by gateway restart")
    {
        Style::default().fg(todo_warning_color())
    } else if trimmed.ends_with(" failed") || trimmed.ends_with(" cancelled") {
        Style::default().fg(todo_failure_color())
    } else if trimmed.ends_with(" completed") || trimmed.ends_with(" ready") {
        Style::default().fg(todo_score_color())
    } else if let Some((done, total)) = trimmed
        .strip_suffix(" matched")
        .and_then(|counts| counts.split_once('/'))
        .and_then(|(done, total)| Some((done.parse::<usize>().ok()?, total.parse::<usize>().ok()?)))
    {
        if total > 0 && done == total {
            Style::default().fg(todo_score_color())
        } else {
            Style::default().fg(todo_meta_color())
        }
    } else {
        Style::default().fg(todo_meta_color())
    }
}

pub(super) fn render_compact_swarm_await(content: &str, width: u16) -> Vec<Line<'static>> {
    if width == 0 {
        return Vec::new();
    }
    // Older persisted notifications may contain only a checkmark and a count.
    let content = content.split_whitespace().collect::<Vec<_>>().join(" ");
    let content = if content.starts_with('✓') || content == "finished" {
        "outcome unknown".to_string()
    } else {
        content
    };
    let sep_style = Style::default().fg(dim_color());
    let mut spans = vec![
        Span::styled("🐝 ", Style::default().fg(todo_warning_color())),
        Span::styled("Swarm await", Style::default().fg(todo_label_color())),
    ];
    for segment in content.split(" · ") {
        spans.push(Span::styled(" · ", sep_style));
        for (idx, part) in segment.split(", ").enumerate() {
            if idx > 0 {
                spans.push(Span::styled(", ", sep_style));
            }
            spans.push(Span::styled(
                part.to_string(),
                style_swarm_await_token(part),
            ));
        }
    }
    let line = Line::from(spans);
    let mut lines = vec![super::truncate_line_with_ellipsis_to_width(
        &line,
        width as usize,
    )];
    if markdown::center_code_blocks() {
        left_pad_lines_for_centered_mode(&mut lines, width);
    }
    lines
}
