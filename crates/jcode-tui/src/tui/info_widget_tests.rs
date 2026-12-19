// Purpose: Check widget selection, provider accounting, tip cadence, cache yield and exhausted usage displays.
// Invariants: Test both accounting conventions and keep currency out of widget bodies. Share text and member fixtures with child tests.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/info_widget_tests.rs
// ├── crates/jcode-memory-types/src/lib.rs
// ├── crates/jcode-protocol/src/swarm_status.rs
// ├── crates/jcode-tui-core/src/graph_topology.rs
// ├── crates/jcode-tui/src/tui/info_widget_background_tests.rs
// ├── crates/jcode-tui/src/tui/info_widget_cache.rs
// ├── crates/jcode-tui/src/tui/info_widget_content.rs
// ├── crates/jcode-tui/src/tui/info_widget_data.rs
// ├── crates/jcode-tui/src/tui/info_widget_footer_tests.rs
// ├── crates/jcode-tui/src/tui/info_widget_frame.rs
// ├── crates/jcode-tui/src/tui/info_widget_gallery_tests.rs
// ├── crates/jcode-tui/src/tui/info_widget_layout_geometry.rs
// ├── crates/jcode-tui/src/tui/info_widget_memory_render.rs
// ├── crates/jcode-tui/src/tui/info_widget_memory_tests.rs
// ├── crates/jcode-tui/src/tui/info_widget_placement_tests.rs
// ├── crates/jcode-tui/src/tui/info_widget_render.rs
// ├── crates/jcode-tui/src/tui/info_widget_runtime_tests.rs
// ├── crates/jcode-tui/src/tui/info_widget_selection.rs
// ├── crates/jcode-tui/src/tui/info_widget_snapshots.rs
// ├── crates/jcode-tui/src/tui/info_widget_state.rs
// ├── crates/jcode-tui/src/tui/info_widget_swarm_tests.rs
// ├── crates/jcode-tui/src/tui/info_widget_tips.rs
// ├── crates/jcode-tui/src/tui/info_widget_usage.rs
// ├── crates/jcode-tui/src/tui/ui_input.rs
// ├── external: ratatui [test]
// └── external: std [test]
use super::{
    BackgroundInfo, CacheHitInfo, CacheMissAttribution, GraphEdge, GraphNode, InfoWidgetData,
    Margins, MemoryActivity, MemoryEvent, MemoryEventKind, MemoryInfo, MemoryState, PipelineState,
    StepStatus, SwarmInfo, UsageInfo, UsageProvider, WidgetKind, calculate_placements,
    calculate_widget_height, effective_prompt_tokens, occasional_status_tip,
    render_kv_cache_widget, render_memory_compact, render_memory_widget, render_usage_compact,
    render_usage_widget,
};
use crate::protocol::SwarmMemberStatus;
use ratatui::layout::Rect;
use std::time::{Duration, Instant};

#[path = "info_widget_runtime_tests.rs"]
mod runtime_tests;

fn lines_text_concat(lines: &[ratatui::text::Line<'_>]) -> String {
    lines
        .iter()
        .map(|line| {
            line.spans
                .iter()
                .map(|span| span.content.as_ref())
                .collect::<String>()
        })
        .collect::<Vec<_>>()
        .join("\n")
}

#[test]
fn widget_selection_has_no_plan_or_todo_variants() {
    let names: Vec<_> = WidgetKind::all_by_priority()
        .iter()
        .map(|kind| kind.as_str())
        .collect();
    assert!(
        !names
            .iter()
            .any(|name| name.contains("todo") || name.contains("plan"))
    );
    for retained in ["overview", "memory", "swarm", "background", "usage", "git"] {
        assert!(
            names.contains(&retained),
            "missing non-plan widget {retained}"
        );
    }
}

#[test]
fn effective_prompt_tokens_handles_split_and_subset_accounting() {
    // Anthropic-style split accounting: `input` is only the uncached remainder,
    // so cache_read pushed beyond input means the true prompt is the sum.
    assert_eq!(
        effective_prompt_tokens("anthropic", 2449, 19499, 684),
        22632
    );
    // OpenAI-style subset accounting: cached tokens are inside `input`.
    assert_eq!(effective_prompt_tokens("openai", 10000, 6000, 0), 10000);
    // No cache telemetry at all behaves like a plain input count.
    assert_eq!(effective_prompt_tokens("openai", 5000, 0, 0), 5000);
}

#[test]
fn cache_hit_ratio_uses_effective_prompt_for_split_providers() {
    // Mirrors a real Anthropic log line where read >> input and the old code
    // clamped the ratio to 100%.
    let cache = CacheHitInfo {
        reported_input_tokens: 2449,
        prompt_tokens: Some(22632),
        read_tokens: 19499,
        creation_tokens: 684,
        ..Default::default()
    };
    // 19499 / (2449 + 19499 + 684) = 0.8616...
    let ratio = cache.hit_ratio().expect("ratio");
    assert!((ratio - 0.8616).abs() < 0.01, "ratio was {ratio}");
}

#[test]
fn occasional_status_tip_only_shows_during_part_of_cycle() {
    assert!(occasional_status_tip(60, 5).is_none());
    assert!(occasional_status_tip(60, 27).is_none());
    assert!(occasional_status_tip(60, 28).is_some());
    assert!(occasional_status_tip(60, 39).is_some());
    assert!(occasional_status_tip(60, 40).is_none());
    assert!(occasional_status_tip(60, 89).is_none());
}

#[test]
fn kv_cache_widget_shows_session_hit_ratio() {
    let data = InfoWidgetData {
        cache_hit_info: Some(CacheHitInfo {
            reported_input_tokens: 20_000,
            prompt_tokens: Some(38_000),
            last_prompt_tokens: Some(10_000),
            read_tokens: 15_000,
            creation_tokens: 3_000,
            optimal_input_tokens: 16_667,
            optimal_read_tokens: None,
            last_reported_input_tokens: Some(10_000),
            last_read_tokens: Some(9_400),
            last_creation_tokens: Some(0),
            last_optimal_input_tokens: Some(9_895),
            miss_attributions: vec![CacheMissAttribution {
                turn_number: 20,
                call_index: 1,
                missed_tokens: 69_000,
                reason: "provider switch".to_string(),
            }],
        }),
        ..Default::default()
    };

    assert!(data.has_data_for(WidgetKind::KvCache));
    assert!(!WidgetKind::all_by_priority().contains(&WidgetKind::KvCache));
    let overview = super::render_overview_framed(&data, Rect::new(0, 0, 60, 30));
    if let Some(overview) = overview {
        assert!(!lines_text(&overview.all_lines()).contains("KV cache"));
    }
    let framed = render_kv_cache_widget(&data, Rect::new(0, 0, 40, 5));
    let text = lines_text(&framed.all_lines());

    // Body: the rates line plus one miss row. Headline and totals ride the border.
    assert_eq!(framed.lines.len(), 2);
    assert!(text.contains("KV cache"));
    assert!(text.contains("yield"));
    assert!(text.contains("90%"));
    assert!(text.contains("last "));
    assert!(text.contains("94%"));
    assert!(text.contains("session "));
    assert!(text.contains("39%"));
    assert!(text.contains("69k\n missed"), "{text}");
    assert!(text.contains("20>"));
    assert!(text.contains("69k miss"));
    assert!(text.contains("provider switch"));
}

#[test]
fn kv_cache_without_reuse_baseline_shows_observed_hit_rate() {
    let cache = CacheHitInfo {
        prompt_tokens: Some(100_000),
        read_tokens: 4_000,
        last_prompt_tokens: Some(100_000),
        last_read_tokens: Some(4_000),
        ..Default::default()
    };
    let data = InfoWidgetData {
        cache_hit_info: Some(cache.clone()),
        ..Default::default()
    };
    let framed = render_kv_cache_widget(&data, Rect::new(0, 0, 50, 5));
    let text = lines_text_concat(&framed.all_lines());
    assert!(text.contains("4% hit"), "{text}");
    assert!(!text.contains("priming"), "{text}");
    let compact = lines_text_concat(&[super::render_kv_cache_summary_line(&cache)]);
    assert!(compact.contains("hit 4%"), "{compact}");
    assert!(compact.contains("last 4%"), "{compact}");
    assert!(!compact.contains("priming"), "{compact}");
}

#[test]
fn openai_limit_reached_overrides_nonexhausted_usage_windows() {
    let usage = UsageInfo {
        provider: UsageProvider::OpenAI,
        primary_limit_label: Some("5-hour".to_string()),
        five_hour: 0.18,
        secondary_limit_label: Some("Weekly".to_string()),
        seven_day: 0.03,
        available: true,
        limit_reached: true,
        ..Default::default()
    };
    assert_usage_limit_warning(usage);
}

#[test]
fn openai_limit_reached_without_snapshot_or_windows_is_visible() {
    let usage = UsageInfo {
        provider: UsageProvider::OpenAI,
        limit_reached: true,
        ..Default::default()
    };
    assert!(!usage.available);
    assert_usage_limit_warning(usage);
}

#[test]
fn usage_limit_reached_defaults_to_false() {
    assert!(!UsageInfo::default().limit_reached);
}

fn assert_usage_limit_warning(usage: UsageInfo) {
    assert_eq!(usage.max_usage_pct(), 100);
    let data = InfoWidgetData {
        usage_info: Some(usage.clone()),
        ..Default::default()
    };
    assert!(data.has_data_for(WidgetKind::UsageLimits));
    for display_used in [false, true] {
        let data = InfoWidgetData {
            usage_display_used: display_used,
            ..data.clone()
        };
        let expanded = render_usage_widget(&data, Rect::new(0, 0, 40, 4));
        let compact = render_usage_compact(&usage, 40, display_used);
        let overview = super::render_sections(&data, Rect::new(0, 0, 40, 10), None);
        for text in [
            lines_text(&expanded.all_lines()),
            lines_text(&compact),
            lines_text(&overview),
        ] {
            assert!(text.contains("Usage limit reached"), "{text}");
            assert!(!text.contains('%'), "{text}");
            assert!(!text.contains('▰') && !text.contains('▱'), "{text}");
            assert!(!text.contains("Usage unavailable"), "{text}");
        }
    }
}

#[test]
fn cost_based_usage_widgets_show_tokens_but_price_only_in_overscroll() {
    let usage = UsageInfo {
        provider: UsageProvider::CostBased,
        total_cost: 0.01234,
        input_tokens: 12_345,
        output_tokens: 678,
        available: true,
        ..Default::default()
    };
    let data = InfoWidgetData {
        usage_info: Some(usage.clone()),
        ..Default::default()
    };

    assert!(data.has_data_for(WidgetKind::UsageLimits));

    let expanded_text = lines_text(&render_usage_widget(&data, Rect::new(0, 0, 40, 4)).all_lines());
    assert!(!expanded_text.contains('$'));
    assert!(
        crate::tui::ui::input_ui::preview_overscroll_line(&data, 100)
            .to_string()
            .contains("$0.0123")
    );
    assert!(expanded_text.contains("12.3K in + 678 out"));

    let compact_text = lines_text(&render_usage_compact(&usage, 40, false));
    assert!(!compact_text.contains('$'));
    assert!(compact_text.contains("12.3K in + 678 out"));
}

fn lines_text(lines: &[ratatui::text::Line<'_>]) -> String {
    lines
        .iter()
        .flat_map(|line| line.spans.iter())
        .map(|span| span.content.as_ref())
        .collect::<Vec<_>>()
        .join("\n")
}

fn managed_member(id: &str, status: &str, role: Option<&str>) -> SwarmMemberStatus {
    SwarmMemberStatus {
        session_id: id.to_string(),
        friendly_name: Some(id.to_string()),
        status: status.to_string(),
        detail: None,
        task_label: None,
        role: role.map(str::to_string),
        is_headless: Some(true),
        live_attachments: None,
        status_age_secs: Some(3),
        output_tail: Some("streaming some work".to_string()),
        report_back_to_session_id: Some("parent".to_string()),
        todo_progress: Some((2, 5)),
        todo_items: Vec::new(),
        runtime: crate::protocol::SwarmMemberRuntime::default(),
    }
}
#[path = "info_widget_background_tests.rs"]
mod background;
#[path = "info_widget_footer_tests.rs"]
mod footers;
#[path = "info_widget_gallery_tests.rs"]
mod gallery;
#[path = "info_widget_memory_tests.rs"]
mod memory;
#[path = "info_widget_placement_tests.rs"]
mod placement;
#[path = "info_widget_swarm_tests.rs"]
mod swarm;
