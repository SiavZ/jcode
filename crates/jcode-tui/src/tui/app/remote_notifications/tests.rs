// Purpose: Exercise compact plan, task, completion and direct message rendering.
// Invariants: Preserve expandable detail and avoid redundant labels in collapsed rows.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/remote_notifications/tests.rs
// ├── crates/jcode-base/src/config.rs
// ├── crates/jcode-base/src/id.rs
// ├── crates/jcode-protocol/src/notifications.rs
// ├── crates/jcode-tui-messages/src/lib.rs
// ├── crates/jcode-tui/src/tui/app/remote_notifications.rs
// ├── crates/jcode-tui/src/tui/app/remote_notifications/content.rs
// ├── crates/jcode-tui/src/tui/app/remote_notifications_presentation.rs
// └── crates/jcode-tui/src/tui/ui.rs
use super::{compact_plan_message_body, present_swarm_notification};
use crate::protocol::NotificationType;
#[test]
fn completion_rows_show_lane_progress_and_report_not_generic_intro() {
    let tldr_of = |content: &str| {
        jcode_tui_messages::parse_collapsible_swarm_content(content)
            .expect("completion is collapsible")
            .tldr
            .to_string()
    };
    let compact = "Agent tulip finished their work and is ready for more.\n\nFinal response:\nNo report captured.";
    let compact_row = super::swarm_delivery_display_message(compact).expect("compact completion");
    assert_eq!(compact_row.title.as_deref(), Some("Swarm · tulip"));
    assert!(!tldr_of(&compact_row.content).contains("No report captured."));
    let handoff = "Agent panda finished their work and is ready for more.\n\nLane plan:\nPhase 2 · resident-query-archive: 1/2 completed\n- [completed] Archive\n- [pending] Upload cap\n\nFinal response:\n\nReadback verified.\nMore detail.";
    let restored = super::swarm_delivery_display_message(handoff).expect("swarm row");
    assert_eq!(restored.title.as_deref(), Some("Swarm · panda"));
    assert_eq!(
        tldr_of(&restored.content),
        "resident-query-archive 1/2 · Readback verified."
    );
    assert_eq!(super::swarm_display_full_body(&restored.content), handoff);

    // Live notifications agree, and a sender tldr replaces the derived line.
    let live = |tldr: Option<&str>| {
        present_swarm_notification(
            "panda",
            &NotificationType::Message {
                scope: Some("swarm".to_string()),
                channel: None,
                tldr: tldr.map(str::to_string),
            },
            handoff,
            false,
        )
    };
    assert_eq!(live(None).message, restored.content);
    assert_eq!(
        tldr_of(&live(Some("Cap raised")).message),
        "resident-query-archive 1/2 · Cap raised"
    );

    let lines =
        crate::tui::ui::render_swarm_message(&restored, 60, crate::config::DiffDisplayMode::Off);
    assert_eq!(lines.len(), 1);
    assert!(lines[0].width() <= 60);
    let text: String = lines[0].spans.iter().map(|s| s.content.as_ref()).collect();
    assert!(
        text.starts_with(&format!(
            "{} resident-query-archive 1/2",
            crate::id::session_icon("panda")
        )),
        "unexpected completion preview: {text:?}"
    );
    assert!(!text.contains("finished their work"));

    // Abnormal outcomes stay visible, extra lanes are counted, and a
    // handoff with nothing to summarize keeps its original wording.
    let failed = "Agent owl crashed while working.\n\nLane plan:\nparser: 0/1 completed\n- [in_progress] Parse\nPhase 3 · docs: 0/2 completed\n\nFinal response:\nNo final assistant response was captured.";
    let failed = super::swarm_delivery_display_message(failed).expect("swarm row");
    assert_eq!(tldr_of(&failed.content), "parser 0/1 +1 · crashed");
    let bare = "Agent owl finished their work and is ready for more.\n\nLane plan:\nNo lane plan available.\n\nFinal response:\nNo final assistant response was captured.";
    let bare = super::swarm_delivery_display_message(bare).expect("swarm row");
    assert_eq!(
        tldr_of(&bare.content),
        "Agent owl finished their work and is ready for more."
    );
    assert!(super::swarm_delivery_display_message("Agent owl is nice.\n\nReally.").is_none());
}

#[test]
fn compact_plan_message_body_drops_redundant_plan_prefix() {
    assert_eq!(
        compact_plan_message_body("Plan updated by sheep (4 items, v1)"),
        "4 items · v1"
    );
    assert_eq!(
        compact_plan_message_body(
            "Plan updated: task 'issue41-memory-headed' assigned to session_mouse_1774660180567.",
        ),
        "Assigned issue41-memory-headed → mouse"
    );
}

#[test]
fn present_swarm_notification_with_tldr_encodes_collapsed_content() {
    let presentation = present_swarm_notification(
        "sheep",
        &NotificationType::Message {
            scope: Some("dm".to_string()),
            channel: None,
            tldr: Some("fixed the flaky test".to_string()),
        },
        "DM from sheep: The flaky test was caused by a race in the setup helper. I rewrote it to use a barrier and verified 200 consecutive runs pass.",
        false,
    );

    let parsed = jcode_tui_messages::parse_collapsible_swarm_content(&presentation.message)
        .expect("tldr message should encode collapsible content");
    assert!(!parsed.expanded);
    assert_eq!(parsed.tldr, "fixed the flaky test");
    assert!(parsed.body.contains("race in the setup helper"));
    assert!(
        presentation.status_notice.contains("fixed the flaky test"),
        "{}",
        presentation.status_notice
    );
}

#[test]
fn present_swarm_notification_without_tldr_collapses_long_body() {
    let body = "Investigated the parser. ".repeat(20);
    let presentation = present_swarm_notification(
        "sheep",
        &NotificationType::Message {
            scope: Some("dm".to_string()),
            channel: None,
            tldr: None,
        },
        &format!("DM from sheep: {body}\n\nMore details here."),
        false,
    );
    let parsed = jcode_tui_messages::parse_collapsible_swarm_content(&presentation.message)
        .expect("long body must collapse");
    assert!(!parsed.expanded);
    assert!(!parsed.tldr.contains('\n'));
    assert!(parsed.tldr.chars().count() <= jcode_tui_messages::SWARM_INLINE_BODY_MAX_CHARS);
    assert!(parsed.body.contains("More details here."));
}

#[test]
fn swarm_delivery_display_message_collapses_injected_dm() {
    let long = "x".repeat(400);
    let msg = super::swarm_delivery_display_message(&format!("DM from fox: {long}"))
        .expect("dm delivery");
    assert_eq!(msg.role, "swarm");
    assert_eq!(msg.title.as_deref(), Some("DM from fox"));
    let parsed =
        jcode_tui_messages::parse_collapsible_swarm_content(&msg.content).expect("collapsed");
    assert_eq!(parsed.body, long);

    let chan = super::swarm_delivery_display_message("#parser from owl: hi").expect("channel");
    assert_eq!(chan.title.as_deref(), Some("#parser · owl"));
    assert_eq!(chan.content, "hi");

    assert!(super::swarm_delivery_display_message("DM from my boss: please review").is_none());
    assert!(super::swarm_delivery_display_message("hello there").is_none());
}

#[test]
fn present_swarm_notification_without_tldr_keeps_plain_content() {
    let presentation = present_swarm_notification(
        "sheep",
        &NotificationType::Message {
            scope: Some("dm".to_string()),
            channel: None,
            tldr: None,
        },
        "DM from sheep: short note",
        false,
    );
    assert!(jcode_tui_messages::parse_collapsible_swarm_content(&presentation.message).is_none());
    assert_eq!(presentation.message, "short note");
}

#[test]
fn present_swarm_notification_formats_task_assignments_as_tasks() {
    let presentation = present_swarm_notification(
        "sheep",
        &NotificationType::Message {
            scope: Some("dm".to_string()),
            channel: None,
            tldr: None,
        },
        "Task assigned to you by coordinator: Implement compaction asymptotic fixes - You own the compaction task.",
        false,
    );

    assert_eq!(presentation.title, "Task · sheep");
    assert_eq!(
        presentation.message,
        "Implement compaction asymptotic fixes - You own the compaction task."
    );
    assert_eq!(presentation.status_notice, "Task assigned by sheep");
}

#[test]
fn present_swarm_notification_compacts_swarm_await_without_report_prose() {
    let presentation = present_swarm_notification(
        "swarm await",
        &NotificationType::Message {
            scope: Some("swarm_await".to_string()),
            channel: None,
            tldr: None,
        },
        "🐝 **Swarm await finished**\n\nAll members done. All 2 members are done: fox, wolf\n\nMember statuses:\n  ✓ fox (completed)\n  ✓ wolf (completed)\n\nRecent outputs:\n\n--- fox (completed) ---\nParser tests pass.",
        false,
    );

    assert_eq!(presentation.title, "🐝 Swarm await");
    assert_eq!(presentation.message, "2/2 matched · 2 completed");
    assert!(!presentation.message.contains("fox"));
    assert!(!presentation.message.contains("Parser tests"));
    assert_eq!(presentation.status_notice, "🐝 Swarm await finished");
}

#[test]
fn present_swarm_notification_formats_background_task_scope_cleanly() {
    let presentation = present_swarm_notification(
        "background task",
        &NotificationType::Message {
            scope: Some("background_task".to_string()),
            channel: None,
            tldr: None,
        },
        "Background task failed · selfdev-build · exit 101",
        false,
    );

    assert_eq!(presentation.title, "Background task");
    assert_eq!(
        presentation.message,
        "Background task failed · selfdev-build · exit 101"
    );
    assert_eq!(presentation.status_notice, "Background task update");
}

#[test]
fn present_swarm_notification_formats_background_task_progress_notice() {
    let presentation = present_swarm_notification(
        "background task",
        &NotificationType::Message {
            scope: Some("background_task".to_string()),
            channel: None,
            tldr: None,
        },
        "**Background task progress** `bg123` · `bash`\n\n[#####-------] 42% · Running tests (reported)",
        false,
    );

    assert_eq!(presentation.title, "Background task progress");
    assert_eq!(
        presentation.status_notice,
        "Background task · bash · 42% · Running tests"
    );
}

#[test]
fn present_swarm_notification_strips_redundant_dm_prefix() {
    let presentation = present_swarm_notification(
        "sheep",
        &NotificationType::Message {
            scope: Some("dm".to_string()),
            channel: None,
            tldr: None,
        },
        "DM from sheep: I can see your worktree diff.",
        false,
    );

    assert_eq!(presentation.title, "DM from sheep");
    assert_eq!(presentation.message, "I can see your worktree diff.");
    assert_eq!(presentation.status_notice, "DM from sheep");
}

#[test]
fn present_swarm_notification_compacts_plan_titles_and_bodies() {
    let presentation = present_swarm_notification(
        "sheep",
        &NotificationType::Message {
            scope: Some("plan".to_string()),
            channel: None,
            tldr: None,
        },
        "Plan updated by sheep (4 items, v1)",
        false,
    );

    assert_eq!(presentation.title, "Plan · sheep");
    assert_eq!(presentation.message, "4 items · v1");
    assert_eq!(presentation.status_notice, "Swarm plan updated");
}
