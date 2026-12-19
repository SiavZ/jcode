// Purpose: Render a catch-up brief for a session as markdown with status, queue position, source session, optional mermaid flow and next actions.
// Invariants: The mermaid flow appears only when the feature is enabled and there are activity steps, shows at most four steps and escapes quotes, newlines and colons.
// Outbound module/file tree:
// crates/jcode-app-core/src/catchup/markdown.rs
// ├── crates/jcode-app-core/src/catchup.rs
// ├── crates/jcode-base/src/config.rs
// ├── crates/jcode-base/src/id.rs
// └── external: chrono [runtime]
use super::*;

pub fn render_markdown(
    session: &Session,
    source_session_id: Option<&str>,
    queue_position: Option<(usize, usize)>,
    brief: &CatchupBrief,
) -> String {
    let display_name = session.display_name().to_string();
    let icon = crate::id::session_icon(&display_name);
    let status_icon = status_icon(&session.status);
    let status_label = status_label(&session.status);
    let updated_ago = format_time_ago(brief.updated_at);
    let source_label = source_session_id
        .and_then(crate::id::extract_session_name)
        .unwrap_or("previous session");

    let mut out = String::new();
    out.push_str("# Catch Up\n\n");
    out.push_str(&format!(
        "**{} {}** · {} **{}** · updated {}\n\n",
        icon, display_name, status_icon, status_label, updated_ago
    ));

    if let Some((index, total)) = queue_position {
        out.push_str(&format!("- Queue: **{} of {}**\n", index, total));
    }
    if source_session_id.is_some() {
        out.push_str(&format!("- From: **{}**\n", source_label));
    }
    out.push_str(&format!("- Session: `{}`\n\n", session.id));

    if crate::config::config().features.mermaid && !brief.activity_steps.is_empty() {
        out.push_str("```mermaid\nflowchart TD\n");
        out.push_str(&format!(
            "    A[\"Why<br/>{}\"]:::status --> B[\"Your last prompt\"]:::user\n",
            mermaid_escape(&brief.reason)
        ));
        let mut prev = 'B';
        for (idx, step) in brief.activity_steps.iter().take(4).enumerate() {
            let node = ((b'C' + idx as u8) as char).to_string();
            out.push_str(&format!(
                "    {}[\"{}\"]:::step\n",
                node,
                mermaid_escape(step)
            ));
            out.push_str(&format!("    {} --> {}\n", prev, node));
            prev = node.chars().next().unwrap_or('B');
        }
        out.push_str(&format!(
            "    {} --> Z[\"Need from you<br/>{}\"]:::decision\n",
            prev,
            mermaid_escape(&brief.needs_from_user)
        ));
        out.push_str("    classDef status fill:#18331f,stroke:#4caf50,color:#d6ffd9;\n");
        out.push_str("    classDef user fill:#1f3659,stroke:#7fb3ff,color:#e8f1ff;\n");
        out.push_str("    classDef step fill:#2b2b33,stroke:#9090a0,color:#f0f0f5;\n");
        out.push_str("    classDef decision fill:#43284f,stroke:#d38cff,color:#fdefff;\n");
        out.push_str("```\n\n");
    }

    out.push_str("## Why this needs attention\n\n");
    out.push_str(&format!("> {}\n\n", brief.reason));
    if !brief.tags.is_empty() {
        out.push_str(&format!(
            "{}\n\n",
            brief
                .tags
                .iter()
                .map(|tag| format!("`{}`", tag))
                .collect::<Vec<_>>()
                .join(" ")
        ));
    }

    out.push_str("## Your last prompt\n\n");
    if let Some(prompt) = brief.last_user_prompt.as_deref() {
        out.push_str(&format!("> {}\n\n", markdown_quote(prompt)));
    } else {
        out.push_str("> No user prompt found in the restored transcript.\n\n");
    }

    out.push_str("## What happened\n\n");
    if brief.activity_steps.is_empty() {
        out.push_str("- No tool activity was reconstructed from the stored transcript.\n\n");
    } else {
        for step in &brief.activity_steps {
            out.push_str(&format!("- {}\n", step));
        }
        out.push('\n');
    }

    out.push_str("## What changed\n\n");
    if brief.files_touched.is_empty() {
        out.push_str("- Files: _no explicit file paths captured_\n");
    } else {
        out.push_str(&format!(
            "- Files: {}\n",
            brief
                .files_touched
                .iter()
                .take(5)
                .map(|path| format!("`{}`", path))
                .collect::<Vec<_>>()
                .join(", ")
        ));
    }
    if brief.tool_counts.is_empty() {
        out.push_str("- Tools: _none captured_\n");
    } else {
        out.push_str(&format!(
            "- Tools: {}\n",
            brief
                .tool_counts
                .iter()
                .take(6)
                .map(|(name, count)| format!("`{}`×{}", name, count))
                .collect::<Vec<_>>()
                .join(" · ")
        ));
    }
    if brief.validation_notes.is_empty() {
        out.push_str("- Validation: _no test/build validation detected_\n\n");
    } else {
        out.push_str("- Validation:\n");
        for note in &brief.validation_notes {
            out.push_str(&format!("  - {}\n", note));
        }
        out.push('\n');
    }

    out.push_str("## Latest agent response\n\n");
    if let Some(response) = brief.latest_agent_response.as_deref() {
        out.push_str(&format!("> {}\n\n", markdown_quote(response)));
    } else {
        out.push_str("> No final assistant response was found.\n\n");
    }

    out.push_str("## Needs from you\n\n");
    out.push_str(&format!("> {}\n\n", brief.needs_from_user));

    out.push_str("## Actions\n\n");
    out.push_str("- **Enter** — continue in this session\n");
    out.push_str("- **/back** — return to the previous session\n");
    out.push_str("- **/catchup next** — jump to the next unfinished handoff\n");
    out.push_str("- **/resume** — browse all sessions normally\n");

    out
}

fn status_icon(status: &SessionStatus) -> &'static str {
    match status {
        SessionStatus::Closed => "🟢",
        SessionStatus::Reloaded => "🔄",
        SessionStatus::Compacted => "🟠",
        SessionStatus::RateLimited => "⏳",
        SessionStatus::Crashed { .. } | SessionStatus::Error { .. } => "🔴",
        SessionStatus::Active => "▶",
    }
}

fn status_label(status: &SessionStatus) -> &'static str {
    match status {
        SessionStatus::Closed => "completed",
        SessionStatus::Reloaded => "reloaded",
        SessionStatus::Compacted => "compacted",
        SessionStatus::RateLimited => "waiting",
        SessionStatus::Crashed { .. } | SessionStatus::Error { .. } => "failed",
        SessionStatus::Active => "active",
    }
}

fn format_time_ago(updated_at: DateTime<Utc>) -> String {
    let delta = Utc::now().signed_duration_since(updated_at);
    if delta.num_seconds() < 60 {
        format!("{}s ago", delta.num_seconds().max(0))
    } else if delta.num_minutes() < 60 {
        format!("{}m ago", delta.num_minutes())
    } else if delta.num_hours() < 24 {
        format!("{}h ago", delta.num_hours())
    } else {
        format!("{}d ago", delta.num_days())
    }
}

fn markdown_quote(text: &str) -> String {
    truncate(text.replace('\n', " ").trim(), 600)
}

fn mermaid_escape(text: &str) -> String {
    text.replace('"', "'")
        .replace('\n', "<br/>")
        .replace(':', " -")
}
