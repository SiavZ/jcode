// Purpose: Verify activity and node totals, optional plan bars and empty compact and dock output.
// Invariants: Check nonempty progress classes receive space and rows stay within the requested dimensions.
// Outbound module/file tree:
// crates/jcode-tui-render/src/swarm_gallery_tests/compact.rs
// ├── crates/jcode-tui-render/src/swarm_gallery/dock.rs
// ├── crates/jcode-tui-render/src/swarm_gallery/member.rs
// ├── crates/jcode-tui-render/src/swarm_gallery_labels.rs
// ├── crates/jcode-tui-render/src/swarm_gallery_tests.rs
// ├── crates/jcode-tui-style/src/color.rs
// └── external: unicode-width [test]
use super::*;

#[test]
fn dock_empty_renders_nothing() {
    assert!(render_swarm_dock(&[], 0, false, None, 0, 30, 10).is_empty());
}

#[test]
fn compact_empty_renders_nothing() {
    assert!(render_swarm_compact(&[], Some((1, 1, 3)), 30, 2).is_empty());
}

#[test]
fn compact_shows_agent_tally_node_counts_and_bar() {
    let members = vec![
        member("a", "running", Some("coordinator"), &[]),
        member("b", "thinking", None, &[]),
        member("c", "completed", None, &[]),
        member("d", "blocked", None, &[]),
    ];
    let lines = render_swarm_compact(&members, Some((5, 3, 12)), 32, 2);
    assert_eq!(lines.len(), 2, "expected summary + bar");
    let header = plain_line(&lines[0]);
    assert!(header.contains("2/4 agents"), "got: {header}");
    assert!(header.contains("nodes 5/12"), "got: {header}");
    assert!(header.contains("⚠1"), "got: {header}");

    // Bar: green done, yellow running, dim remainder, exactly `width` cells.
    let bar = &lines[1];
    let bar_text = plain_line(bar);
    assert_eq!(disp_w(&bar_text), 32, "bar fills the width: {bar_text:?}");
    assert_eq!(bar.spans.len(), 3, "done + running + empty segments");
    for span in &bar.spans {
        assert!(span.content.chars().all(|c| c == '▁'), "got: {bar_text:?}");
    }
    assert_eq!(bar.spans[0].style.fg, Some(rgb(100, 200, 100)));
    assert_eq!(bar.spans[1].style.fg, Some(rgb(255, 200, 100)));
}

#[test]
fn compact_without_plan_is_single_line() {
    let members = vec![member("a", "running", None, &[])];
    let lines = render_swarm_compact(&members, None, 30, 2);
    assert_eq!(lines.len(), 1);
    assert!(plain_line(&lines[0]).contains("1/1 agents"));
}

#[test]
fn compact_bar_gives_nonempty_classes_at_least_one_cell() {
    let members = vec![member("a", "running", None, &[])];
    // 1 done + 1 running out of 100: both must still be visible.
    let lines = render_swarm_compact(&members, Some((1, 1, 100)), 20, 2);
    let bar = &lines[1];
    assert!(bar.spans.len() >= 3, "got {} spans", bar.spans.len());
    assert!(!bar.spans[0].content.is_empty());
    assert!(!bar.spans[1].content.is_empty());
}

#[test]
fn compact_is_width_and_height_bounded_at_all_sizes() {
    use unicode_width::UnicodeWidthStr;
    let members: Vec<GalleryMember> = (0..9)
        .map(|i| member(&format!("agent-🐝-{i}"), "running", None, &[]))
        .collect();
    for width in 0..=60 {
        for height in 0..=4 {
            for plan in [
                None,
                Some((0, 0, 0)),
                Some((0, 1, 1)),
                Some((7, 3, 9)),
                Some((u32::MAX, u32::MAX, u32::MAX)),
            ] {
                let lines = render_swarm_compact(&members, plan, width, height);
                assert!(
                    lines.len() <= height.min(2),
                    "w={width} h={height} plan={plan:?}: {} lines",
                    lines.len()
                );
                for line in &lines {
                    let text = plain_line(line);
                    let w = text.as_str().width();
                    assert!(w <= width, "w={width} overflow ({w}): {text:?}");
                }
            }
        }
    }
}
