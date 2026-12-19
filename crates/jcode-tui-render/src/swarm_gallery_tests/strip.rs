// Purpose: Check chip labels, todo counters, overflow, hints, focused expansion and activity tally alignment.
// Invariants: Sweep terminal widths and assert that optional labels give way before additional agents disappear.
// Outbound module/file tree:
// crates/jcode-tui-render/src/swarm_gallery_tests/strip.rs
// ├── crates/jcode-tui-render/src/swarm_gallery/member.rs
// ├── crates/jcode-tui-render/src/swarm_gallery/strip.rs
// ├── crates/jcode-tui-render/src/swarm_gallery_tests.rs
// ├── external: ratatui [test]
// └── external: unicode-width [test]
use super::*;

#[test]
fn strip_empty_renders_nothing() {
    assert!(render_swarm_strip(&[], 0, true, &hints(), None, 0, 80, 12).is_empty());
}

#[test]
fn strip_one_line_when_unfocused_expands_when_focused() {
    let members = vec![
        member("researcher", "thinking", Some("coordinator"), &["working"]),
        member("implementer", "running", None, &["building"]),
    ];
    let unfocused = render_swarm_strip(&members, 0, false, &hints(), None, 0, 80, 12);
    assert_eq!(
        unfocused.len(),
        1,
        "unfocused strip should be a single line"
    );
    // Focused: chips line + expanded detail viewport + hint line, bounded
    // by the max_height budget.
    let focused = render_swarm_strip(&members, 0, true, &hints(), None, 0, 80, 12);
    assert!(
        focused.len() > 3,
        "focused strip should expand into a detail viewport, got {} lines",
        focused.len()
    );
    assert!(focused.len() <= 12, "focused strip must respect max_height");
    // With a tiny budget the focused strip degrades to the compact
    // 3-line form (chips + one detail line + hints).
    let tiny = render_swarm_strip(&members, 0, true, &hints(), None, 0, 80, 3);
    assert_eq!(tiny.len(), 3, "tiny budget should degrade to 3 lines");
}

#[test]
fn strip_focused_detail_prioritizes_todo_names() {
    let mut m = member(
        "researcher",
        "thinking",
        Some("coordinator"),
        &["editing ui.rs", "running tests now"],
    );
    m.todo = Some((1, 3));
    m.todo_items = vec![
        GalleryTodo {
            content: "wire the bus tap".into(),
            status: "completed".into(),
            tool_intents: Vec::new(),
        },
        GalleryTodo {
            content: "carve the gallery band".into(),
            status: "in_progress".into(),
            tool_intents: Vec::new(),
        },
        GalleryTodo {
            content: "run the ui tests".into(),
            status: "pending".into(),
            tool_intents: Vec::new(),
        },
    ];
    let lines = render_swarm_strip(&[m], 0, true, &hints(), None, 0, 80, 14);
    let text: Vec<String> = lines.iter().map(plain_line).collect();
    let all = text.join("\n");
    // Todo names replace the less actionable transcript tail when present.
    assert!(!all.contains("editing ui.rs"), "got: {all}");
    assert!(!all.contains("running tests now"), "got: {all}");
    assert!(all.contains("carve the gallery band"), "got: {all}");
    assert!(all.contains("run the ui tests"), "got: {all}");
    // Hint line still present.
    assert!(all.contains("pop out"), "got: {all}");
    for line in &lines {
        assert!(line.width() <= 80, "line too wide: {}", plain_line(line));
    }
}

#[test]
fn strip_shows_agents_and_tally_and_is_width_bounded() {
    let members = vec![
        member("researcher", "thinking", Some("coordinator"), &["working"]),
        member("implementer", "running", None, &["building"]),
        member("reviewer", "done", None, &["done"]),
    ];
    let lines = render_swarm_strip(&members, 1, true, &hints(), None, 0, 90, 12);
    for line in &lines {
        assert!(line.width() <= 90, "line too wide: {}", plain_line(line));
    }
    let chips = plain_line(&lines[0]);
    assert!(chips.contains("researcher"), "got: {chips}");
    assert!(chips.contains("implementer"), "got: {chips}");
    assert!(chips.contains("2/3 active"), "tally missing: {chips}");
    // Hint line carries the keybindings.
    let hint = plain_line(lines.last().unwrap());
    assert!(hint.contains("pop out"), "got: {hint}");
    assert!(hint.contains("select"), "got: {hint}");
}

#[test]
fn strip_unfocused_shows_enter_controls_hint() {
    let members = vec![member("a", "running", None, &[])];
    let lines = render_swarm_strip(
        &members,
        0,
        false,
        &hints(),
        Some("alt+n controls"),
        0,
        90,
        12,
    );
    let chips = plain_line(&lines[0]);
    assert!(chips.contains("alt+n controls"), "got: {chips}");
}

#[test]
fn strip_shows_todo_counter() {
    let mut m = member("worker", "running", None, &["step"]);
    m.todo = Some((8, 16));
    let lines = render_swarm_strip(&[m], 0, false, &hints(), None, 0, 90, 12);
    let chips = plain_line(&lines[0]);
    assert!(chips.contains("8/16"), "todo counter missing: {chips}");
}

#[test]
fn strip_shows_task_label_when_width_allows() {
    let mut a = member("fox", "running", None, &[]);
    a.task = Some("fix parser".to_string());
    let mut b = member("owl", "running", None, &[]);
    b.task = Some("write docs".to_string());
    let lines = render_swarm_strip(&[a, b], 0, false, &hints(), None, 0, 100, 12);
    let chips = plain_line(&lines[0]);
    assert!(chips.contains("fox·fix parser"), "got: {chips}");
    assert!(chips.contains("owl·write docs"), "got: {chips}");
    assert!(lines[0].width() <= 100);
}

#[test]
fn strip_drops_task_labels_before_hiding_agents() {
    // Same members with and without long task labels: labels are additive
    // only, so they must never reduce how many agents are visible.
    let base: Vec<GalleryMember> = (0..8)
        .map(|i| member(&format!("agent{i}"), "running", None, &[]))
        .collect();
    let with_tasks: Vec<GalleryMember> = base
        .iter()
        .map(|m| {
            let mut m = m.clone();
            m.task = Some("a very long task description that would eat the line".into());
            m
        })
        .collect();
    for width in [40usize, 60, 90, 120] {
        let plain =
            plain_line(&render_swarm_strip(&base, 0, false, &hints(), None, 0, width, 12)[0]);
        let labeled_lines = render_swarm_strip(&with_tasks, 0, false, &hints(), None, 0, width, 12);
        let labeled = plain_line(&labeled_lines[0]);
        assert!(labeled_lines[0].width() <= width);
        let count = |s: &str| (0..8).filter(|i| s.contains(&format!("agent{i}"))).count();
        assert_eq!(
            count(&plain),
            count(&labeled),
            "labels hid agents at width {width}: plain={plain} labeled={labeled}"
        );
    }
}

#[test]
fn strip_task_labels_never_break_width_bound_across_widths() {
    let members: Vec<GalleryMember> = (0..5)
        .map(|i| {
            let mut m = member(&format!("worker-{i}"), "running", None, &[]);
            m.task = Some(format!("task {i}: refactor the swarm gallery renderer"));
            m.todo = Some((i as u32, 9));
            m
        })
        .collect();
    for width in 8..200 {
        let lines = render_swarm_strip(&members, 2, false, &hints(), None, 0, width, 12);
        for line in &lines {
            assert!(
                line.width() <= width,
                "width {width} exceeded: {}",
                plain_line(line)
            );
        }
    }
}

#[test]
fn strip_overflow_collapses_to_more_count() {
    let members: Vec<GalleryMember> = (0..12)
        .map(|i| member(&format!("agent-number-{i:02}"), "running", None, &[]))
        .collect();
    let lines = render_swarm_strip(&members, 0, false, &hints(), None, 0, 50, 12);
    assert!(lines[0].width() <= 50, "too wide");
    let chips = plain_line(&lines[0]);
    assert!(chips.contains('+'), "expected +N overflow marker: {chips}");
}

#[test]
fn strip_is_display_width_bounded_at_all_widths() {
    use unicode_width::UnicodeWidthStr;
    let mut members: Vec<GalleryMember> = (0..9)
        .map(|i| member(&format!("agent-{i}"), "running", None, &["working"]))
        .collect();
    members[0].todo = Some((3, 8));
    members[0].role = Some("coordinator".into());
    for width in 8..=140 {
        for focused in [false, true] {
            let lines = render_swarm_strip(
                &members,
                2,
                focused,
                &hints(),
                Some("ctrl+shift+tab controls"),
                0,
                width,
                12,
            );
            for line in &lines {
                let text = plain_line(line);
                let w = text.as_str().width();
                assert!(
                    w <= width,
                    "width {width} focused {focused}: line overflows ({w}): {text:?}"
                );
            }
        }
    }
}

#[test]
fn strip_drops_hint_before_tally_when_narrow() {
    let members: Vec<GalleryMember> = (0..6)
        .map(|i| member(&format!("agent-{i}"), "running", None, &[]))
        .collect();
    // Narrow enough that the long hint cannot fit, but the tally can.
    let lines = render_swarm_strip(
        &members,
        0,
        false,
        &hints(),
        Some("ctrl+shift+tab controls"),
        0,
        60,
        12,
    );
    let chips = plain_line(&lines[0]);
    assert!(chips.contains("6/6 active"), "tally missing: {chips}");
    assert!(!chips.contains("controls"), "hint should drop: {chips}");
}

#[test]
fn strip_right_tail_is_right_aligned() {
    use unicode_width::UnicodeWidthStr;
    let members = vec![
        member("alpha", "running", None, &[]),
        member("beta", "done", None, &[]),
    ];
    let width = 80;
    let lines = render_swarm_strip(
        &members,
        0,
        false,
        &hints(),
        Some("alt+n controls"),
        0,
        width,
        12,
    );
    let chips = plain_line(&lines[0]);
    assert!(
        chips.as_str().width() == width,
        "tail should pad to exactly the width: got {} for {chips:?}",
        chips.as_str().width()
    );
    assert!(chips.trim_end().ends_with("controls"), "got: {chips}");
}
