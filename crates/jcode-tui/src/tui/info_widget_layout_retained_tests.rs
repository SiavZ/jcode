// Purpose: Exercise seven-row identity pockets, lookahead fallback and settled account reflow.
// Invariants: Grow a resident overview when possible and retain usable short runtime slots until the full account panel fits.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/info_widget_layout_retained_tests.rs
// ├── crates/jcode-base/src/prompt.rs
// ├── crates/jcode-tui/src/tui/info_widget_content.rs
// ├── crates/jcode-tui/src/tui/info_widget_data.rs
// ├── crates/jcode-tui/src/tui/info_widget_layout.rs
// ├── crates/jcode-tui/src/tui/info_widget_layout_geometry.rs
// ├── crates/jcode-tui/src/tui/info_widget_layout_tests.rs
// ├── crates/jcode-tui/src/tui/info_widget_selection.rs
// ├── crates/jcode-tui/src/tui/info_widget_snapshots.rs
// ├── crates/jcode-tui/src/tui/info_widget_state.rs
// └── external: ratatui [test]
use super::*;

pub(super) fn model_and_context_data() -> InfoWidgetData {
    InfoWidgetData {
        model: Some("GLM-5.3".to_string()),
        provider_name: Some("e2e-mock".to_string()),
        upstream_provider: Some("test-upstream".into()),
        usage_info: Some(crate::tui::info_widget::UsageInfo {
            provider: crate::tui::info_widget::UsageProvider::Anthropic,
            five_hour: 0.2,
            seven_day: 0.4,
            available: true,
            ..Default::default()
        }),
        context_info: Some(crate::prompt::ContextInfo {
            system_prompt_chars: 20_000,
            total_chars: 200_000,
            ..Default::default()
        }),
        ..Default::default()
    }
}

/// Ragged chat: a full-width line every `period` rows, so the tallest free
/// pocket is `period - 1` rows.
pub(super) fn ragged_margins(period: usize, scroll_top: usize) -> Margins {
    let free: Vec<u16> = (0..40)
        .map(|r| {
            if (scroll_top + r) % period == period - 1 {
                4
            } else {
                60
            }
        })
        .collect();
    Margins {
        right_widths: free.clone(),
        right_reliable: free,
        scroll_top,
        ..Default::default()
    }
}

pub(super) fn right_kinds(placements: &[WidgetPlacement]) -> Vec<WidgetKind> {
    placements
        .iter()
        .filter(|p| p.side == Side::Right)
        .map(|p| p.kind)
        .collect()
}

#[test]
fn overview_with_identity_fits_seven_row_pockets() {
    let data = model_and_context_data();
    let area = Rect::new(0, 0, 140, 40);
    assert_eq!(
        calculate_widget_height(WidgetKind::Overview, &data, 40, 40),
        7
    );
    let out = calculate_placements_anchored(area, &ragged_margins(8, 0), &data, true, &[]);
    assert_placements_sane("seven-row overview", area, &out.visible);
    assert_eq!(right_kinds(&out.visible), vec![WidgetKind::Overview]);
    assert_eq!(out.visible[0].rect.height, 7);
}

#[test]
fn resident_overview_grows_before_reliable_pocket_rehoming() {
    let mut data = model_and_context_data();
    let small = calculate_widget_height(WidgetKind::Overview, &data, 40, 40);
    data.background_info = contended_overview_data().background_info;
    let grown = calculate_widget_height(WidgetKind::Overview, &data, 40, 40);
    assert!(grown > small && grown > 5);
    let area = Rect::new(0, 3, 140, 40);
    // New residents can only use five-row pockets, but this resident has room.
    let margins = Margins {
        right_reliable: ragged_margins(6, 0).right_reliable,
        content_start_row: 5,
        content_churning: true,
        ..roomy_margins()
    };
    let mut anchor = right_anchor(WidgetKind::Overview, 5, small);
    anchor.placement.rect.y += area.y;
    let mut anchors = vec![anchor];
    for _ in 0..2 {
        let out = calculate_placements_anchored(area, &margins, &data, true, &anchors);
        assert_placements_sane("grown resident", area, &out.visible);
        assert_eq!(right_kinds(&out.visible), vec![WidgetKind::Overview]);
        assert_eq!(out.visible[0].rect.height, grown);
        assert_eq!(out.visible[0].rect.y, area.y + 5);
        anchors = out.anchors;
    }
}

#[test]
fn lookahead_pockets_do_not_hide_compact_overview() {
    let data = model_and_context_data();
    let area = Rect::new(0, 0, 140, 32);
    assert_eq!(
        calculate_widget_height(WidgetKind::Overview, &data, 40, 32),
        7
    );
    let margins = Margins {
        right_widths: (0..32)
            .map(|row| if row % 8 == 0 { 4 } else { 60 })
            .collect(),
        // Two guarded rows around each full-width line shrink seven-row pockets to three.
        right_reliable: (0..32)
            .map(|row| if (3..=5).contains(&(row % 8)) { 60 } else { 4 })
            .collect(),
        ..Default::default()
    };
    let out = calculate_placements_anchored(area, &margins, &data, true, &[]);
    assert_placements_sane("look-ahead fallback", area, &out.visible);
    assert_eq!(right_kinds(&out.visible), vec![WidgetKind::Overview]);
    assert_eq!(out.visible[0].rect.height, 7);
}

#[test]
fn reliable_three_row_card_is_kept_when_overview_cannot_fit() {
    let data = model_and_context_data();
    let area = Rect::new(0, 0, 140, 3);
    let margins = Margins {
        right_widths: vec![60; 3],
        right_reliable: vec![30; 3],
        ..Default::default()
    };
    let out = calculate_placements_anchored(area, &margins, &data, true, &[]);
    assert_placements_sane("three-row reliable card", area, &out.visible);
    assert_eq!(right_kinds(&out.visible), vec![WidgetKind::ModelInfo]);
    assert_eq!(out.visible[0].rect.width, 30);
}

#[test]
fn runtime_rehomes_to_fit_provider_and_selected_account() {
    let data = InfoWidgetData {
        model: Some("claude-sonnet-4-6".into()),
        provider_name: Some("Claude Code".into()),
        window_account: Some(crate::tui::info_widget::WindowAccount {
            label: "panel-work".into(),
            pinned: true,
            is_default: false,
        }),
        ..Default::default()
    };
    let area = Rect::new(0, 0, 140, 16);
    let widths = vec![40, 40, 40, 0, 0, 0, 0, 0, 40, 40, 40, 40, 40, 0, 0, 0];
    let margins = Margins {
        right_widths: widths.clone(),
        right_reliable: widths,
        ..Default::default()
    };
    let anchor = right_anchor(WidgetKind::ModelInfo, 0, 3);
    for previous in [vec![], vec![anchor]] {
        let out = crate::tui::info_widget::calculate_placements_with_reflow(
            area, &margins, &data, true, &previous,
        );
        assert_placements_sane("full runtime identity", area, &out.visible);
        assert_eq!(right_kinds(&out.visible), vec![WidgetKind::ModelInfo]);
        assert_eq!(out.visible[0].rect.y, 8);
        assert_eq!(out.visible[0].rect.height, 5);
    }
}
