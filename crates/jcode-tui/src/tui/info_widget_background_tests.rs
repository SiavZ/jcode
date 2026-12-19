// Purpose: Check compact summaries and standalone task cards across empty, active and finished sessions.
// Invariants: Prioritize actionable tasks and preserve progress rows, overflow and the shared summary across render modes.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/info_widget_background_tests.rs
// ├── crates/jcode-tui/src/tui/info_widget_data.rs
// ├── crates/jcode-tui/src/tui/info_widget_frame.rs
// ├── crates/jcode-tui/src/tui/info_widget_selection.rs
// ├── crates/jcode-tui/src/tui/info_widget_swarm_background.rs
// ├── crates/jcode-tui/src/tui/info_widget_tests.rs
// ├── crates/jcode-tui/src/tui/status_rows.rs
// └── external: ratatui [test]
use super::*;

#[test]
fn background_widget_handles_empty_and_large_task_lists() {
    // No background info: renders nothing.
    let data = InfoWidgetData::default();
    assert!(super::super::render_background_widget(&data, Rect::new(0, 0, 40, 4)).is_empty());

    // running_count == 0: summary is suppressed even if stale task names linger.
    let info = BackgroundInfo {
        running_count: 0,
        running_tasks: vec!["stale".to_string()],
        ..Default::default()
    };
    assert!(super::super::render_background_compact(&info, 40).is_empty());

    // Large task list: summary + 3 rows + overflow line, no panic at tiny width.
    let info = BackgroundInfo {
        running_count: 200,
        running_tasks: (0..200).map(|i| format!("task-{i}")).collect(),
        progress_detail: Some("42% · working".to_string()),
        ..Default::default()
    };
    let data = InfoWidgetData {
        background_info: Some(info.clone()),
        ..Default::default()
    };
    let framed = super::super::render_background_widget(&data, Rect::new(0, 0, 40, 8));
    assert_eq!(
        framed.lines.len(),
        6,
        "6 task rows; summary and overflow on the border"
    );
    let text = lines_text(&framed.all_lines());
    assert!(text.contains("200 running"), "got: {text}");
    assert!(text.contains("+194 more"), "got: {text}");
    // Zero-size rect must not panic (row width clamps to a minimum).
    let _ = super::super::render_background_widget(&data, Rect::new(0, 0, 0, 0));
}

#[test]
fn background_widget_renders_session_task_rows_with_progress() {
    use crate::tui::{BackgroundTaskRow, BackgroundTaskRowStatus};
    let row = |id: &str, label: &str, percent: Option<f32>, status| BackgroundTaskRow {
        task_id: id.to_string(),
        label: label.to_string(),
        percent,
        status,
        completed_at: None,
    };
    let info = BackgroundInfo {
        rows: vec![
            row(
                "a",
                "integration tests",
                Some(30.0),
                BackgroundTaskRowStatus::Failed,
            ),
            row(
                "b",
                "release build",
                Some(100.0),
                BackgroundTaskRowStatus::Completed,
            ),
            row(
                "c",
                "cargo test",
                Some(50.0),
                BackgroundTaskRowStatus::Running,
            ),
        ],
        ..Default::default()
    };
    let data = InfoWidgetData {
        background_info: Some(info.clone()),
        ..Default::default()
    };
    assert!(data.has_data_for(WidgetKind::BackgroundTasks));

    let framed = super::super::render_background_widget(&data, Rect::new(0, 0, 40, 8));
    let rows: Vec<String> = framed
        .lines
        .iter()
        .map(|line| line.spans.iter().map(|s| s.content.as_ref()).collect())
        .collect();
    assert_eq!(
        rows,
        vec![
            "◌ cargo test  ━━━╺── 50%",
            "✓ release build  ━━━━━━ 100%",
            "× integration tests  ━━──── failed",
        ]
    );
    let title = lines_text(framed.title.as_slice());
    assert!(title.contains("Background · 1 running"), "got: {title}");

    // Height-limited: newest rows first, the rest collapse into the footer.
    let framed = super::super::render_background_widget(&data, Rect::new(0, 0, 40, 1));
    assert_eq!(framed.lines.len(), 1);
    assert!(lines_text(&framed.all_lines()).contains("+2 more"));

    // Only finished tasks: still renders, without a running count.
    let finished = InfoWidgetData {
        background_info: Some(BackgroundInfo {
            rows: vec![row(
                "b",
                "release build",
                None,
                BackgroundTaskRowStatus::Completed,
            )],
            ..Default::default()
        }),
        ..Default::default()
    };
    let framed = super::super::render_background_widget(&finished, Rect::new(0, 0, 40, 4));
    assert_eq!(lines_text(framed.title.as_slice()), "⏳ \nBackground");

    // Compact (overview) form mirrors its computed height.
    let compact = super::super::render_background_compact(&info, 40);
    assert_eq!(compact.len(), 4);
}

#[test]
fn running_background_task_outranks_passive_stat_widgets() {
    use crate::tui::{BackgroundTaskRow, BackgroundTaskRowStatus};
    let row = |status| BackgroundTaskRow {
        task_id: "t".to_string(),
        label: "cargo test".to_string(),
        percent: Some(10.0),
        status,
        completed_at: None,
    };
    let with = |status| InfoWidgetData {
        background_info: Some(BackgroundInfo {
            rows: vec![row(status)],
            ..Default::default()
        }),
        ..Default::default()
    };
    for status in [
        BackgroundTaskRowStatus::Running,
        BackgroundTaskRowStatus::Failed,
    ] {
        let data = with(status);
        let bg = data.effective_priority(WidgetKind::BackgroundTasks);
        assert!(bg < data.effective_priority(WidgetKind::KvCache));
        assert!(bg < data.effective_priority(WidgetKind::ModelInfo));
        assert!(bg < data.effective_priority(WidgetKind::UsageLimits));
    }
    let done = with(BackgroundTaskRowStatus::Completed);
    assert_eq!(
        done.effective_priority(WidgetKind::BackgroundTasks),
        WidgetKind::BackgroundTasks.priority()
    );
}

#[test]
fn background_widget_and_compact_share_summary_format() {
    let info = BackgroundInfo {
        running_count: 4,
        running_tasks: vec![
            "selfdev build".to_string(),
            "train.py".to_string(),
            "cargo test".to_string(),
            "download".to_string(),
        ],
        progress_summary: Some("selfdev build".to_string()),
        progress_detail: Some("[#####-------] 42% · Building (parsed)".to_string()),
        memory_agent_active: false,
        memory_agent_turns: 0,
        rows: Vec::new(),
    };
    let data = InfoWidgetData {
        background_info: Some(info.clone()),
        ..Default::default()
    };

    let framed = super::super::render_background_widget(&data, Rect::new(0, 0, 40, 1));
    let widget_text = lines_text(&framed.all_lines());
    let compact = super::super::render_background_compact(&info, 40);

    // The framed widget carries the summary on its top border and the compact
    // (Overview) form carries it inline on its first row: same summary text.
    let title = lines_text(framed.title.as_slice());
    let compact_head = lines_text(&compact[..1]);
    assert_eq!(title, compact_head);
    assert!(widget_text.contains("+3 more"), "got: {widget_text}");
    assert!(lines_text(&compact).contains("+1 more"));
    assert!(widget_text.contains("Background"), "got: {widget_text}");
    assert!(widget_text.contains("4"), "got: {widget_text}");
    assert!(!widget_text.contains("mem:"), "got: {widget_text}");
    assert!(widget_text.contains("selfdev build"), "got: {widget_text}");
    assert!(widget_text.contains("[#####-------]"), "got: {widget_text}");
    let compact_text = lines_text(&compact);
    assert!(compact_text.contains("train.py"), "got: {compact_text}");
    assert!(compact_text.contains("cargo test"), "got: {compact_text}");
}
