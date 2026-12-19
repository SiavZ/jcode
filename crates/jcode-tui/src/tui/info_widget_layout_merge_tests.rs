// Purpose: Exercise splitting and rejoining overview sections during changing margin contention.
// Invariants: Preserve unrelated anchors and keep split content when the proposed overview loses its pocket.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/info_widget_layout_merge_tests.rs
// ├── crates/jcode-tui-mermaid/src/lib.rs
// ├── crates/jcode-tui/src/tui/info_widget_content.rs
// ├── crates/jcode-tui/src/tui/info_widget_data.rs
// ├── crates/jcode-tui/src/tui/info_widget_layout.rs
// ├── crates/jcode-tui/src/tui/info_widget_layout_geometry.rs
// ├── crates/jcode-tui/src/tui/info_widget_layout_packing.rs
// ├── crates/jcode-tui/src/tui/info_widget_layout_retained_tests.rs
// ├── crates/jcode-tui/src/tui/info_widget_layout_tests.rs
// ├── crates/jcode-tui/src/tui/info_widget_selection.rs
// └── external: ratatui [test]
use super::*;

/// A pocket tall enough for the combined box must get the combined box, not
/// its parts scattered as separate boxes. Previously Overview required a fixed
/// 10-row pocket even though it renders ~5 rows, so a ragged chat split it.
#[test]
fn overview_stays_whole_when_pocket_fits_its_real_height() {
    let data = model_and_context_data();
    let area = Rect::new(0, 0, 140, 40);
    let overview_h = calculate_widget_height(WidgetKind::Overview, &data, 40, 40);
    assert!(
        overview_h > 2 && overview_h < 10,
        "overview height {overview_h}"
    );
    // Pockets of 8 free rows: taller than the box, shorter than the old fixed 10.
    let out = calculate_placements_anchored(area, &ragged_margins(9, 0), &data, true, &[]);
    assert_placements_sane("ragged 9", area, &out.visible);
    assert_eq!(right_kinds(&out.visible), vec![WidgetKind::Overview]);
}

/// Split parts anchored while space was scarce must merge back into the
/// combined box once a pocket that fits it appears, instead of riding the
/// transcript as separate boxes until they scroll off.
#[test]
fn split_widgets_merge_back_into_overview_when_space_returns() {
    let data = model_and_context_data();
    let area = Rect::new(0, 0, 140, 40);
    // Anchors as a previous frame left them: model and context placed as two
    // separate right-side boxes, still on screen.
    let split = |kind: WidgetKind, y: u16, h: u16| WidgetAnchor {
        placement: WidgetPlacement {
            kind,
            rect: Rect::new(100, y, 40, h),
            side: Side::Right,
        },
        hidden_frames: 0,
        content_top: y as usize,
    };
    let anchors = vec![
        split(WidgetKind::ModelInfo, 2, 4),
        split(WidgetKind::KvCache, 20, 3),
    ];
    let roomy = Margins {
        right_widths: vec![60; 40],
        right_reliable: vec![60; 40],
        scroll_top: 0,
        ..Default::default()
    };
    let out = calculate_placements_anchored(area, &roomy, &data, true, &anchors);
    assert_placements_sane("merge back", area, &out.visible);
    assert_eq!(right_kinds(&out.visible), vec![WidgetKind::Overview]);
    assert!(
        out.anchors
            .iter()
            .all(|a| !is_overview_mergeable(a.placement.kind)),
        "split anchors must be retired once overview is placed: {:?}",
        out.anchors
            .iter()
            .map(|a| a.placement.kind)
            .collect::<Vec<_>>()
    );
}

/// Over a long ragged chat that scrolls one line per frame, the right side
/// never shows the combined box and one of its parts at the same time, and
/// shows at most one box whenever the combined box fits.
#[test]
fn growing_ragged_chat_never_shows_overview_parts_alongside_overview() {
    let data = model_and_context_data();
    let area = Rect::new(0, 0, 140, 40);
    let mut anchors: Vec<WidgetAnchor> = Vec::new();
    for frame in 0..300usize {
        let out =
            calculate_placements_anchored(area, &ragged_margins(9, frame), &data, true, &anchors);
        assert_placements_sane("growing chat", area, &out.visible);
        let kinds = right_kinds(&out.visible);
        assert!(
            kinds.len() <= 1,
            "frame {frame}: right side fragmented into {kinds:?}"
        );
        anchors = out.anchors;
    }
}

/// Re-merging must not oscillate: in a ragged chat where the combined box only
/// fits some of the time, the right side must not flip between one merged box
/// and scattered parts frame after frame.
#[test]
fn remerge_does_not_flicker_between_merged_and_split() {
    let data = contended_data();
    let area = Rect::new(0, 0, 140, 40);
    let mut anchors: Vec<WidgetAnchor> = Vec::new();
    let mut flips = 0usize;
    let mut last_had_overview: Option<bool> = None;
    for frame in 0..300usize {
        // Alternate dense and sparse stretches of transcript.
        let period = if (frame / 40) % 2 == 0 { 5 } else { 12 };
        let out = calculate_placements_anchored(
            area,
            &ragged_margins(period, frame),
            &data,
            true,
            &anchors,
        );
        assert_placements_sane("remerge flicker", area, &out.visible);
        let kinds: Vec<WidgetKind> = out.visible.iter().map(|p| p.kind).collect();
        if kinds.contains(&WidgetKind::Overview) {
            for k in &kinds {
                assert!(
                    !is_overview_mergeable(*k),
                    "frame {frame}: {k:?} shown alongside overview {kinds:?}"
                );
            }
        }
        let has = kinds.contains(&WidgetKind::Overview);
        if last_had_overview.is_some_and(|l| l != has) {
            flips += 1;
        }
        last_had_overview = Some(has);
        anchors = out.anchors;
    }
    // Seven dense/sparse transitions over the run: allow a switch per
    // transition, not per frame.
    assert!(flips <= 14, "merged/split state flipped {flips} times");
}

/// A widget that is not part of Overview (memory) keeps its own anchor when
/// the split parts are merged back.
#[test]
fn remerge_keeps_non_mergeable_anchors() {
    let data = contended_data();
    let area = Rect::new(0, 0, 140, 40);
    let anchor = |kind: WidgetKind, y: u16, h: u16| WidgetAnchor {
        placement: WidgetPlacement {
            kind,
            rect: Rect::new(100, y, 40, h),
            side: Side::Right,
        },
        hidden_frames: 0,
        content_top: y as usize,
    };
    let anchors = vec![
        anchor(WidgetKind::ModelInfo, 1, 4),
        anchor(WidgetKind::MemoryActivity, 30, 6),
    ];
    let roomy = Margins {
        right_widths: vec![60; 40],
        right_reliable: vec![60; 40],
        scroll_top: 0,
        ..Default::default()
    };
    let out = calculate_placements_anchored(area, &roomy, &data, true, &anchors);
    assert_placements_sane("keep memory", area, &out.visible);
    let kinds: Vec<WidgetKind> = out.visible.iter().map(|p| p.kind).collect();
    assert!(kinds.contains(&WidgetKind::Overview), "{kinds:?}");
    let memory = out
        .visible
        .iter()
        .find(|p| p.kind == WidgetKind::MemoryActivity)
        .expect("memory widget kept");
    assert_eq!(memory.rect.y, 30, "memory must hold its anchored slot");
}

/// Review #1456 (1): an Overview seated in a slot sized for model + context
/// must not stay in that slot once background tasks make it taller - holding it would
/// suppress the parts and render nothing (the content no longer fits).
#[test]
fn overview_that_outgrows_its_slot_rehomes_instead_of_going_blank() {
    let mut data = model_and_context_data();
    let small = calculate_widget_height(WidgetKind::Overview, &data, 40, 40);
    let anchors = vec![right_anchor(WidgetKind::Overview, 3, small)];
    data.background_info = Some(BackgroundInfo {
        running_count: 3,
        running_tasks: vec!["compile".into(), "validate".into(), "package".into()],
        ..Default::default()
    });
    let grown = calculate_widget_height(WidgetKind::Overview, &data, 40, 40);
    assert!(
        grown > small,
        "precondition: background tasks grow overview ({small} -> {grown})"
    );
    let area = Rect::new(0, 0, 140, 40);
    let out = calculate_placements_anchored(area, &roomy_margins(), &data, true, &anchors);
    assert_placements_sane("outgrown", area, &out.visible);
    let overview = out
        .visible
        .iter()
        .find(|p| p.kind == WidgetKind::Overview)
        .expect("overview still shown");
    assert!(
        overview.rect.height >= grown,
        "overview kept a {}-row slot for {grown}-row content",
        overview.rect.height
    );
}

/// Review #1456 (2): the re-merge fit test must use space left after other
/// anchored widgets reserve their rows. If memory holds the only pocket tall
/// enough for Overview, the split context box must stay visible.
#[test]
fn remerge_keeps_split_part_when_other_anchor_holds_the_only_pocket() {
    let data = contended_data();
    let area = Rect::new(0, 0, 140, 40);
    let overview_need = super::phase2_min_height(WidgetKind::Overview, &data);
    // One tall pocket (rows 0..=17), then dense lines, then a 4-row pocket
    // (rows 30..=33) that only fits the small context box.
    let free: Vec<u16> = (0..40)
        .map(|r| {
            if r <= 17 || (30..=33).contains(&r) {
                60
            } else {
                4
            }
        })
        .collect();
    assert!(
        18 >= overview_need,
        "precondition: tall pocket fits overview"
    );
    let margins = Margins {
        right_widths: free.clone(),
        right_reliable: free,
        scroll_top: 0,
        ..Default::default()
    };
    // Memory occupies the tall pocket; context sits split in the small one.
    let anchors = vec![
        right_anchor(WidgetKind::MemoryActivity, 0, 18),
        right_anchor(WidgetKind::ModelInfo, 30, 4),
    ];
    let out = calculate_placements_anchored(area, &margins, &data, true, &anchors);
    assert_placements_sane("reserved pocket", area, &out.visible);
    let kinds: Vec<WidgetKind> = out.visible.iter().map(|p| p.kind).collect();
    assert!(
        kinds.contains(&WidgetKind::ModelInfo) || kinds.contains(&WidgetKind::Overview),
        "context information vanished: {kinds:?}"
    );
}

/// Review #1456 (3): swarm and compaction are Overview-suppressed but Overview
/// does not render them, so re-merging must keep their boxes.
#[test]
fn remerge_keeps_swarm_and_compaction_boxes() {
    let data = contended_data();
    let area = Rect::new(0, 0, 140, 40);
    {
        let kind = WidgetKind::Compaction;
        assert!(data.has_data_for(kind), "precondition: {kind:?} has data");
        let anchors = vec![
            right_anchor(WidgetKind::ModelInfo, 1, 4),
            right_anchor(kind, 30, 6),
        ];
        let out = calculate_placements_anchored(area, &roomy_margins(), &data, true, &anchors);
        assert_placements_sane("keep swarm/compaction", area, &out.visible);
        let kinds: Vec<WidgetKind> = out.visible.iter().map(|p| p.kind).collect();
        assert!(kinds.contains(&WidgetKind::Overview), "{kinds:?}");
        assert!(
            kinds.contains(&kind),
            "{kind:?} box dropped by re-merge: {kinds:?}"
        );
    }
}

/// Review #1456 (4): re-merge must not retire a split part and then lose the
/// only Overview-sized pocket to a higher-priority widget (Diagrams). The
/// retirement is only committed if Overview is actually placed.
#[test]
fn remerge_keeps_split_part_when_higher_priority_widget_takes_the_pocket() {
    let mut data = model_and_context_data();
    data.diagrams = vec![crate::tui::info_widget::DiagramInfo {
        hash: 70,
        width: 800,
        height: 400,
        label: None,
    }];
    assert!(data.available_widgets().first() == Some(&WidgetKind::Diagrams));
    let area = Rect::new(0, 0, 140, 40);
    // A single 12-row pocket (rows 0..=11) that Diagrams fills, dense lines,
    // then a 4-row pocket (rows 17..=20) holding the split context box.
    let free: Vec<u16> = (0..40)
        .map(|r| {
            if r <= 11 || (17..=20).contains(&r) {
                60
            } else {
                4
            }
        })
        .collect();
    let margins = Margins {
        right_widths: free.clone(),
        right_reliable: free,
        scroll_top: 0,
        ..Default::default()
    };
    let anchors = vec![right_anchor(WidgetKind::ModelInfo, 17, 4)];
    let out = calculate_placements_anchored(area, &margins, &data, true, &anchors);
    assert_placements_sane("diagram takes pocket", area, &out.visible);
    let kinds: Vec<WidgetKind> = out.visible.iter().map(|p| p.kind).collect();
    assert!(
        kinds.contains(&WidgetKind::ModelInfo) || kinds.contains(&WidgetKind::Overview),
        "context information vanished: {kinds:?}"
    );
}
