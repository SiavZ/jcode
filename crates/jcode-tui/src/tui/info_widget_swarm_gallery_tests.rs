// Purpose: Compare tile order with keyboard badges and check transcript labels, waits and tree rendering.
// Invariants: Retain lifecycle state for finished members and bound malformed ownership cycles and narrow rows.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/info_widget_swarm_gallery_tests.rs
// ├── crates/jcode-protocol/src/swarm_status.rs
// ├── crates/jcode-tui-core/src/keybind.rs
// ├── crates/jcode-tui-render/src/swarm_gallery.rs
// ├── crates/jcode-tui/src/tui/info_widget_swarm_gallery.rs
// ├── crates/jcode-tui/src/tui/info_widget_swarm_members.rs
// └── external: unicode-width [test]
use super::super::swarm_members::{member_body, member_display_status, member_wait_note};
use super::*;
use jcode_tui_render::swarm_gallery::members_to_tiles;

fn member(id: &str, status: &str, detail: Option<&str>, role: Option<&str>) -> SwarmMemberStatus {
    SwarmMemberStatus {
        session_id: id.to_string(),
        friendly_name: Some(id.to_string()),
        status: status.to_string(),
        detail: detail.map(str::to_string),
        task_label: None,
        role: role.map(str::to_string),
        is_headless: Some(true),
        live_attachments: None,
        status_age_secs: Some(3),
        output_tail: None,
        report_back_to_session_id: None,
        todo_progress: None,
        todo_items: Vec::new(),
        runtime: crate::protocol::SwarmMemberRuntime::default(),
    }
}

#[test]
fn gallery_wait_overrides_stale_output_and_preserves_lifecycle() {
    let mut worker = member("fox", "running", None, None);
    worker.output_tail = Some("Previous output".into());
    worker.runtime.wait_reason = Some("Waiting for task".into());
    worker.runtime.wait_age_secs = Some(12);
    let gallery = members_to_gallery(&[worker.clone()]);
    assert_eq!(gallery[0].status, "waiting");
    assert_eq!(gallery[0].body, ["Waiting for task · 12s"]);
    assert_eq!(status_glyph(&gallery[0].status, 0), "◷");
    worker.status = "failed".into();
    assert_eq!(member_display_status(&worker), "failed");
    assert!(member_wait_note(&worker).is_none());
}

#[test]
fn coordinator_sorts_first() {
    let members = vec![
        member("zeta", "running", None, None),
        member("alpha", "running", None, Some("coordinator")),
    ];
    let tiles = members_to_tiles(&members_to_gallery(&members));
    assert_eq!(tiles[0].title, "alpha");
    assert_eq!(tiles[0].role_glyph.as_deref(), Some("★"));
}

#[test]
fn shortcut_badges_follow_pop_out_order_and_fit_narrow_rows() {
    let members = vec![
        member("z-worker", "running", None, None),
        member("a-coord", "running", None, Some("coordinator")),
        member("b-worker", "running", None, None),
    ];
    let gallery = badged_gallery(&members);
    for (index, id) in members_display_order(&members).iter().enumerate() {
        let member = gallery.iter().find(|m| &m.sort_key == id).unwrap();
        assert!(
            member
                .label
                .starts_with(&format!("[{}]", alt_chord_lower(&(index + 1).to_string())))
        );
    }
    for width in [16, 24, 40, 80] {
        for line in render_swarm_page_lines(&members, 0, 0, width, 8) {
            assert!(line.width() <= width, "row exceeds {width} cells: {line:?}");
        }
    }
}

/// Regression: pop-out selection resolves `swarm_panel_selected` through
/// `members_display_order`, so its order must match what the renderer
/// actually draws (tile order) for mixed roles, ties, and unnamed
/// sessions. If this ever diverges, pop-out opens the wrong agent.
#[test]
fn members_display_order_matches_rendered_tile_order() {
    let mut members = vec![
        member("zeta-session", "running", None, None),
        member("wt-session", "done", None, Some("mystery_role_2")),
        member("coord-session", "running", None, Some("coordinator")),
        member("mystery-session", "thinking", None, Some("mystery_role")),
        member("alpha-session", "failed", None, None),
    ];
    // Unnamed session: label falls back to a session-id prefix.
    let mut unnamed = member("beta-session-long-id", "ready", None, None);
    unnamed.friendly_name = None;
    members.push(unnamed);

    let order = members_display_order(&members);
    assert_eq!(order.len(), members.len());

    // Map each ordered session id to the label the renderer would show.
    let ordered_labels: Vec<String> = order
        .iter()
        .map(|id| {
            let m = members.iter().find(|m| &m.session_id == id).unwrap();
            member_label(m)
        })
        .collect();
    let tile_titles: Vec<String> = members_to_tiles(&members_to_gallery(&members))
        .into_iter()
        .map(|t| t.title)
        .collect();
    assert_eq!(
        ordered_labels, tile_titles,
        "pop-out order must match rendered tile order"
    );

    // Sanity: coordinator first, then the rest active-first
    // (thinking/running), then failed, then idle/finished, ties by id.
    assert_eq!(order[0], "coord-session");
    assert_eq!(
        &order[1..],
        &[
            "mystery-session".to_string(),
            "zeta-session".to_string(),
            "alpha-session".to_string(),
            "beta-session-long-id".to_string(),
            "wt-session".to_string(),
        ]
    );
}

#[test]
fn renders_header_and_boxes() {
    let members = vec![
        member("alpha", "running", Some("editing config.rs"), None),
        member("beta", "done", Some("reviewed"), None),
    ];
    let lines = render_swarm_gallery_lines(&members, 80, 12);
    assert!(!lines.is_empty());
    let header: String = lines[0].spans.iter().map(|s| s.content.as_ref()).collect();
    assert!(header.contains("🐝 2 agents · 1 active"), "got: {header}");
    assert!(!header.contains("swarm"), "got: {header}");
    for line in &lines {
        assert!(line.width() <= 80);
    }
}

#[test]
fn empty_members_render_nothing() {
    assert!(render_swarm_gallery_lines(&[], 80, 12).is_empty());
}

#[test]
fn output_tail_takes_priority_over_detail() {
    let mut m = member("alpha", "running", Some("the detail line"), None);
    m.output_tail = Some("line one\nline two".to_string());
    let body = member_body(&m);
    assert_eq!(body[0], "line one");
    assert_eq!(body[1], "line two");
    assert!(!body.iter().any(|l| l.contains("the detail line")));
}

#[test]
fn transcript_card_prefers_spawn_label_over_generated_name() {
    let mut m = member("cow", "ready", None, None);
    m.task_label = Some("card demo".to_string());
    let rendered = render_swarm_chat_card_lines(&[m], 80)
        .iter()
        .flat_map(|line| line.spans.iter())
        .map(|span| span.content.as_ref())
        .collect::<String>();

    assert!(rendered.contains("card demo"), "rendered={rendered}");
    assert!(!rendered.contains("cow"), "rendered={rendered}");
}

#[test]
fn full_page_tree_is_width_bounded_and_cycle_safe() {
    let mut root = member("root", "running", Some("coordinating"), None);
    root.task_label = Some("Root reviewer".to_string());
    root.report_back_to_session_id = Some("grandchild".to_string());
    let mut child = member("child", "running", Some("testing"), None);
    child.task_label = Some("Auth tests".to_string());
    child.report_back_to_session_id = Some("root".to_string());
    let mut grandchild = member("grandchild", "running", Some("fuzzing"), None);
    grandchild.task_label = Some("Race check".to_string());
    grandchild.report_back_to_session_id = Some("child".to_string());
    let members = vec![root.clone(), child, grandchild];

    for width in 0..80 {
        let lines = render_swarm_page_lines(&members, 0, 0, width, 12);
        assert!(lines.len() <= 12, "cycle expanded at width {width}");
        for line in lines {
            let text: String = line
                .spans
                .iter()
                .map(|span| span.content.as_ref())
                .collect();
            assert!(
                unicode_width::UnicodeWidthStr::width(text.as_str()) <= width,
                "line exceeded width {width}: {text:?}"
            );
        }
    }
}
