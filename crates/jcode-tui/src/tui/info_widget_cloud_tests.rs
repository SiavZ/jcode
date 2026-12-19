// Purpose: Exercise absent, loading, retained and ready probes with resource, transfer and repository facts.
// Invariants: Keep probe timing in the footer and test invalid metrics, control characters, narrow paths and measured dual repository heights.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/info_widget_cloud_tests.rs
// ├── crates/jcode-tui/src/tui/cloud_git.rs
// ├── crates/jcode-tui/src/tui/cloud_status.rs
// ├── crates/jcode-tui/src/tui/info_widget_cloud.rs
// ├── crates/jcode-tui/src/tui/info_widget_content.rs
// ├── crates/jcode-tui/src/tui/info_widget_data.rs
// ├── crates/jcode-tui/src/tui/info_widget_frame.rs
// ├── crates/jcode-tui/src/tui/info_widget_git.rs
// ├── crates/jcode-tui/src/tui/info_widget_layout.rs
// ├── crates/jcode-tui/src/tui/info_widget_layout_geometry.rs
// ├── crates/jcode-tui/src/tui/info_widget_overview.rs
// ├── crates/jcode-tui/src/tui/info_widget_selection.rs
// ├── crates/jcode-tui/src/tui/info_widget_snapshots.rs
// ├── external: ratatui [test]
// └── external: std [test]
use super::super::{
    cloud_status::CloudMachineStats,
    info_widget::{WidgetKind, calculate_widget_height},
    info_widget_overview::compute_page_layout,
};
use super::*;

fn fixture() -> InfoWidgetData {
    InfoWidgetData {
        cloud_info: Some(CloudStatusInfo {
            host: "雲-vm".into(),
            remote_dir: "/home/雲/project".into(),
            local_dir: Some("/home/local/project".into()),
            local_is_source: true,
            started_at: SystemTime::now(),
            last_success: Some(SystemTime::now()),
            probe_duration_ms: Some(120),
            state: CloudProbeState::Ready,
            machine: Some(CloudMachineStats {
                hostname: Some("雲-vm".into()),
                cpu_percent: Some(25.0),
                cpu_count: Some(4),
                memory_total_bytes: Some(100),
                memory_available_bytes: Some(60),
                disk_total_bytes: Some(200),
                disk_available_bytes: Some(100),
                uptime_secs: Some(3600),
            }),
            last_transfer_at: Some("2026-10-20T07:00:00Z".into()),
            directories: None,
            directories_stale: false,
        }),
        ..Default::default()
    }
}

fn text(data: &InfoWidgetData) -> String {
    render_cloud_widget(data, Rect::new(0, 0, 100, 20))
        .all_lines()
        .iter()
        .map(ToString::to_string)
        .collect::<Vec<_>>()
        .join("\n")
}

#[test]
fn cloud_local_absent() {
    let data = InfoWidgetData::default();
    assert!(!data.has_data_for(WidgetKind::CloudVm));
    assert!(render_cloud_widget(&data, Rect::default()).is_empty());
    assert!(render_cloud_summary(&data, 60).is_empty());
}

#[test]
fn cloud_probe_timing_is_only_in_footer() {
    let mut data = fixture();
    let card = render_cloud_widget(&data, Rect::new(0, 0, 40, 20));
    assert_eq!(card.footer.unwrap().to_string(), "probe 120ms");
    assert!(
        card.lines
            .iter()
            .all(|line| !line.to_string().contains("probe"))
    );
    data.cloud_info.as_mut().unwrap().probe_duration_ms = None;
    assert_eq!(
        render_cloud_widget(&data, Rect::new(0, 0, 40, 20))
            .footer
            .unwrap()
            .to_string(),
        "probe n/a"
    );
}

#[test]
fn cloud_populated_and_used_convention() {
    let mut data = fixture();
    let output = text(&data);
    for expected in [
        "Cloud VM",
        "Machine",
        "CPU",
        "RAM",
        "Disk",
        "75% left",
        "Connection: Ready",
        "probe 120ms",
        "Uptime 1h",
        "attached",
        "Sleep: policy unavailable",
        "/home/雲/project",
        "Local (source)",
        "Transferred: 2026",
    ] {
        assert!(output.contains(expected), "missing {expected}: {output}");
    }
    data.usage_display_used = true;
    assert!(text(&data).contains("25% used"));
}

#[test]
fn cloud_loading_error_and_connection_override() {
    let mut data = fixture();
    data.cloud_info.as_mut().unwrap().state = CloudProbeState::Unavailable;
    assert!(text(&data).contains("stale"));
    assert!(text(&data).contains("75% left"));
    data.cloud_connection = Some("Reconnecting".into());
    data.cloud_info.as_mut().unwrap().state = CloudProbeState::Ready;
    assert!(text(&data).contains("Connection: Reconnecting"));
    assert!(text(&data).contains("stale"));
    data.cloud_connection = None;
    let info = data.cloud_info.as_mut().unwrap();
    info.state = CloudProbeState::Loading;
    info.machine = None;
    info.last_success = None;
    info.probe_duration_ms = None;
    let output = text(&data);
    assert!(output.contains("CPU: unavailable"));
    assert!(output.contains("Connection: Loading"));
    assert!(output.contains("Updated never"));
    assert!(!output.contains("0%"));
}

#[test]
fn cloud_controls_invalid_metrics_and_path_tail() {
    let mut data = fixture();
    let info = data.cloud_info.as_mut().unwrap();
    info.remote_dir = "/very/long/雲/directory/project-tail".into();
    info.local_dir = Some("/tmp/line\nbreak\t\u{1b}[31m".into());
    info.last_transfer_at = Some("today\r\nforged".into());
    let machine = info.machine.as_mut().unwrap();
    machine.memory_available_bytes = Some(200);
    machine.cpu_percent = Some(f64::NAN);
    let rendered = render_cloud_widget(&data, Rect::new(0, 0, 30, 20));
    for line in &rendered.lines {
        assert!(!line.to_string().chars().any(char::is_control));
        assert!(line.width() <= 30);
    }
    let output = text(&data);
    assert!(output.contains("CPU: unavailable"));
    assert!(output.contains("RAM: unavailable"));
    assert!(output.contains("RAM unknown/"));
    assert!(
        rendered
            .lines
            .iter()
            .any(|l| l.to_string().ends_with("project-tail"))
    );
    assert_eq!(used_ratio(Some(100), Some(101)), None);
    assert_eq!(used_ratio(Some(0), Some(0)), None);
}

#[test]
fn cloud_layout_preserves_dual_git_and_full_card() {
    use super::super::info_widget::{DualGitInfo, GitInfo, Margins, RepoState};
    use super::super::info_widget_layout::calculate_placements_anchored;
    let mut data = fixture();
    data.dual_git_info = Some(DualGitInfo {
        local_is_source: true,
        local: RepoState::Ready(GitInfo::default()),
        cloud: RepoState::Ready(GitInfo::default()),
    });
    let margins = Margins {
        left_widths: vec![40; 55],
        right_widths: vec![40; 55],
        centered: true,
        ..Default::default()
    };
    let result =
        calculate_placements_anchored(Rect::new(0, 0, 180, 55), &margins, &data, true, &[]);
    assert!(
        result
            .visible
            .iter()
            .any(|p| p.kind == WidgetKind::Overview || p.kind == WidgetKind::GitStatus)
    );
    let cloud = result
        .visible
        .iter()
        .find(|p| p.kind == WidgetKind::CloudVm)
        .expect("cloud card fits beside dual Git");
    assert_eq!(cloud.rect.height, 16);
    assert_eq!(
        compute_page_layout(&data, 40, 55).max_page_height,
        super::super::info_widget::changes_section_height(&data) + 1
    );
}

#[test]
fn cloud_capacity_fits_default_width() {
    let mut data = fixture();
    let m = data.cloud_info.as_mut().unwrap().machine.as_mut().unwrap();
    let gib = 1_073_741_824;
    m.memory_total_bytes = Some(62 * gib);
    m.memory_available_bytes = Some(42 * gib);
    m.disk_available_bytes = Some(290 * gib);
    let card = render_cloud_widget(&data, Rect::new(0, 0, 38, 20));
    assert_eq!(
        card.lines[4].to_string(),
        "RAM 20/62 GiB · disk 290 GiB free"
    );
}

#[test]
fn cloud_widths_and_layout_match() {
    let data = fixture();
    for width in 0..=60 {
        let framed = render_cloud_widget(&data, Rect::new(0, 0, width, 20));
        assert_eq!(framed.lines.len(), 14);
        assert!(
            framed
                .lines
                .iter()
                .all(|line| line.width() <= usize::from(width)),
            "width {width}"
        );
        assert_eq!(
            calculate_widget_height(WidgetKind::CloudVm, &data, width + 2, 30),
            16
        );
        let summary = render_cloud_summary(&data, width);
        assert!(
            summary
                .iter()
                .all(|line| line.width() <= usize::from(width))
        );
        assert_eq!(
            compute_page_layout(&data, width.into(), 1).max_page_height,
            1
        );
    }
    assert!(WidgetKind::GitStatus.priority() < WidgetKind::CloudVm.priority());
}
