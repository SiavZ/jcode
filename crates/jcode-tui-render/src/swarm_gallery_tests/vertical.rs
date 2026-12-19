// Purpose: Exercise worker icons, active todo priority, selection windows and focused accordion details.
// Invariants: Keep inactive rows collapsed and check expanded output against both terminal dimensions.
// Outbound module/file tree:
// crates/jcode-tui-render/src/swarm_gallery_tests/vertical.rs
// ├── crates/jcode-tui-render/src/swarm_gallery/member.rs
// ├── crates/jcode-tui-render/src/swarm_gallery/vertical.rs
// ├── crates/jcode-tui-render/src/swarm_gallery_tests.rs
// └── external: ratatui [test]
use super::*;

#[test]
fn vertical_strip_empty_renders_nothing() {
    assert!(render_swarm_strip_vertical(&[], 0, true, &hints(), None, 0, 80, 4, 12).is_empty());
}

#[test]
fn vertical_strip_lists_one_agent_per_row_with_icon_and_task() {
    let mut a = member("fox", "running", None, &[]);
    a.icon = Some("🦊".to_string());
    a.task = Some("wire the auth flow".to_string());
    a.todo = Some((3, 9));
    let mut b = member("bee", "completed", None, &[]);
    b.icon = Some("🐝".to_string());
    b.task = Some("audit the webhook path".to_string());
    let lines = render_swarm_strip_vertical(
        &[a, b],
        0,
        false,
        &hints(),
        Some("alt+n controls"),
        0,
        90,
        4,
        12,
    );
    assert_eq!(lines.len(), 2, "one row per agent");
    let row0 = plain_line(&lines[0]);
    let row1 = plain_line(&lines[1]);
    assert!(
        row0.starts_with(&format!("🦊 {}", status_glyph("running", 0))),
        "worker icon replaces the left-edge swarm marker before the spinner: {row0:?}"
    );
    assert!(row0.contains("🦊"), "icon replaces the name: {row0:?}");
    assert!(
        !row0.contains("fox"),
        "name hidden when icon present: {row0:?}"
    );
    assert!(row0.contains("wire the auth flow"), "task shown: {row0:?}");
    assert!(row0.contains("3/9"), "todo counter shown: {row0:?}");
    assert!(row0.contains("1/2 active"), "tally on first row: {row0:?}");
    assert!(
        row0.contains("alt+n controls"),
        "hint on first row: {row0:?}"
    );
    assert!(
        row1.contains("audit the webhook path"),
        "second agent row: {row1:?}"
    );
    assert!(
        !row1.contains("active"),
        "tally only on first row: {row1:?}"
    );
    for line in &lines {
        assert!(line.width() <= 90);
    }
}

#[test]
fn vertical_strip_falls_back_to_name_without_icon() {
    let members = vec![member("zeta", "running", None, &[])];
    let lines = render_swarm_strip_vertical(&members, 0, false, &hints(), None, 0, 80, 4, 12);
    assert!(plain_line(&lines[0]).contains("zeta"));
}

fn todo(content: &str, status: &str) -> GalleryTodo {
    GalleryTodo {
        content: content.to_string(),
        status: status.to_string(),
        tool_intents: Vec::new(),
    }
}

#[test]
fn vertical_strip_prefers_active_todo_over_spawn_prompt() {
    let mut working = member("zeta", "running", None, &[]);
    working.task = Some("the original spawn prompt".to_string());
    working.todo = Some((1, 3));
    working.todo_items = vec![
        todo("read the code", "completed"),
        todo("wire the renderer", "in_progress"),
        todo("write tests", "pending"),
    ];
    let lines = render_swarm_strip_vertical(&[working.clone()], 0, false, &[], None, 0, 80, 4, 12);
    let row = plain_line(&lines[0]);
    assert!(row.contains("wire the renderer"), "active todo: {row:?}");
    assert!(!row.contains("spawn prompt"), "prompt hidden: {row:?}");

    // Finished agents fall back to what they were spawned for.
    working.status = "completed".to_string();
    let lines = render_swarm_strip_vertical(&[working.clone()], 0, false, &[], None, 0, 80, 4, 12);
    assert!(plain_line(&lines[0]).contains("the original spawn prompt"));

    // Agents without a todo list keep showing the spawn label.
    working.status = "running".to_string();
    working.todo_items.clear();
    let lines = render_swarm_strip_vertical(&[working], 0, false, &[], None, 0, 80, 4, 12);
    assert!(plain_line(&lines[0]).contains("the original spawn prompt"));
}

#[test]
fn vertical_strip_caps_rows_and_reports_overflow() {
    let members: Vec<GalleryMember> = (0..7)
        .map(|i| member(&format!("agent{i}"), "running", None, &[]))
        .collect();
    let lines = render_swarm_strip_vertical(&members, 0, false, &hints(), None, 0, 80, 4, 12);
    assert_eq!(lines.len(), 4, "capped to max_rows lines");
    let last = plain_line(&lines[3]);
    assert!(last.contains("+4 more"), "overflow marker: {last:?}");
}

#[test]
fn vertical_strip_windows_to_keep_selection_visible() {
    let members: Vec<GalleryMember> = (0..7)
        .map(|i| member(&format!("agent{i}"), "running", None, &[]))
        .collect();
    let lines = render_swarm_strip_vertical(&members, 6, true, &[], None, 0, 80, 4, 4);
    let text: String = lines.iter().map(plain_line).collect();
    assert!(text.contains("agent6"), "selected agent visible: {text:?}");
}

#[test]
fn vertical_strip_focused_expands_accordion_under_selected_row() {
    let mut fox = member("fox", "running", None, &["compiling the renderer"]);
    fox.icon = Some("🦊".to_string());
    let mut bee = member("bee", "ready", None, &["waiting for work"]);
    bee.icon = Some("🐝".to_string());
    let lines = render_swarm_strip_vertical(&[fox, bee], 1, true, &hints(), None, 0, 80, 4, 14);
    let texts: Vec<String> = lines.iter().map(plain_line).collect();
    let all = texts.join("\n");
    // Selected agent (bee, sorted second: fox is active and sorts first)
    // shows marker + icon without repeating the animal name; its detail
    // slides in directly beneath.
    let bee_row = texts
        .iter()
        .position(|l| l.contains("▸") && l.contains("🐝"))
        .expect("selected row shows marker and icon: {texts:?}");
    assert!(
        !texts[bee_row].contains("bee"),
        "selected compact row should stay emoji-only: {texts:?}"
    );
    assert!(
        texts[bee_row + 1].contains("waiting for work"),
        "detail expands directly under the selected row: {texts:?}"
    );
    // Unselected agent stays icon-only.
    assert!(
        !texts.iter().any(|l| l.contains("fox") && !l.contains("▸")),
        "unselected agents stay icon-only: {texts:?}"
    );
    assert!(
        !all.contains("compiling the renderer"),
        "unselected agent's transcript stays collapsed: {all:?}"
    );
    assert!(all.contains("pop out"), "hint line shown: {all:?}");
}

#[test]
fn vertical_strip_unfocused_keeps_live_card_details_in_chat() {
    let mut worker = member("reviewer", "running", None, &[]);
    worker.icon = Some("🦌".to_string());
    worker.task = Some("review authentication changes".to_string());
    worker.todo = Some((2, 4));
    worker.todo_items = vec![GalleryTodo {
        content: "test token refresh flow".into(),
        status: "in_progress".into(),
        tool_intents: Vec::new(),
    }];

    let lines = render_swarm_strip_vertical(
        &[worker],
        0,
        false,
        &hints(),
        Some("alt+n controls"),
        2,
        100,
        4,
        16,
    );
    let all = lines.iter().map(plain_line).collect::<Vec<_>>().join("\n");
    assert_eq!(lines.len(), 1, "unfocused strip stays compact: {all}");
    assert!(
        all.starts_with(&format!("🦌 {}", status_glyph("running", 2))),
        "worker icon must occupy the left edge before the spinner: {all}"
    );
    assert_eq!(all.matches("🦌").count(), 1, "duplicate icon: {all}");
    assert!(!all.contains("🐝"), "generic swarm icon remains: {all}");
    assert!(
        !all.contains("reviewer"),
        "compact strip should not repeat the animal name: {all}"
    );
    // The compact row names the active step in place of the spawn prompt,
    // but stays a single row: the full todo card is chat/focus-only.
    assert!(
        all.contains("test token refresh flow"),
        "active step: {all}"
    );
    assert!(
        !all.contains("review authentication changes"),
        "spawn prompt should yield to the active todo: {all}"
    );
}

/// Focused vertical strip: plain typing must never be part of the deal.
/// (Key mapping lives in the TUI crate; this just pins that the strip
/// renders hint labels for the alt-chord scheme it advertises.)
#[test]
fn vertical_strip_focused_detail_stays_within_height_budget() {
    let mut m = member(
        "fox",
        "running",
        None,
        &["line 1", "line 2", "line 3", "line 4", "line 5", "line 6"],
    );
    m.todo_items = vec![
        GalleryTodo {
            content: "first".into(),
            status: "completed".into(),
            tool_intents: Vec::new(),
        },
        GalleryTodo {
            content: "second".into(),
            status: "in_progress".into(),
            tool_intents: Vec::new(),
        },
    ];
    let members = vec![m, member("bee", "ready", None, &[])];
    for max_height in 3..=14 {
        let lines =
            render_swarm_strip_vertical(&members, 0, true, &hints(), None, 0, 80, 4, max_height);
        assert!(
            lines.len() <= max_height,
            "focused vertical strip exceeded max_height {max_height}: {} lines",
            lines.len()
        );
    }
}

#[test]
fn vertical_strip_is_display_width_bounded_at_all_widths() {
    let mut wide = member("調整役エージェント", "running", Some("coordinator"), &[]);
    wide.icon = Some("🐯".to_string());
    wide.task = Some("寬字元邊界の検証テスト for the renderer".to_string());
    wide.todo = Some((12, 34));
    let members = vec![
        wide,
        member("bee", "completed", None, &[]),
        member("fox", "failed", None, &[]),
        member("owl", "thinking", None, &[]),
        member("ram", "ready", None, &[]),
    ];
    for width in 0..=120 {
        for focused in [false, true] {
            let lines = render_swarm_strip_vertical(
                &members,
                2,
                focused,
                &hints(),
                Some("alt+n controls"),
                3,
                width,
                4,
                12,
            );
            for line in &lines {
                assert!(
                    line.width() <= width,
                    "line wider than {width}: {:?}",
                    plain_line(line)
                );
            }
        }
    }
}
