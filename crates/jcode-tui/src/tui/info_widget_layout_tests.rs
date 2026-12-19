// Purpose: Exercise degenerate screens, conflicting widgets, high usage, shifted areas and oversized margin profiles.
// Invariants: Check containment and pairwise disjointness and avoid duplicating overview facts in split cards.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/info_widget_layout_tests.rs
// ├── crates/jcode-base/src/prompt.rs
// ├── crates/jcode-protocol/src/swarm_status.rs
// ├── crates/jcode-tui/src/tui/info_widget_data.rs
// ├── crates/jcode-tui/src/tui/info_widget_layout.rs
// ├── crates/jcode-tui/src/tui/info_widget_layout_geometry.rs
// ├── crates/jcode-tui/src/tui/info_widget_layout_merge_tests.rs
// ├── crates/jcode-tui/src/tui/info_widget_layout_retained_tests.rs
// ├── crates/jcode-tui/src/tui/info_widget_layout_scroll_tests.rs
// ├── crates/jcode-tui/src/tui/info_widget_selection.rs
// ├── crates/jcode-tui/src/tui/info_widget_snapshots.rs
// └── external: ratatui [test]
//! Regression tests for multi-widget placement contention and degenerate
//! terminal sizes.
//!
//! These pin three invariants of [`calculate_placements_anchored`]:
//!
//! 1. Panic safety: any combination of tiny margins/areas (including margin
//!    profiles that disagree with the area size) must never panic.
//! 2. Containment: every placement stays inside the messages area, so widgets
//!    can never clobber the banner above or the input/status rows below.
//! 3. Disjointness: placed widgets never overlap each other, even when several
//!    widgets (background, overview, memory, ...) compete for the same
//!    margin pockets and lower-priority widgets are silently dropped.

use super::*;
use crate::tui::info_widget::{
    BackgroundInfo, CacheHitInfo, CompactionInfo, DirtyFile, GitInfo, InfoWidgetData, MemoryInfo,
    SwarmInfo, UsageInfo, UsageProvider,
};

/// Kitchen-sink data: all represented widgets compete for margin space.
fn contended_data() -> InfoWidgetData {
    InfoWidgetData {
        model: Some("claude-test-1".to_string()),
        provider_name: Some("anthropic".to_string()),
        session_count: Some(3),
        // Runtime facts upstream still renders, so the Runtime box has a body.
        upstream_provider: Some("openrouter".to_string()),
        tokens_per_second: Some(42.0),
        queue_mode: Some(true),
        context_info: Some(crate::prompt::ContextInfo {
            system_prompt_chars: 20_000,
            total_chars: 60_000,
            ..Default::default()
        }),
        memory_info: Some(MemoryInfo {
            total_count: 4,
            ..Default::default()
        }),
        swarm_info: Some(SwarmInfo {
            session_count: 4,
            subagent_status: Some("running subtask".to_string()),
            session_names: vec!["alpha".to_string(), "beta".to_string()],
            // Managed agents make the SwarmStatus dock eligible, adding a
            // high-priority contender to the placement contention.
            managed_members: vec![
                crate::protocol::SwarmMemberStatus {
                    session_id: "worker-1".to_string(),
                    friendly_name: Some("worker-1".to_string()),
                    status: "running".to_string(),
                    detail: None,
                    task_label: None,
                    role: Some("coordinator".to_string()),
                    is_headless: Some(true),
                    live_attachments: None,
                    status_age_secs: Some(2),
                    output_tail: Some("doing work".to_string()),
                    report_back_to_session_id: Some("parent".to_string()),
                    todo_progress: Some((1, 4)),
                    todo_items: Vec::new(),
                    runtime: crate::protocol::SwarmMemberRuntime::default(),
                },
                crate::protocol::SwarmMemberStatus {
                    session_id: "worker-2".to_string(),
                    friendly_name: Some("worker-2".to_string()),
                    status: "blocked".to_string(),
                    detail: None,
                    task_label: None,
                    role: None,
                    is_headless: Some(true),
                    live_attachments: None,
                    status_age_secs: Some(30),
                    output_tail: None,
                    report_back_to_session_id: Some("parent".to_string()),
                    todo_progress: None,
                    todo_items: Vec::new(),
                    runtime: crate::protocol::SwarmMemberRuntime::default(),
                },
            ],
            ..Default::default()
        }),
        background_info: Some(BackgroundInfo {
            running_count: 2,
            running_tasks: vec!["bash".to_string(), "task".to_string()],
            ..Default::default()
        }),
        usage_info: Some(UsageInfo {
            provider: UsageProvider::Anthropic,
            primary_limit_label: Some("5-hour".to_string()),
            five_hour: 0.4,
            secondary_limit_label: Some("Weekly".to_string()),
            seven_day: 0.6,
            available: true,
            ..Default::default()
        }),
        cache_hit_info: Some(CacheHitInfo {
            reported_input_tokens: 2_000,
            prompt_tokens: Some(2_000),
            read_tokens: 1_500,
            ..Default::default()
        }),
        compaction_info: Some(CompactionInfo {
            is_compacting: false,
            compacted_messages: 12,
            active_messages: 6,
            summary_chars: 500,
            mode: "auto".to_string(),
        }),
        git_info: Some(GitInfo {
            branch: "master".to_string(),
            modified: 2,
            staged: 1,
            untracked: 1,
            ahead: 1,
            behind: 0,
            dirty_files: vec![DirtyFile::new('M', "a.rs"), DirtyFile::new('M', "b.rs")],
            dirty_total: 2,
            ..Default::default()
        }),
        ..Default::default()
    }
}

fn rects_overlap(a: &Rect, b: &Rect) -> bool {
    let ax2 = a.x as u32 + a.width as u32;
    let ay2 = a.y as u32 + a.height as u32;
    let bx2 = b.x as u32 + b.width as u32;
    let by2 = b.y as u32 + b.height as u32;
    ((a.x as u32) < bx2 && (b.x as u32) < ax2) && ((a.y as u32) < by2 && (b.y as u32) < ay2)
}

/// All placements must be non-degenerate, inside the messages area, and
/// pairwise disjoint.
fn assert_placements_sane(label: &str, area: Rect, placements: &[WidgetPlacement]) {
    for p in placements {
        assert!(
            p.rect.width > 0 && p.rect.height > 0,
            "{label}: degenerate placement {:?}",
            p
        );
        assert!(
            p.rect.x >= area.x
                && p.rect.y >= area.y
                && p.rect.x as u32 + p.rect.width as u32 <= area.x as u32 + area.width as u32
                && p.rect.y as u32 + p.rect.height as u32 <= area.y as u32 + area.height as u32,
            "{label}: placement escapes area {area:?}: {:?}",
            p
        );
    }
    for i in 0..placements.len() {
        for j in (i + 1)..placements.len() {
            assert!(
                !rects_overlap(&placements[i].rect, &placements[j].rect),
                "{label}: placements overlap: {:?} vs {:?}",
                placements[i],
                placements[j]
            );
        }
    }
}

fn margins_for(width: u16, rows: usize, centered: bool) -> Margins {
    Margins {
        right_widths: vec![width; rows],
        left_widths: if centered {
            vec![width; rows]
        } else {
            Vec::new()
        },
        centered,
        scroll_top: 10,
        ..Default::default()
    }
}

/// (a) Panic safety and containment across degenerate terminal sizes with all
/// widgets eligible: margin widths 0-12 (plus a few placeable widths) and
/// heights 0-5 (plus a few placeable heights), fresh and with carried anchors.
#[test]
fn degenerate_sizes_with_full_contention_never_panic_or_escape() {
    let data = contended_data();

    // Anchors captured from a healthy frame, then replayed into every
    // degenerate frame to exercise the Phase 1 (pinned-anchor) paths too.
    // Note: real margins always partition free space around content, so
    // left + right widths never exceed the area width; the synthetic margins
    // here respect that invariant (40 + 40 <= 100).
    let healthy_area = Rect::new(2, 1, 100, 12);
    let healthy =
        calculate_placements_anchored(healthy_area, &margins_for(40, 12, false), &data, true, &[]);
    assert!(
        !healthy.visible.is_empty(),
        "healthy frame should place at least one widget"
    );

    let widths: Vec<u16> = (0..=12).chain([24, 30, 40]).collect();
    let heights: Vec<u16> = (0..=5).chain([6, 8, 12]).collect();
    for &margin_w in &widths {
        for &h in &heights {
            for centered in [false, true] {
                let label = format!("margin_w={margin_w} h={h} centered={centered}");
                let area = Rect::new(2, 1, 100, h);
                let margins = margins_for(margin_w, h as usize, centered);

                let fresh = calculate_placements_anchored(area, &margins, &data, true, &[]);
                assert_placements_sane(&format!("{label} (fresh)"), area, &fresh.visible);

                // Same frame with the fresh anchors fed back (steady state).
                let steady =
                    calculate_placements_anchored(area, &margins, &data, true, &fresh.anchors);
                assert_placements_sane(&format!("{label} (steady)"), area, &steady.visible);

                // Anchors recorded against a bigger frame must not let a
                // widget escape a now-smaller area.
                let shrunk =
                    calculate_placements_anchored(area, &margins, &data, true, &healthy.anchors);
                assert_placements_sane(&format!("{label} (shrunk)"), area, &shrunk.visible);
            }
        }
    }
}

/// (b) When Overview is shown, its mergeable widgets (background,
/// swarm, ...) must not also place standalone.
#[test]
fn overview_suppresses_mergeable_widgets_under_contention() {
    let data = contended_data();
    let area = Rect::new(0, 0, 100, 40);
    let outcome =
        calculate_placements_anchored(area, &margins_for(40, 40, false), &data, true, &[]);
    assert_placements_sane("overview contention", area, &outcome.visible);
    let kinds: Vec<WidgetKind> = outcome.visible.iter().map(|p| p.kind).collect();
    assert!(
        kinds.contains(&WidgetKind::Overview),
        "overview should place with ample space, got {kinds:?}"
    );
    for kind in &kinds {
        if *kind != WidgetKind::Overview {
            assert!(
                !is_overview_mergeable(*kind),
                "mergeable widget {kind:?} placed alongside overview: {kinds:?}"
            );
        }
    }
}

#[test]
fn high_usage_is_not_duplicated_when_overview_can_fit() {
    let mut data = contended_data();
    data.usage_info.as_mut().unwrap().seven_day = 0.94;
    let area = Rect::new(0, 0, 100, 60);
    let margins = margins_for(40, 60, false);
    assert!(
        data.effective_priority(WidgetKind::UsageLimits)
            < data.effective_priority(WidgetKind::Overview)
    );

    // Exercise both a fresh priority-promoted card and a standalone card
    // carried from a previous frame before Overview had a place.
    let usage_anchor = WidgetAnchor {
        placement: WidgetPlacement {
            kind: WidgetKind::UsageLimits,
            rect: Rect::new(60, 55, 40, 5),
            side: Side::Right,
        },
        hidden_frames: 0,
        content_top: margins.scroll_top + 55,
    };
    for anchors in [Vec::new(), vec![usage_anchor]] {
        let outcome = calculate_placements_anchored(area, &margins, &data, true, &anchors);
        assert_placements_sane("high usage", area, &outcome.visible);
        assert!(
            outcome
                .visible
                .iter()
                .any(|p| p.kind == WidgetKind::Overview)
        );
        assert!(
            !outcome
                .visible
                .iter()
                .any(|p| p.kind == WidgetKind::UsageLimits)
        );
        assert!(
            !outcome
                .anchors
                .iter()
                .any(|a| a.placement.kind == WidgetKind::UsageLimits)
        );
        let steady = calculate_placements_anchored(area, &margins, &data, true, &outcome.anchors);
        assert!(
            steady
                .visible
                .iter()
                .any(|p| p.kind == WidgetKind::Overview)
        );
        assert!(
            !steady
                .visible
                .iter()
                .any(|p| p.kind == WidgetKind::UsageLimits)
        );
    }
}

#[test]
fn high_usage_stays_visible_when_overview_cannot_fit() {
    let mut data = contended_data();
    data.usage_info.as_mut().unwrap().seven_day = 0.94;
    let area = Rect::new(0, 0, 100, 7);
    let outcome = calculate_placements_anchored(area, &margins_for(40, 7, false), &data, true, &[]);
    assert!(
        !outcome
            .visible
            .iter()
            .any(|p| p.kind == WidgetKind::Overview)
    );
    assert!(
        outcome
            .visible
            .iter()
            .any(|p| p.kind == WidgetKind::UsageLimits)
    );
}

/// Managed agents stay in the progress view, never in a redundant margin dock.
#[test]
fn swarm_status_widget_is_never_available() {
    let data = contended_data();
    assert!(!data.has_data_for(WidgetKind::SwarmStatus));
    assert!(!data.available_widgets().contains(&WidgetKind::SwarmStatus));
    let area = Rect::new(0, 0, 100, 40);
    let outcome = calculate_placements_anchored(area, &margins_for(40, 40, true), &data, true, &[]);
    assert!(
        outcome
            .visible
            .iter()
            .all(|p| p.kind != WidgetKind::SwarmStatus)
    );

    // Without managed members the widget stays out of layout entirely, no
    // matter how rich the rest of swarm_info is (legacy session-list data).
    let mut without = contended_data();
    without
        .swarm_info
        .as_mut()
        .expect("swarm info")
        .managed_members
        .clear();
    assert!(
        !without.has_data_for(WidgetKind::SwarmStatus),
        "SwarmStatus must stay hidden without managed agents"
    );
    assert!(
        !without
            .available_widgets()
            .contains(&WidgetKind::SwarmStatus)
    );

    let area = Rect::new(0, 0, 100, 40);
    let outcome =
        calculate_placements_anchored(area, &margins_for(40, 40, true), &without, true, &[]);
    assert!(
        outcome
            .visible
            .iter()
            .all(|p| p.kind != WidgetKind::SwarmStatus),
        "SwarmStatus should never be placed without managed agents"
    );
}

/// A margin profile longer than the messages area (caller bug or stale data)
/// must not let widgets place below the viewport, where they would draw over
/// the input and status rows.
#[test]
fn margin_profile_longer_than_area_cannot_place_below_viewport() {
    let data = contended_data();
    let area = Rect::new(0, 0, 100, 8);
    let margins = margins_for(40, 50, false);

    let fresh = calculate_placements_anchored(area, &margins, &data, true, &[]);
    assert_placements_sane("long profile (fresh)", area, &fresh.visible);

    // Anchors recorded against a 40-row frame, replayed into the 8-row frame
    // with the oversized profile: Phase 1 must not keep a placement whose rows
    // exist in the profile but not in the area.
    let tall_area = Rect::new(0, 0, 100, 40);
    let tall =
        calculate_placements_anchored(tall_area, &margins_for(40, 40, false), &data, true, &[]);
    let shrunk = calculate_placements_anchored(area, &margins, &data, true, &tall.anchors);
    assert_placements_sane("long profile (stale anchors)", area, &shrunk.visible);
}

/// When the messages area shifts down between frames (e.g. a banner appears
/// above it), anchors recorded against the old, higher area must be dropped
/// and re-homed inside the new bounds instead of rendering over the banner.
#[test]
fn stale_anchor_above_shifted_area_is_rehomed_not_drawn_out_of_bounds() {
    let data = contended_data();

    let area0 = Rect::new(0, 0, 80, 20);
    let first = calculate_placements_anchored(area0, &margins_for(40, 20, false), &data, true, &[]);
    assert!(!first.visible.is_empty());
    // Shift past an actual resident, independent of how many non-plan
    // widgets currently fit in the layout.
    let shifted_y = first.visible.iter().map(|p| p.rect.y).min().unwrap() + 1;
    assert!(shifted_y < area0.height);
    let area1 = Rect::new(0, shifted_y, 80, area0.height - shifted_y);
    let second = calculate_placements_anchored(
        area1,
        &margins_for(40, area1.height as usize, false),
        &data,
        true,
        &first.anchors,
    );
    assert_placements_sane("shifted area", area1, &second.visible);
}

fn right_anchor(kind: WidgetKind, y: u16, h: u16) -> WidgetAnchor {
    WidgetAnchor {
        placement: WidgetPlacement {
            kind,
            rect: Rect::new(100, y, 40, h),
            side: Side::Right,
        },
        hidden_frames: 0,
        content_top: y as usize,
    }
}

fn roomy_margins() -> Margins {
    Margins {
        right_widths: vec![60; 40],
        right_reliable: vec![60; 40],
        scroll_top: 0,
        ..Default::default()
    }
}

#[path = "info_widget_layout_retained_tests.rs"]
mod retained;
use retained::{model_and_context_data, ragged_margins, right_kinds};

/// Model + context + KV cache + git: the Overview is ~8 rows, taller than the
/// pockets a ragged chat usually leaves, while each part fits on its own.
fn contended_overview_data() -> InfoWidgetData {
    InfoWidgetData {
        background_info: Some(BackgroundInfo {
            running_count: 2,
            running_tasks: vec!["compile".into(), "validate".into()],
            ..Default::default()
        }),
        ..model_and_context_data()
    }
}

#[path = "info_widget_layout_merge_tests.rs"]
mod merge;
#[path = "info_widget_layout_scroll_tests.rs"]
mod scroll;
