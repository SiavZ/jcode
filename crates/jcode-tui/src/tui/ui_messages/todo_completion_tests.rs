// Purpose: Check completion rows, gates, future work and age refresh.
// Invariants: Render from saved snapshots, as the transcript does.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/ui_messages/todo_completion_tests.rs
// ├── crates/jcode-base/src/config.rs
// ├── crates/jcode-tui-messages/src/message.rs
// ├── crates/jcode-tui-style/src/color.rs
// ├── crates/jcode-tui-style/src/lib.rs
// ├── crates/jcode-tui/src/tui/ui_messages/system_message.rs
// ├── crates/jcode-tui/src/tui/ui_messages/todo_card.rs
// ├── crates/jcode-tui/src/tui/ui_messages/todo_completion.rs
// ├── crates/jcode-tui/src/tui/ui_messages/todo_palette.rs
// └── crates/jcode-tui/src/tui/ui_messages/todo_payload.rs
use super::*;

#[test]
fn future_directions_follow_the_finished_rows_without_moving_the_age() {
    let content = serde_json::json!({
        "todo_completion_version": 1,
        "completed_at": chrono::Utc::now(),
        "todos": [{"id":"1","content":"Check readback","status":"completed","priority":"high","group":"bootstrap"}],
        "plan": {"title":"Host I/O", "future_work":[
            {"name":"Check readback", "relevance":"requested", "promoted_in":1},
            {"name":"Inspect hardware", "relevance":"necessary"},
            {"name":"Compare alternatives", "relevance":"related", "promoted_in":1},
            {"name":"Document 界\nassumptions in the walkthrough", "relevance":"optional"}
        ]}
    }).to_string();
    let mut snapshot = DisplayMessage::system(content.clone());
    snapshot.title = Some("Todo completion".into());
    let card = DisplayMessage::todos(content);
    let payload = TodoCardPayload::parse(&card.content).unwrap();
    let mode = crate::config::DiffDisplayMode::Off;
    for width in 1..=100 {
        let lines = render_with_gate_diagnostics(&snapshot, width, false).unwrap();
        // The transcript card frames this body; the frame has its own test.
        let compact = render_todo_card(&payload, width, true, None);
        assert_eq!(lines.len(), 7, "width {width}");
        assert_eq!(compact.len(), 6, "width {width}");
        assert!(
            lines
                .iter()
                .chain(&compact)
                .all(|l| l.width() <= width as usize)
        );
        if width == 80 {
            assert!(lines[1].to_string().contains("finished"));
            for heading in [&lines[2], &compact[1]] {
                assert_eq!(heading.to_string().trim(), "Future directions");
                for span in heading
                    .spans
                    .iter()
                    .filter(|s| !s.content.trim().is_empty())
                {
                    assert_eq!(
                        span.style.fg,
                        Some(jcode_tui_style::theme::header_icon_color())
                    );
                    assert_ne!(span.style.fg, Some(todo_group_color()));
                    assert!(span.style.add_modifier.contains(Modifier::BOLD));
                }
            }
            for (i, (expected, color)) in [
                ("● [requested]  Check readback", todo_failure_color()),
                ("◌ [necessary]  Inspect hardware", rgb(245, 150, 65)),
                ("● [related]    Compare alternatives", rgb(235, 210, 85)),
                (
                    "○ [optional]   Document 界 assumptions in the walkthrough",
                    rgb(105, 205, 120),
                ),
            ]
            .into_iter()
            .enumerate()
            {
                for row in [&lines[i + 3], &compact[i + 2]] {
                    assert_eq!(row.to_string().trim(), expected);
                    let badge = row
                        .spans
                        .iter()
                        .find(|s| s.content.starts_with('['))
                        .unwrap();
                    let dot = row
                        .spans
                        .iter()
                        .find(|s| !s.content.trim().is_empty())
                        .unwrap();
                    assert_eq!(
                        dot.style.fg,
                        Some(if expected.starts_with('◌') {
                            todo_warning_color()
                        } else {
                            jcode_tui_style::theme::info_color()
                        })
                    );
                    assert_eq!(badge.style.fg, Some(color));
                    assert!(badge.style.add_modifier.contains(Modifier::BOLD));
                    assert_eq!(
                        row.spans.last().unwrap().style.fg,
                        Some(jcode_tui_style::theme::info_color())
                    );
                }
            }
        }
        if width == 32 {
            assert!(
                lines[6]
                    .to_string()
                    .starts_with("○ [optional]   Document 界")
            );
            assert!(lines[6].to_string().ends_with('…'));
        }
        if width == 18 {
            assert_eq!(lines[2].to_string(), "Future directions");
            assert_eq!(lines[5].to_string(), "● related Compare…");
            assert!(lines[5].spans.iter().any(|span| {
                span.content == "related " && span.style.fg == Some(rgb(235, 210, 85))
            }));
        }
    }
    assert!(
        !render_pinned_todos_message(&card, 80, mode)
            .iter()
            .any(|l| l.to_string().contains("Future directions"))
    );
}

#[test]
fn todo_completion_plan_title_precedes_lanes_and_age() {
    let mut msg = DisplayMessage::system(serde_json::json!({
        "todo_completion_version": 1,
        "plan": {"title": "  Ship\n界 fix  "},
        "todos": [
            {"id":"a", "content":"Hidden", "status":"completed", "priority":"high", "group":"main"},
            {"id":"b", "content":"Hidden", "status":"completed", "priority":"high", "group":"markdown"}
        ],
        "completed_at": chrono::Utc::now()
    }).to_string());
    msg.title = Some("Todo completion".into());
    for width in 1..100 {
        let lines = render_with_gate_diagnostics(&msg, width, false).unwrap();
        assert_eq!(lines.len(), 3);
        assert!(lines.iter().all(|line| line.width() <= width as usize));
        if width >= 60 {
            assert_eq!(lines[0].to_string(), "Ship 界 fix");
            assert!(lines[1].to_string().starts_with("✓ main"));
            assert!(!lines[1].to_string().contains("finished"));
            assert!(lines[2].to_string().contains("finished"));
        }
    }
    for title in [serde_json::Value::Null, serde_json::json!(" \n\t ")] {
        msg.content = serde_json::json!({
            "todo_completion_version": 1, "plan": {"title": title}
        })
        .to_string();
        let lines = render_with_gate_diagnostics(&msg, 80, false).unwrap();
        assert_eq!(lines.len(), 1);
    }
}

#[test]
fn todo_completion_categories_are_unique_and_above_cards() {
    use crate::todo::{GateObservation, GateObservationKind::*};
    let observations: Vec<_> = [
        ClosedFeedbackLoop,
        FeedbackLoopTraceability,
        ClosedFeedbackLoop,
        IntentUnderstanding,
        FeedbackLoopRelevance,
        FeedbackLoopCoverage,
    ]
    .into_iter()
    .map(|kind| GateObservation {
        kind,
        group: Some("hidden group".into()),
        state: Some("hidden state".into()),
    })
    .collect();
    assert!(render_gate_categories(&[], 80).is_empty());
    for width in [1, 20, 40, 80] {
        let lines = render_gate_categories(&observations, width);
        assert_eq!(lines.len(), 6);
        assert!(lines.iter().all(|line| line.width() <= width));
    }
    let mut msg = DisplayMessage::system(serde_json::json!({
        "todo_completion_version": 1, "observations": observations,
        "todos": [{"id":"done", "content":"Completed work", "status":"completed", "priority":"high"}],
        "plan": {}, "goals": []
    }).to_string());
    msg.title = Some("Todo completion".into());
    let hidden = render_with_gate_diagnostics(&msg, 80, false).unwrap();
    assert_eq!(hidden.len(), 1);
    assert!(!hidden[0].to_string().contains("gates"));
    let lines = render_with_gate_diagnostics(&msg, 80, true).unwrap();
    let categories = render_gate_categories(&observations, 80);
    assert_eq!(&lines[1..7], categories.as_slice());
    assert_eq!(lines.len(), 7);
    assert_eq!(lines[0].to_string(), "✓ Todo completion  ●");
    let text = lines
        .iter()
        .map(ToString::to_string)
        .collect::<Vec<_>>()
        .join("\n");
    assert_eq!(text.matches("• Feedback loop closure").count(), 1);
    assert!(text.contains("• Requirement-to-check traceability"));
    assert!(!text.contains("hidden group"));
    assert!(!text.contains("hidden state"));
    assert!(!text.contains("flagged"));
    assert!(!text.contains("Run every"));
}

#[test]
fn todo_completion_reuses_styled_chat_dots_at_all_widths() {
    let mut msg = DisplayMessage::system(
        serde_json::json!({
            "todo_completion_version": 1,
            "todos": [{"id": "done", "content": "Completed work", "status": "completed",
                "priority": "high", "completion_confidence": "verified"}],
            "plan": {},
            "goals": []
        })
        .to_string(),
    );
    msg.title = Some("Todo completion".into());
    for width in [1, 2, 10, 20, 40, 80] {
        let lines = render_system_message(&msg, width, crate::config::DiffDisplayMode::Off);
        assert_eq!(lines.len(), 1);
        if width >= 20 {
            assert_eq!(lines[0].to_string(), "✓ Todo completion  ●");
            assert!(
                lines[0]
                    .spans
                    .iter()
                    .any(|span| span.content == "●" && span.style.fg == Some(rgb(100, 180, 100)))
            );
        }
        assert!(
            !lines
                .iter()
                .any(|line| line.to_string().contains("Completed work"))
        );
        assert!(lines.iter().all(|line| line.width() <= width as usize));
    }
}

#[test]
fn todo_completion_hides_intent_and_fits_inline_dots() {
    for state in ["uncertain", "partial", "clear", "complete"] {
        let mut msg = DisplayMessage::system(serde_json::json!({
            "todo_completion_version": 1,
            "todos": [{"id":"done", "content":"Finished 界 work", "status":"completed", "priority":"high", "details":"Hidden description"}],
            "plan": {"understands_user_intent":state, "user_intention":"  Ship\n the fix 界  "},
            "goals": []
        }).to_string());
        msg.title = Some("Todo completion".into());
        let recorded = msg.content.clone();
        for width in [1, 2, 8, 15, 16, 24, 40, 80] {
            let lines = render(&msg, width, crate::config::DiffDisplayMode::Off).unwrap();
            assert_eq!(lines.len(), 1, "header must never wrap");
            assert!(lines.iter().all(|line| line.width() <= width as usize));
            let header = lines[0].to_string();
            if width >= 24 {
                assert_eq!(header, "✓ Todo completion  ●");
            }
            let text = lines
                .iter()
                .map(ToString::to_string)
                .collect::<Vec<_>>()
                .join("\n");
            assert!(!text.contains("Finished"));
            assert!(!text.contains("Hidden"));
            assert!(!text.contains("Ship"));
            assert!(!text.contains(&format!("Intent {state}")));
            assert_eq!(msg.content, recorded);
        }
    }
}

#[test]
fn todo_completion_missing_intent_never_substitutes_understanding_state() {
    for intention in [None, Some(" \n\t ")] {
        let mut msg = DisplayMessage::system(
            serde_json::json!({
                "todo_completion_version":1,
                "todos":[{"id":"done","content":"Finished","status":"completed","priority":"high"}],
                "plan":{"understands_user_intent":"clear","user_intention":intention}
            })
            .to_string(),
        );
        msg.title = Some("Todo completion".into());
        let lines = render(&msg, 80, crate::config::DiffDisplayMode::Off).unwrap();
        assert_eq!(lines[0].to_string(), "✓ Todo completion  ●");
        assert_eq!(lines.len(), 1);
    }
}

#[test]
fn todo_completion_many_dots_stay_on_one_row_and_keep_terminal_statuses() {
    for count in [0, 2, 12, 100] {
        let todos: Vec<_> = (0..count)
            .map(|index| {
                serde_json::json!({
                    "id":index.to_string(), "content":"Hidden task", "priority":"high",
                    "status":if index == 1 { "cancelled" } else { "completed" }
                })
            })
            .collect();
        let mut msg = DisplayMessage::system(
            serde_json::json!({
                "todo_completion_version":1,"todos":todos,
                "plan":{"user_intention":"Do not render me"}
            })
            .to_string(),
        );
        msg.title = Some("Todo completion".into());
        for width in 1..120 {
            let lines = render(&msg, width, crate::config::DiffDisplayMode::Off).unwrap();
            assert_eq!(lines.len(), 1);
            assert!(lines[0].width() <= width as usize);
            assert!(!lines[0].to_string().contains("Do not render me"));
        }
        if count == 2 {
            let lines = render(&msg, 80, crate::config::DiffDisplayMode::Off).unwrap();
            assert_eq!(lines[0].to_string(), "✓ Todo completion  ●○");
        }
    }
}

#[test]
fn todo_completion_groups_finished_tasks_by_lane_without_item_or_intent_text() {
    let mut msg = DisplayMessage::system(serde_json::json!({
        "todo_completion_version":1,
        "todos":[
            {"id":"a","content":"Hidden item A","status":"completed","priority":"high","group":" Rendering 界 ","stage":1},
            {"id":"b","content":"Hidden item B","status":"completed","priority":"high","group":"Tests","stage":1},
            {"id":"c","content":"Hidden item C","status":"cancelled","priority":"high","group":"Rendering\n界","stage":2},
            {"id":"d","content":"Hidden item D","status":"completed","priority":"high","group":"  "}
        ],
        "plan":{"user_intention":"Hidden long intention"}
    }).to_string());
    msg.title = Some("Todo completion".into());
    let saved = msg.content.clone();
    let lines = render(&msg, 80, crate::config::DiffDisplayMode::Off).unwrap();
    assert_eq!(
        lines.iter().map(ToString::to_string).collect::<Vec<_>>(),
        [
            "✓ Rendering 界  ●○",
            "✓ Tests         ●",
            "✓ other         ●"
        ]
    );
    let dot_columns: Vec<_> = lines
        .iter()
        .map(|line| {
            let text = line.to_string();
            text.split('●').next().unwrap().width()
        })
        .collect();
    assert!(dot_columns.iter().all(|column| *column == dot_columns[0]));
    for line in &lines {
        assert!(
            line.spans.iter().any(|span| {
                span.content == "✓ " && span.style.fg == Some(todo_score_color())
            })
        );
        assert!(line.spans.iter().any(|span| {
            span.style.fg == Some(todo_group_color())
                && span.style.add_modifier.contains(Modifier::BOLD)
        }));
    }
    for width in 1..90 {
        let lines = render(&msg, width, crate::config::DiffDisplayMode::Off).unwrap();
        assert_eq!(lines.len(), 3);
        for line in lines {
            assert!(line.width() <= width as usize, "width={width}, {line}");
            let text = line.to_string();
            assert!(!text.contains("Hidden") && !text.contains("Todo completion"));
            if width >= 4 {
                assert!(text.contains('●') || text.contains('○'), "{text}");
            }
        }
    }
    assert_eq!(saved, msg.content);
}

#[test]
fn todo_completion_refresh_age_in_line_updates_cached_timestamp_and_delays() {
    let completed_at = chrono::DateTime::parse_from_rfc3339("2026-11-28T07:00:00Z")
        .unwrap()
        .with_timezone(&chrono::Utc);
    let mut msg = DisplayMessage::system(
        serde_json::json!({
            "todo_completion_version": 1,
            "todos": [{"id": "a", "content": "Hidden", "status": "completed", "priority": "high", "group": "main"}],
            "completed_at": completed_at
        })
        .to_string(),
    );
    msg.title = Some("Todo completion".into());
    assert_eq!(super::completed_at(&msg), Some(completed_at));

    let mut line = Line::from(vec![
        Span::raw("✓ main  ●"),
        Span::styled("  finished 0s ago", Style::default().fg(todo_meta_color())),
    ]);
    let five_secs_later = completed_at + chrono::Duration::seconds(5);
    assert!(refresh_age_in_line(
        &mut line,
        completed_at,
        five_secs_later,
        80
    ));
    assert_eq!(line.to_string(), "✓ main  ●  finished 5s ago");
    assert_eq!(
        next_age_change_delay(completed_at, five_secs_later),
        std::time::Duration::from_secs(1)
    );

    let two_mins_later = completed_at + chrono::Duration::seconds(125);
    assert!(refresh_age_in_line(
        &mut line,
        completed_at,
        two_mins_later,
        80
    ));
    assert_eq!(line.to_string(), "✓ main  ●  finished 2m ago");
    assert_eq!(
        next_age_change_delay(completed_at, two_mins_later),
        std::time::Duration::from_secs(55)
    );
}

#[test]
fn todo_completion_legacy_and_unknown_payloads_fall_back() {
    for content in [
        "# Todo completion report\n\nHistoric Markdown evidence",
        r#"{"todo_completion_version":2,"todos":[],"plan":{},"goals":[]}"#,
        "malformed snapshot",
    ] {
        let mut msg = DisplayMessage::system(content.to_owned());
        msg.title = Some("Todo completion".into());
        assert!(render(&msg, 40, crate::config::DiffDisplayMode::Off).is_none());
        assert!(!render_system_message(&msg, 40, crate::config::DiffDisplayMode::Off).is_empty());
    }
}
