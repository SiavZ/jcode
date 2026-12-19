// Purpose: Check worker ranking, grid parity, panel selection and the separation between stable chat and live detail.
// Invariants: Exercise wide names and degenerate sizes and share the same member and hint fixtures across views.
// Outbound module/file tree:
// crates/jcode-tui-render/src/swarm_gallery_tests.rs
// ├── crates/jcode-tui-render/src/swarm_gallery.rs
// ├── crates/jcode-tui-render/src/swarm_gallery/cards.rs
// ├── crates/jcode-tui-render/src/swarm_gallery/member.rs
// ├── crates/jcode-tui-render/src/swarm_gallery/strip.rs
// ├── crates/jcode-tui-render/src/swarm_gallery_dock_tests.rs
// ├── crates/jcode-tui-render/src/swarm_gallery_labels.rs
// ├── crates/jcode-tui-render/src/swarm_gallery_tests/compact.rs
// ├── crates/jcode-tui-render/src/swarm_gallery_tests/strip.rs
// ├── crates/jcode-tui-render/src/swarm_gallery_tests/vertical.rs
// ├── external: ratatui [test]
// └── external: unicode-width [test]
// Inbound consuming file tree:
// crates/jcode-tui-render/src/swarm_gallery_tests.rs
// ├── crates/jcode-tui-render/src/swarm_gallery.rs
// ├── crates/jcode-tui-render/src/swarm_gallery_dock_tests.rs
// ├── crates/jcode-tui-render/src/swarm_gallery_tests/compact.rs
// ├── crates/jcode-tui-render/src/swarm_gallery_tests/strip.rs
// └── crates/jcode-tui-render/src/swarm_gallery_tests/vertical.rs
use super::labels::disp_w;
use super::member::{card_status_glyph, card_status_label, status_rank};
use super::*;

fn member(id: &str, status: &str, role: Option<&str>, body: &[&str]) -> GalleryMember {
    GalleryMember {
        label: id.to_string(),
        icon: None,
        status: status.to_string(),
        task: None,
        role: role.map(str::to_string),
        body: body.iter().map(|s| s.to_string()).collect(),
        sort_key: id.to_string(),
        todo: None,
        todo_items: Vec::new(),
        model: None,
        provider: None,
        auth_method: None,
        effort: None,
        elapsed_secs: None,
        context_tokens: None,
        context_limit: None,
        output_tokens: None,
    }
}

#[test]
fn waiting_worker_has_stable_clock_and_is_not_idle_or_actively_spinning() {
    for frame in 0..STRIP_SPINNER_FRAMES.len() {
        assert_eq!(status_glyph("waiting", frame), "◷");
    }
    assert_eq!(card_status_glyph("waiting"), "◷");
    assert_eq!(card_status_label("waiting"), "Waiting");
    assert!(!is_active_status("waiting"));
    assert!(status_rank("waiting") < status_rank("ready"));
}

#[test]
fn coordinator_sorts_first() {
    let members = vec![
        member("zeta", "running", None, &[]),
        member("alpha", "running", Some("coordinator"), &[]),
    ];
    let tiles = members_to_tiles(&members);
    assert_eq!(tiles[0].title, "alpha");
    assert_eq!(tiles[0].role_glyph.as_deref(), Some("★"));
}

/// `display_order` is the contract callers (e.g. pop-out selection) use to
/// map a displayed row back to an input member, so it must match tile
/// order exactly, including for mixed/unknown roles and sort_key ties.
#[test]
fn display_order_matches_tile_order_for_mixed_members() {
    let mut members = vec![
        member("zeta", "running", None, &[]),
        member("mid", "done", Some("mystery_role_2"), &[]),
        member("boss", "running", Some("coordinator"), &[]),
        member("alpha", "thinking", Some("mystery_role"), &[]),
        member("beta", "failed", None, &[]),
    ];
    // Full tie with "beta" on both role rank and sort_key.
    let mut dup = member("beta-label-2", "ready", None, &[]);
    dup.sort_key = "beta".to_string();
    members.push(dup);

    let order = display_order(&members);
    assert_eq!(order.len(), members.len());
    let ordered_labels: Vec<String> = order.iter().map(|&i| members[i].label.clone()).collect();
    let tile_titles: Vec<String> = members_to_tiles(&members)
        .into_iter()
        .map(|t| t.title)
        .collect();
    assert_eq!(ordered_labels, tile_titles);
    let ordered_labels: Vec<&str> = ordered_labels.iter().map(String::as_str).collect();
    // Role buckets come first (coordinator only), then active-before-
    // finished status order, then sort_key within the same status rank.
    assert_eq!(ordered_labels[0], "boss");
    assert_eq!(
        &ordered_labels[1..],
        &["alpha", "zeta", "beta", "beta-label-2", "mid"]
    );
}

/// Active agents must sort ahead of finished ones within a role bucket, so
/// they stay visible on the strip instead of hiding in the "+N" overflow.
#[test]
fn display_order_puts_active_agents_before_finished_ones() {
    let members = vec![
        member("ant", "completed", None, &[]),
        member("bat", "done", None, &[]),
        member("crab", "running", None, &[]),
        member("dove", "failed", None, &[]),
        member("elk", "ready", None, &[]),
        member("fox", "thinking", None, &[]),
        member("gnu", "stopped", None, &[]),
        member("hen", "blocked", None, &[]),
    ];
    let order = display_order(&members);
    let labels: Vec<&str> = order.iter().map(|&i| members[i].label.as_str()).collect();
    assert_eq!(
        labels,
        // active (crab, fox) < attention (dove, hen) < idle (elk)
        // < finished (ant, bat, gnu), each bucket sorted by sort_key.
        ["crab", "fox", "dove", "hen", "elk", "ant", "bat", "gnu"]
    );
}

#[test]
fn renders_header_and_is_width_bounded() {
    let members = vec![
        member("alpha", "running", None, &["editing config.rs"]),
        member("beta", "done", None, &["reviewed"]),
    ];
    let lines = render_gallery(&members, 80, 12);
    assert!(!lines.is_empty());
    let header: String = lines[0].spans.iter().map(|s| s.content.as_ref()).collect();
    assert!(header.contains("🐝 2 agents · 1 active"), "got: {header}");
    assert!(!header.contains("swarm"), "got: {header}");
    for line in &lines {
        assert!(line.width() <= 80);
    }
}

#[test]
fn active_count_in_header() {
    let members = vec![
        member("a", "running", None, &[]),
        member("b", "thinking", None, &[]),
        member("c", "done", None, &[]),
    ];
    let lines = render_gallery(&members, 100, 12);
    let header: String = lines[0].spans.iter().map(|s| s.content.as_ref()).collect();
    assert!(header.contains("2 active"), "got: {header}");
}

#[test]
fn empty_members_render_nothing() {
    assert!(render_gallery(&[], 80, 12).is_empty());
}

#[test]
fn humanize_age_buckets() {
    assert_eq!(humanize_age(0), "now");
    assert_eq!(humanize_age(5), "5s");
    assert_eq!(humanize_age(120), "2m");
    assert_eq!(humanize_age(7200), "2h");
}

fn plain_line(line: &Line<'_>) -> String {
    line.spans.iter().map(|s| s.content.as_ref()).collect()
}

#[test]
fn panel_empty_renders_nothing() {
    assert!(render_swarm_panel(&[], 0, true, 60, 12).is_empty());
}

#[test]
fn panel_lists_all_agents_and_is_width_bounded() {
    let members = vec![
        member("researcher", "thinking", Some("coordinator"), &["· 1s ago"]),
        member("implementer", "running", None, &["building", "· 3s ago"]),
        member("reviewer", "done", None, &["LGTM", "· 1m ago"]),
    ];
    let lines = render_swarm_panel(&members, 0, true, 70, 14);
    assert!(!lines.is_empty());
    for line in &lines {
        assert!(line.width() <= 70, "line too wide: {}", plain_line(line));
    }
    let header = plain_line(&lines[0]);
    assert!(header.contains("🐝 3 agents"), "got: {header}");
    assert!(!header.contains("swarm"), "got: {header}");
    // Every agent label appears as a list row.
    let joined: String = lines.iter().map(plain_line).collect::<Vec<_>>().join("\n");
    for name in ["researcher", "implementer", "reviewer"] {
        assert!(joined.contains(name), "missing {name} in:\n{joined}");
    }
}

#[test]
fn panel_marks_selected_row() {
    let members = vec![
        member("a", "running", Some("coordinator"), &[]),
        member("b", "running", None, &[]),
    ];
    // After sort, coordinator "a" is index 0; selecting 1 marks "b".
    let lines = render_swarm_panel(&members, 1, true, 60, 14);
    let selected_row = lines
        .iter()
        .map(plain_line)
        .find(|l| l.contains('▸'))
        .expect("a row should be marked selected");
    assert!(selected_row.contains('b'), "got: {selected_row}");
}

#[test]
fn panel_detail_shows_selected_agent_body() {
    let members = vec![
        member("a", "running", Some("coordinator"), &["alpha work"]),
        member("b", "running", None, &["beta output here"]),
    ];
    let lines = render_swarm_panel(&members, 1, true, 60, 14);
    let joined: String = lines.iter().map(plain_line).collect::<Vec<_>>().join("\n");
    // The detail viewport (bordered box) shows the selected agent's tail.
    assert!(joined.contains("beta output here"), "got:\n{joined}");
    // And a bordered box was drawn.
    assert!(
        joined.contains('╭') && joined.contains('╰'),
        "got:\n{joined}"
    );
}

#[test]
fn panel_clamps_out_of_range_selection() {
    let members = vec![member("only", "running", None, &["x"])];
    // selected far beyond range must not panic and still render.
    let lines = render_swarm_panel(&members, 99, true, 40, 12);
    assert!(!lines.is_empty());
}

#[test]
fn panel_focus_hint_only_when_focused() {
    let members = vec![member("a", "running", None, &[])];
    let focused = plain_line(&render_swarm_panel(&members, 0, true, 60, 12)[0]);
    let unfocused = plain_line(&render_swarm_panel(&members, 0, false, 60, 12)[0]);
    assert!(focused.contains("pop out"), "got: {focused}");
    assert!(!unfocused.contains("pop out"), "got: {unfocused}");
}

fn hints() -> Vec<SwarmStripHint> {
    vec![
        SwarmStripHint {
            key: "alt+n".into(),
            label: "focus".into(),
        },
        SwarmStripHint {
            key: "j/k".into(),
            label: "select".into(),
        },
        SwarmStripHint {
            key: "o".into(),
            label: "pop out".into(),
        },
        SwarmStripHint {
            key: "esc".into(),
            label: "back".into(),
        },
    ]
}

#[test]
fn chat_card_is_stable_while_live_card_shows_details() {
    let mut worker = member("reviewer", "running", None, &[]);
    worker.icon = Some("🦕".to_string());
    worker.task = Some("review authentication changes".to_string());
    worker.todo = Some((2, 4));
    worker.model = Some("openai:gpt-5.6-sol".into());
    worker.provider = Some("OpenAI".into());
    worker.auth_method = Some("OAuth".into());
    worker.effort = Some("high".into());
    worker.elapsed_secs = Some(18);
    worker.todo_items = vec![
        GalleryTodo {
            content: "inspect middleware".into(),
            status: "completed".into(),
            tool_intents: Vec::new(),
        },
        GalleryTodo {
            content: "test token refresh flow".into(),
            status: "in_progress".into(),
            tool_intents: vec![
                GalleryToolIntent {
                    tool_name: "read".into(),
                    intent: "Old intent that should roll off".into(),
                    status: "completed".into(),
                    progress: None,
                },
                GalleryToolIntent {
                    tool_name: "agentgrep".into(),
                    intent: "Locate refresh implementation".into(),
                    status: "completed".into(),
                    progress: None,
                },
                GalleryToolIntent {
                    tool_name: "read".into(),
                    intent: "Inspect refresh-token handler".into(),
                    status: "completed".into(),
                    progress: None,
                },
                GalleryToolIntent {
                    tool_name: "bash".into(),
                    intent: "Run targeted authentication tests".into(),
                    status: "running".into(),
                    progress: Some((27, 43, Some("tests".into()))),
                },
            ],
        },
        GalleryTodo {
            content: "check secure cookie configuration".into(),
            status: "pending".into(),
            tool_intents: Vec::new(),
        },
        GalleryTodo {
            content: "report findings".into(),
            status: "pending".into(),
            tool_intents: Vec::new(),
        },
    ];

    let lines = render_swarm_chat_cards(std::slice::from_ref(&worker), 100);
    let all = lines.iter().map(plain_line).collect::<Vec<_>>().join("\n");
    assert_eq!(lines.len(), 1, "chat summary must remain one line: {all}");
    assert!(
        all.contains("🦕 ● reviewer"),
        "assigned agent emoji missing: {all}"
    );
    assert!(
        all.contains("reviewer · Working · GPT-5.6 · OpenAI OAuth"),
        "stable status/model/route metadata missing: {all}"
    );
    assert!(
        STRIP_SPINNER_FRAMES
            .iter()
            .all(|frame| !all.contains(frame)),
        "transcript cards must not animate while being read: {all}"
    );
    assert!(
        !all.contains("00:18")
            && !all.contains("test token refresh flow")
            && !all.contains("Run targeted authentication tests")
            && !all.contains("27/43"),
        "chat summary must exclude frequently changing live details: {all}"
    );

    let live_lines = render_swarm_live_card(&worker, 0, 100, 12);
    let live = live_lines
        .iter()
        .map(plain_line)
        .collect::<Vec<_>>()
        .join("\n");
    assert!(
        live.contains("reviewer · 00:18 · GPT-5.6 · OpenAI OAuth · high"),
        "live header metadata missing: {live}"
    );
    assert!(
        live.contains("test token refresh flow")
            && live.contains("bash · Run targeted authentication tests · 27/43"),
        "live page should retain todo and tool progress: {live}"
    );
}

/// The transcript card's model/route metadata must degrade gracefully:
/// narrower widths drop trailing pieces rather than overflowing, and a
/// member with no known runtime still renders its status label.
#[test]
fn chat_card_metadata_degrades_and_is_width_bounded() {
    let mut worker = member("reviewer", "running", None, &[]);
    worker.icon = Some("🦕".to_string());
    worker.model = Some("openai:gpt-5.6-sol".into());
    worker.provider = Some("OpenAI".into());
    worker.auth_method = Some("OAuth".into());

    for width in 0..80usize {
        for line in render_swarm_chat_cards(std::slice::from_ref(&worker), width) {
            assert!(
                disp_w(&plain_line(&line)) <= width,
                "chat card exceeded width {width}: {:?}",
                plain_line(&line)
            );
        }
    }

    // Wide: everything fits. Narrow: route drops before model, model before
    // status, and the label always survives.
    let wide = plain_line(&render_swarm_chat_cards(std::slice::from_ref(&worker), 100)[0]);
    assert!(wide.contains("Working · GPT-5.6 · OpenAI OAuth"), "{wide}");
    let mid = plain_line(&render_swarm_chat_cards(std::slice::from_ref(&worker), 34)[0]);
    assert!(
        mid.contains("Working") && !mid.contains("OpenAI OAuth"),
        "{mid}"
    );

    let mut bare = member("plain", "running", None, &[]);
    bare.icon = Some("🦕".to_string());
    let bare_line = plain_line(&render_swarm_chat_cards(std::slice::from_ref(&bare), 100)[0]);
    assert_eq!(bare_line.trim(), "🦕 ● plain · Working");
}

#[test]
fn panel_is_display_width_bounded_with_wide_labels() {
    use unicode_width::UnicodeWidthStr;
    let members = vec![
        member(
            "日本語のエージェント名前が長い場合の確認",
            "running",
            None,
            &["· 3s ago"],
        ),
        member("ascii", "done", None, &["· 1m ago"]),
    ];
    for width in 8..=80 {
        for focused in [false, true] {
            for lines in [
                render_swarm_panel(&members, 0, focused, width, 14),
                render_gallery(&members, width, 12),
            ] {
                for line in &lines {
                    let text = plain_line(line);
                    let w = text.as_str().width();
                    assert!(w <= width, "width {width}: line overflows ({w}): {text:?}");
                }
            }
        }
    }
}

#[test]
fn degenerate_sizes_and_large_member_counts_do_not_panic() {
    let statuses = [
        "spawned",
        "ready",
        "running",
        "thinking",
        "blocked",
        "failed",
        "completed",
        "stopped",
        "unknown-status",
    ];
    for count in [0usize, 1, 3, 50, 400] {
        let members: Vec<GalleryMember> = (0..count)
            .map(|i| {
                let mut m = member(
                    &format!("agent-🐝-{i}"),
                    statuses[i % statuses.len()],
                    if i == 0 { Some("coordinator") } else { None },
                    &["line 一二三四五", "· 2s ago"],
                );
                m.todo = Some((i as u32, (i as u32).max(1)));
                m
            })
            .collect();
        for width in [0usize, 1, 2, 7, 8, 9, 40] {
            for height in [0usize, 1, 2, 3, 7, 20] {
                let _ = render_gallery(&members, width, height);
                let _ = render_swarm_panel(&members, count + 5, true, width, height);
                let _ = render_swarm_strip(
                    &members,
                    count + 5,
                    true,
                    &hints(),
                    Some("ctrl+t controls"),
                    usize::MAX / 2,
                    width,
                    12,
                );
            }
        }
    }
}

#[path = "swarm_gallery_tests/compact.rs"]
mod compact;
#[path = "swarm_gallery_dock_tests.rs"]
mod dock;
#[path = "swarm_gallery_tests/strip.rs"]
mod strip;
#[path = "swarm_gallery_tests/vertical.rs"]
mod vertical;
