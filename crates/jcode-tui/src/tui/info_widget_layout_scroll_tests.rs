// Purpose: Replay wheel steps, edge collisions, top-band occlusion and growth of resident cards.
// Invariants: Retain disjoint slots while scrolling and rehome covered residents immediately once content settles.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/info_widget_layout_scroll_tests.rs
// ├── crates/jcode-memory-types/src/lib.rs
// ├── crates/jcode-tui/src/tui/info_widget_content.rs
// ├── crates/jcode-tui/src/tui/info_widget_data.rs
// ├── crates/jcode-tui/src/tui/info_widget_layout.rs
// ├── crates/jcode-tui/src/tui/info_widget_layout_geometry.rs
// ├── crates/jcode-tui/src/tui/info_widget_layout_retained_tests.rs
// ├── crates/jcode-tui/src/tui/info_widget_layout_tests.rs
// ├── crates/jcode-tui/src/tui/info_widget_selection.rs
// ├── crates/jcode-tui/src/tui/info_widget_snapshots.rs
// ├── external: ratatui [test]
// └── external: std [test]
use super::*;

/// Scroll the viewport over a ragged transcript like a mouse wheel does (a few
/// lines per step) and record what the right-hand box looks like each frame.
fn scroll_frames(
    data: &InfoWidgetData,
    area: Rect,
    margins_at: impl Fn(usize) -> Margins,
    scroll_tops: impl Iterator<Item = usize>,
) -> Vec<Vec<WidgetPlacement>> {
    let mut anchors: Vec<WidgetAnchor> = Vec::new();
    let mut frames = Vec::new();
    for scroll_top in scroll_tops {
        let out =
            calculate_placements_anchored(area, &margins_at(scroll_top), data, true, &anchors);
        assert_placements_sane(&format!("scroll {scroll_top}"), area, &out.visible);
        anchors = out.anchors;
        frames.push(out.visible);
    }
    frames
}

/// Reported bug: scrolling the chat broke the right-hand box apart. The box
/// rode its transcript line until that line scrolled past the viewport edge,
/// was dropped, and was re-homed from scratch into whatever pocket had settled
/// that frame, which usually only fit its parts. It came back as separate
/// Context / KV cache / Model boxes. Residents now stop at the viewport edge.
#[test]
fn scrolling_up_keeps_overview_whole_instead_of_splitting_it() {
    let data = contended_overview_data();
    let area = Rect::new(0, 0, 140, 40);
    // What the live trace showed: the text leaves room for the whole box
    // (long lines every 13 rows), but the settled space a *new* widget may be
    // placed in is scarce (pockets of 5 rows), which fits only the parts.
    let margins_at = |scroll_top: usize| {
        let wall = |r: usize, period: usize| (scroll_top + r).is_multiple_of(period);
        Margins {
            right_widths: (0..40).map(|r| if wall(r, 13) { 4 } else { 60 }).collect(),
            right_reliable: (0..40).map(|r| if wall(r, 6) { 4 } else { 60 }).collect(),
            scroll_top,
            ..Default::default()
        }
    };
    // Settle the box in a roomy frame at the bottom, then wheel up 3 lines at a time.
    let mut anchors = Vec::new();
    let roomy = calculate_placements_anchored(area, &roomy_margins_at(600), &data, true, &anchors);
    anchors = roomy.anchors;
    assert_eq!(right_kinds(&roomy.visible), vec![WidgetKind::Overview]);
    let mut scattered = 0;
    let mut shown = 0;
    for step in 1..=60 {
        let scroll_top = 600 - step * 3;
        let out =
            calculate_placements_anchored(area, &margins_at(scroll_top), &data, true, &anchors);
        assert_placements_sane(&format!("wheel {step}"), area, &out.visible);
        anchors = out.anchors;
        let kinds = right_kinds(&out.visible);
        if kinds == vec![WidgetKind::Overview] {
            shown += 1;
        } else if !kinds.is_empty() {
            scattered += 1;
        }
    }
    assert_eq!(
        scattered, 0,
        "Overview split into its parts while scrolling"
    );
    assert!(
        shown >= 50,
        "Overview visible on only {shown}/60 wheel steps"
    );
}

/// Guard for edge sticking: scrolling down (toward newer messages) pushes the
/// box past the bottom edge, and it must stay whole there.
#[test]
fn scrolling_down_keeps_overview_whole_at_bottom_edge() {
    let data = contended_overview_data();
    let area = Rect::new(0, 0, 140, 40);
    let frames = scroll_frames(&data, area, roomy_margins_at, (0..40).map(|s| 100 + s * 3));
    for (i, frame) in frames.iter().enumerate() {
        assert_eq!(
            right_kinds(frame),
            vec![WidgetKind::Overview],
            "frame {i}: {frame:?}"
        );
    }
}

/// Guard for edge sticking: a resident stuck at an edge must not bounce. An
/// earlier version of the fix re-bound it to the line it was pushed onto, so
/// it rode away from the edge and snapped back every frame.
#[test]
fn edge_stuck_overview_does_not_saw_tooth() {
    let data = contended_overview_data();
    let area = Rect::new(0, 0, 140, 40);
    let frames = scroll_frames(&data, area, roomy_margins_at, (0..30).map(|s| 900 - s * 3));
    let ys: Vec<u16> = frames
        .iter()
        .skip(15)
        .map(|f| {
            f.iter()
                .find(|p| p.kind == WidgetKind::Overview)
                .unwrap()
                .rect
                .y
        })
        .collect();
    assert!(
        ys.windows(2).all(|w| w[0] == w[1]),
        "edge-stuck overview moved: {ys:?}"
    );
}

/// Guard for edge sticking: two residents pushed toward the same edge must not
/// be drawn on top of each other (seen live while developing the fix).
#[test]
fn edge_stuck_residents_never_overlap() {
    let data = model_and_context_data();
    let area = Rect::new(0, 0, 140, 40);
    let anchors = vec![
        right_anchor(WidgetKind::KvCache, 30, 5),
        right_anchor(WidgetKind::ModelInfo, 34, 3),
    ];
    let mut prev = anchors;
    for step in 0..20 {
        let out =
            calculate_placements_anchored(area, &roomy_margins_at(step * 3), &data, true, &prev);
        assert_placements_sane(&format!("step {step}"), area, &out.visible);
        prev = out.anchors;
    }
}

fn roomy_margins_at(scroll_top: usize) -> Margins {
    Margins {
        scroll_top,
        ..roomy_margins()
    }
}

#[test]
fn remerge_keeps_slot_of_widget_hidden_below_top_band() {
    let mut data = InfoWidgetData {
        session_name: Some("slot-review".into()),
        connection_type: Some("https".into()),
        upstream_provider: Some("openrouter".into()),
        tokens_per_second: Some(42.0),
        memory_info: Some(MemoryInfo {
            total_count: 4,
            activity: Some(crate::tui::info_widget::MemoryActivity {
                state: crate::tui::info_widget::MemoryState::Embedding,
                state_since: std::time::Instant::now(),
                pipeline: None,
                recent_events: Vec::new(),
            }),
            ..Default::default()
        }),
        ..Default::default()
    };
    data.provider_name = Some("openai".into());
    data.service_tier = Some("priority".into());
    let mem_h = calculate_widget_height(WidgetKind::MemoryActivity, &data, 40, u16::MAX) as usize;
    data.cache_hit_info = Some(CacheHitInfo {
        reported_input_tokens: 2_000,
        prompt_tokens: Some(2_000),
        read_tokens: 1_500,
        ..Default::default()
    });
    let ov = calculate_widget_height(WidgetKind::Overview, &data, 40, u16::MAX) as usize;
    assert!(
        ov > 2 && ov < mem_h,
        "natural overview {ov} must fit below natural memory {mem_h}"
    );
    let part_h = calculate_widget_height(WidgetKind::ModelInfo, &data, 40, u16::MAX) as usize;
    assert!(part_h >= 2 && part_h < ov);
    let band = mem_h + 2;
    let rows = band + ov + 1 + 5 * (part_h + 1);
    let area = Rect::new(0, 0, 140, rows as u16);
    let widths_with = |covered: bool| -> Vec<u16> {
        (0..rows)
            .map(|r| {
                let blocked = r < band
                    || (covered
                        && if r < band + ov {
                            false
                        } else {
                            r == band + ov || (r - band - ov - 1) % (part_h + 1) == part_h
                        });
                if blocked { 0 } else { 40 }
            })
            .collect()
    };
    assert_eq!(
        widths_with(true)
            .windows(ov)
            .filter(|rows| rows.iter().all(|width| *width == 40))
            .count(),
        1,
        "the only natural Overview-sized pocket must intersect held memory"
    );
    let margins = |covered: bool, scroll_top: usize| Margins {
        right_widths: widths_with(covered),
        right_reliable: widths_with(covered),
        scroll_top,
        content_start_row: band,
        content_churning: true,
        ..Default::default()
    };
    let mut initial_data = data.clone();
    initial_data.cache_hit_info = None;
    let initial = calculate_placements_anchored(area, &margins(false, 0), &initial_data, true, &[]);
    let initial_memory = initial
        .anchors
        .iter()
        .find(|a| a.placement.kind == WidgetKind::MemoryActivity)
        .expect("real first frame must place active memory");
    assert_eq!(initial_memory.placement.rect.height as usize, mem_h);
    assert!(
        initial
            .anchors
            .iter()
            .any(|a| a.placement.kind != WidgetKind::MemoryActivity),
        "real split part must trigger remerge"
    );
    let hidden =
        calculate_placements_anchored(area, &margins(true, 200), &data, true, &initial.anchors);
    assert_placements_sane("hidden frame", area, &hidden.visible);
    let held = hidden
        .anchors
        .iter()
        .find(|a| a.placement.kind == WidgetKind::MemoryActivity)
        .expect("transient obstruction must hold memory anchor");
    assert!(held.hidden_frames > 0);
    assert!(
        !hidden
            .visible
            .iter()
            .any(|p| p.kind == WidgetKind::MemoryActivity)
    );
    let slot = (band, band + mem_h);
    for p in &hidden.visible {
        let (start, end) = (p.rect.y as usize, (p.rect.y + p.rect.height) as usize);
        assert!(
            end <= slot.0 || start >= slot.1,
            "{:?} stole hidden slot {slot:?}",
            p
        );
    }
    assert!(
        hidden
            .visible
            .iter()
            .any(|p| p.kind == WidgetKind::ModelInfo),
        "held memory leaves only natural split-part pockets, not an Overview pocket"
    );
    let cleared =
        calculate_placements_anchored(area, &margins(false, 200), &data, true, &hidden.anchors);
    assert_placements_sane("cleared frame", area, &cleared.visible);
    let back = cleared
        .visible
        .iter()
        .find(|p| p.kind == WidgetKind::MemoryActivity)
        .unwrap_or_else(|| panic!("memory stayed hidden: {:?}", cleared.visible));
    assert_eq!(back.rect.y as usize, band);
}

/// Content that grows under a resident widget must not make it vanish.
///
/// Startup repro: the Overview is placed for {usage, changes}, then History
/// adds the session row, so its body needs one more line than the slot it is
/// anchored to. Phase 1 used to keep the stale-height slot, the body no longer
/// fit, and the Overview rendered nothing for the rest of the session while
/// still holding the slot (so Phase 2 never re-homed it either).
#[test]
fn resident_overview_grows_in_place_when_its_content_grows() {
    let area = Rect::new(0, 0, 80, 30);
    let margins = margins_for(40, 30, false);
    let usage = UsageInfo {
        provider: UsageProvider::Anthropic,
        primary_limit_label: Some("5-hour".to_string()),
        secondary_limit_label: Some("Weekly".to_string()),
        available: true,
        ..Default::default()
    };
    let git = GitInfo {
        branch: "master".to_string(),
        modified: 1,
        dirty_files: vec![DirtyFile::new('M', "src/main.rs")],
        dirty_total: 1,
        ..Default::default()
    };
    let before = InfoWidgetData {
        usage_info: Some(usage),
        git_info: Some(git),
        ..Default::default()
    };
    let first = calculate_placements_anchored(area, &margins, &before, true, &[]);
    let overview = first
        .visible
        .iter()
        .find(|p| p.kind == WidgetKind::Overview)
        .expect("overview placed for usage + changes")
        .rect;

    let after = InfoWidgetData {
        session_name: Some("hare".to_string()),
        ..before.clone()
    };
    let second = calculate_placements_anchored(area, &margins, &after, true, &first.anchors);
    let grown = second
        .visible
        .iter()
        .find(|p| p.kind == WidgetKind::Overview)
        .expect("overview must stay placed after its content grows")
        .rect;
    let needed = crate::tui::info_widget::calculate_widget_height(
        WidgetKind::Overview,
        &after,
        grown.width,
        30,
    );
    assert!(
        grown.height >= needed,
        "slot must grow to fit the new body: {grown:?} needs {needed} (was {overview:?})"
    );
    assert_eq!(grown.x, overview.x, "resident must not jump sideways");
    assert_placements_sane("grown overview", area, &second.visible);
}

/// A resident whose slot is permanently covered by settled content re-homes
/// right away instead of staying hidden.
///
/// Startup repro: the `mcp:` header row arrives with History and lands under
/// the bottom of the Overview's slot. An idle client draws only a handful of
/// frames, so the frame-counted hide-in-place backstop never expired and the
/// Overview stayed invisible for the whole session.
#[test]
fn covered_resident_rehomes_immediately_when_content_is_settled() {
    let area = Rect::new(0, 0, 80, 30);
    let data = InfoWidgetData {
        background_info: Some(BackgroundInfo {
            running_count: 2,
            running_tasks: vec!["bash".into(), "task".into()],
            ..Default::default()
        }),
        ..Default::default()
    };
    let mut margins = margins_for(40, 30, false);
    let first = calculate_placements_anchored(area, &margins, &data, true, &[]);
    let anchored = first.visible.first().expect("a widget placed").clone();

    // A settled wide row now covers the anchored slot's first row, with plenty
    // of free space elsewhere in the margin.
    margins.right_widths[anchored.rect.y as usize] = 10;

    let settled = calculate_placements_anchored(area, &margins, &data, true, &first.anchors);
    let rehomed = settled
        .visible
        .iter()
        .find(|p| p.kind == anchored.kind)
        .unwrap_or_else(|| {
            panic!(
                "settled cover must re-home {:?}, not hide it",
                anchored.kind
            )
        });
    let covered = anchored.rect.y;
    assert!(
        !(rehomed.rect.y..rehomed.rect.y + rehomed.rect.height).contains(&covered),
        "re-homed slot must clear the covered row: {rehomed:?}"
    );
    assert_placements_sane("re-homed", area, &settled.visible);

    // The fork's sticky residents dodge a covered row as a whole, even
    // during churn, when another slot can fit them without splitting.
    margins.content_churning = true;
    let dodging = calculate_placements_anchored(area, &margins, &data, true, &first.anchors);
    let moved = dodging
        .visible
        .iter()
        .find(|p| p.kind == anchored.kind)
        .expect("churning cover with a nearby pocket keeps the resident visible");
    assert!(
        !(moved.rect.y..moved.rect.y + moved.rect.height).contains(&covered),
        "resident must dodge the covered row: {moved:?}"
    );
    assert!(
        moved.rect.height >= anchored.rect.height,
        "resident must stay whole while dodging"
    );
    assert_placements_sane("churning dodge", area, &dodging.visible);

    // With no nearby pocket, churn still hides in place and retains the
    // anchor, so the resident returns when the obstruction passes.
    margins.right_widths.fill(10);
    let churning = calculate_placements_anchored(area, &margins, &data, true, &first.anchors);
    assert!(
        !churning.visible.iter().any(|p| p.kind == anchored.kind),
        "churning cover hides in place"
    );
    assert!(
        churning
            .anchors
            .iter()
            .any(|a| a.placement.kind == anchored.kind),
        "and keeps its anchor to return to"
    );
}
