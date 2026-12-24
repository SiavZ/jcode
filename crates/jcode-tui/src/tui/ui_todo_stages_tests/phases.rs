// Purpose: Check phase headers, pips, overflow and dimmed later phases.
// Invariants: A todo list without stages renders as a plain checklist.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/ui_todo_stages_tests/phases.rs
// ├── crates/jcode-base/src/config.rs
// ├── crates/jcode-tui-messages/src/message.rs
// ├── crates/jcode-tui-style/src/color.rs
// ├── crates/jcode-tui/src/tui/markdown.rs
// ├── crates/jcode-tui/src/tui/ui_messages/todo_card.rs
// ├── crates/jcode-tui/src/tui/ui_todo_stages_tests.rs
// └── crates/jcode-tui/src/tui/ui_viewport/pinned_todo_areas.rs
use super::*;

#[test]
fn unstaged_list_renders_as_plain_checklist() {
    let todos = vec![
        todo("1", "read types", "completed", None),
        todo("2", "todo schema", "in_progress", None),
        todo("3", "e2e", "pending", None),
    ];
    let rows = render(&todos, &[], 60);
    assert!(rows[0].contains("●●○"), "plain pips expected: {rows:?}");
    assert!(!rows[0].contains("1 "), "no stage numbers: {rows:?}");
    assert!(rows[1].trim_start().starts_with("✓ read types"), "{rows:?}");
}

#[test]
fn header_labels_each_phase_with_its_pips() {
    let todos = vec![
        todo("1", "read types", "completed", Some(1)),
        todo("2", "stage field", "completed", Some(2)),
        todo("3", "pinned band", "in_progress", Some(2)),
        todo("4", "integrate", "pending", Some(3)),
    ];
    let rows = render(&todos, &[], 60);
    eprintln!("{}", rows.join("\n"));
    assert_eq!(
        rows[0].trim(),
        "phase 1 ●  phase 2 ●●  phase 3 ○",
        "{rows:?}"
    );
    let trimmed: Vec<&str> = rows.iter().map(|r| r.trim()).collect();
    // Every phase is listed; ungrouped todos are lanes of their own, each
    // led by its status.
    assert_eq!(
        &trimmed[1..],
        &[
            "●  read types",
            "●  stage field",
            "●  pinned band",
            "○  integrate"
        ],
        "{rows:?}"
    );
    let joined = rows.join("\n");
    for glyph in ['┏', '┃', '┗', '│', '─'] {
        assert!(!joined.contains(glyph), "no lines ({glyph}): {joined}");
    }
}

#[test]
fn stage_pips_compress_proportionally_for_large_stages() {
    let mut todos = Vec::new();
    for i in 0..102 {
        let status = if i < 52 {
            "completed"
        } else if i < 57 {
            "in_progress"
        } else {
            "pending"
        };
        todos.push(todo(&format!("s1-{i}"), "work", status, Some(1)));
    }
    for i in 0..10 {
        let status = if i < 2 { "completed" } else { "pending" };
        todos.push(todo(&format!("s2-{i}"), "next", status, Some(2)));
    }
    todos.push(todo("s3-0", "final", "pending", Some(3)));

    let rows = render(&todos, &[], 80);
    assert_fits(&rows, 80);
    let header = &rows[0];
    assert!(
        !header.contains('/'),
        "large stages should compress dots instead of showing counts: {header}"
    );
    assert!(
        header.contains("1 ") && header.contains("2 ") && header.contains("3 "),
        "{header}"
    );
    let total_dots = header.chars().filter(|&c| c == '●' || c == '○').count();
    assert!(
        total_dots >= 50,
        "should fill header with compressed dots, got {total_dots}: {header}"
    );
    assert!(header.contains('●') && header.contains('○'), "{header}");
}

#[test]
fn collapsed_overflow_prioritizes_live_lanes_without_reordering_full_plan() {
    // The band reads `display.pin_todos`; keep other tests' homes out of it.
    crate::tui::app::tests::pin_test_thread_home();
    let todos = [
        laned("Prepare", "completed", 1, "prep"),
        laned("Audit", "in_progress", 1, "audit"),
        assigned(laned("Build", "in_progress", 2, "compiler"), "fox"),
        laned("Docs", "completed", 2, "docs"),
        assigned(laned("Test", "in_progress", 3, "checks"), "owl"),
    ];
    let agents = [
        agent("fox", "running", None, None),
        agent("owl", "running", None, None),
    ];
    let payload = serde_json::json!({"todos":todos,"agents":agents}).to_string();
    let band = |expanded, height| {
        let (lines, _) = crate::tui::ui::viewport::pinned_todo_band_lines_for_payload(
            Some(&payload),
            expanded,
            crate::config::DiffDisplayMode::Off,
            100,
            height,
        );
        lines
            .into_iter()
            .map(|line| line.to_string())
            .collect::<Vec<_>>()
    };
    let short = band(false, 15);
    assert!(
        short[1].contains("phase 1")
            && short[2].contains("compiler")
            && short[3].contains("checks")
            && short[4].contains("audit"),
        "{short:?}"
    );
    assert!(short[5].contains("+2 more"));
    for rows in [band(true, 60), band(false, 60)] {
        let lanes: Vec<_> = rows
            .iter()
            .filter_map(|line| {
                ["prep", "audit", "compiler", "docs", "checks"]
                    .into_iter()
                    .find(|lane| line.contains(lane))
            })
            .collect();
        assert_eq!(lanes, ["prep", "audit", "compiler", "docs", "checks"]);
    }
}

#[test]
fn finished_phases_keep_their_lanes() {
    let mut todos = grid_todos();
    todos.push(laned("Wrap up", "pending", 3, "release"));
    for todo in todos.iter_mut().take(9) {
        todo.status = "completed".into();
    }
    let rows = render(&todos, &[], 100);
    eprintln!("{}", rows.join("\n"));
    assert_eq!(rows[0].trim(), "phase 1 ●●●●●●  phase 2 ●●●  phase 3 ○");
    assert_eq!(rows.len(), 1 + 6, "every phase keeps its lanes: {rows:?}");
    assert!(rows.iter().any(|r| r.contains("Extract lexer")), "{rows:?}");
    assert!(rows.last().unwrap().contains("Wrap up"), "{rows:?}");
}

#[test]
fn stage_field_parses_loose_values_and_legacy_wave_key() {
    let parse = |key: &str, value: serde_json::Value| -> Option<u32> {
        serde_json::from_value::<TodoItem>(serde_json::json!({
            "content": "x", "status": "pending", "priority": "high", "id": "1", key: value
        }))
        .unwrap()
        .stage
    };
    assert_eq!(parse("stage", serde_json::json!(2)), Some(2));
    assert_eq!(parse("stage", serde_json::json!(2.0)), Some(2));
    assert_eq!(parse("stage", serde_json::json!("3")), Some(3));
    assert_eq!(parse("stage", serde_json::json!("stage 4")), Some(4));
    assert_eq!(parse("wave", serde_json::json!(5)), Some(5));
    assert_eq!(parse("stage", serde_json::json!(0)), None);
    assert_eq!(parse("stage", serde_json::json!("")), None);
    assert_eq!(parse("stage", serde_json::json!(null)), None);
    assert_eq!(parse("stage", serde_json::json!(-1)), None);
}

#[test]
fn lanes_of_later_phases_are_dimmed() {
    crate::tui::markdown::set_center_code_blocks(false);
    let payload = serde_json::json!({ "todos": grid_todos(), "plan": {}, "goals": [] });
    let msg = DisplayMessage::todos(payload.to_string());
    let lines = render_pinned_todos_message(&msg, 100, crate::config::DiffDisplayMode::Off);
    let style_of = |needle: &str| {
        let line = lines
            .iter()
            .find(|line| line.spans.iter().any(|span| span.content.contains(needle)))
            .unwrap();
        line.spans
            .iter()
            .find(|span| span.content.contains(needle))
            .unwrap()
            .style
    };
    let dim = Some(rgb(105, 100, 135));
    assert_ne!(style_of("parser").fg, dim, "active phase lane stays bright");
    assert_eq!(
        style_of("integration").fg,
        dim,
        "later phase lane is dimmed"
    );
    assert_eq!(style_of("Build and commit").fg, dim);
    // Lane names wear their phase label's colour and weight.
    let bold =
        |style: ratatui::style::Style| style.add_modifier.contains(ratatui::style::Modifier::BOLD);
    assert_eq!(style_of("parser").fg, style_of("phase 1").fg);
    assert!(bold(style_of("parser")) && bold(style_of("phase 1")));
    assert_eq!(style_of("integration").fg, style_of("phase 2").fg);
    assert!(!bold(style_of("integration")) && !bold(style_of("phase 2")));
}
