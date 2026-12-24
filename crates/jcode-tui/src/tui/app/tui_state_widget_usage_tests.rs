// Purpose: Check CLI quota display against the selected instance and remote usage replacements.
// Invariants: Reject stale and invalid reports, retain exhausted model limits and clear disconnected account data.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/tui_state_widget_usage_tests.rs
// ├── crates/jcode-protocol/src/wire.rs
// ├── crates/jcode-protocol/src/wire/events.rs
// ├── crates/jcode-provider-core/src/cli_usage.rs
// ├── crates/jcode-tui/src/tui/app/tests/support_failover/part_01.rs
// ├── crates/jcode-tui/src/tui/app/tui_state.rs
// ├── crates/jcode-tui/src/tui/app/tui_state_widget_usage.rs
// ├── crates/jcode-tui/src/tui/app/usage_remote_recovery.rs
// ├── crates/jcode-tui/src/tui/app/window_account.rs
// ├── crates/jcode-tui/src/tui/info_widget_dock.rs
// ├── crates/jcode-tui/src/tui/render_state.rs
// └── external: chrono [test]
use super::*;
use jcode_provider_core::cli_usage::{CliAccountUsage, CliUsageWindow};

fn report(instance: &str, percent: f64, now: chrono::DateTime<chrono::Utc>) -> CliAccountUsage {
    CliAccountUsage {
        instance_id: instance.into(),
        provider: "anthropic".into(),
        label: "Same display name".into(),
        checked_at: now.to_rfc3339(),
        exhausted: false,
        windows: vec![CliUsageWindow {
            id: "five_hour".into(),
            kind: "session".into(),
            label: "5h".into(),
            used_percent: percent,
            resets_at: Some((now + chrono::Duration::hours(1)).to_rfc3339()),
            window_duration_mins: Some(300),
        }],
    }
}

#[test]
fn cli_usage_tracks_selected_instance_and_rejects_stale_invalid_or_legacy_reports() {
    let now = chrono::Utc::now();
    let mut reports = vec![report("personal", 10.0, now), report("work", 85.0, now)];
    let personal = cli_widget_usage(Some("personal"), &reports, now, None);
    let work = cli_widget_usage(Some("work"), &reports, now, None);
    assert_eq!(personal.five_hour, 0.1);
    assert_eq!(work.five_hour, 0.85);
    assert!(work.available);
    for instance in [None, Some("missing"), Some("")] {
        assert!(!cli_widget_usage(instance, &reports, now, None).available);
    }
    assert!(
        !cli_widget_usage(
            Some("work"),
            &reports,
            now + chrono::Duration::minutes(6),
            None
        )
        .available
    );
    reports[1].windows[0].used_percent = f64::NAN;
    assert!(!cli_widget_usage(Some("work"), &reports, now, None).available);
    reports[1].windows[0].used_percent = 85.0;
    reports[1].windows[0].resets_at = Some((now - chrono::Duration::seconds(1)).to_rfc3339());
    assert!(!cli_widget_usage(Some("work"), &reports, now, None).available);
    reports[1].instance_id.clear();
    assert!(!cli_widget_usage(Some("work"), &reports, now, None).available);
}

#[test]
fn cli_model_specific_quota_rejection_retains_its_reported_limit() {
    let now = chrono::Utc::now();
    let mut usage = report("work", 100.0, now);
    usage.exhausted = true;
    usage.windows[0].kind = "other".into();
    usage.windows[0].label = "Opus 7d".into();
    let info = cli_widget_usage(Some("work"), &[usage], now, None);
    assert!(info.available);
    assert!(info.limit_reached);
    assert_eq!(info.primary_limit_label.as_deref(), Some("Opus 7d"));
    assert_eq!(info.five_hour, 1.0);
}

#[test]
fn remote_cli_usage_payload_replaces_previous_accounts_and_drives_the_panel() {
    use crate::protocol::{ServerEvent, SessionAccountInfo};
    use crate::tui::TuiState;
    let mut app = crate::tui::app::tests::create_test_app();
    app.is_remote = true;
    app.remote_provider_name = Some("Claude Code".into());
    app.remote_provider_model = Some("claude-sonnet-4-6".into());
    app.window_accounts = vec![SessionAccountInfo {
        provider: "claude-code".into(),
        label: Some("work".into()),
        pinned: true,
        is_default: false,
        home: None,
    }];
    let event = |reports| ServerEvent::AccountUsage {
        id: 1,
        anthropic: Vec::new(),
        openai: Vec::new(),
        recoveries: Vec::new(),
        cli_accounts: reports,
    };
    app.apply_remote_account_usage(event(vec![report("work", 85.0, chrono::Utc::now())]));
    let data = app.info_widget_data();
    assert_eq!(data.usage_info.as_ref().unwrap().five_hour, 0.85);
    let text = crate::tui::info_widget::dock_text_lines(&data, 46).join("\n");
    assert!(text.contains("claude code"), "{text}");
    assert!(text.contains("Account work"), "{text}");
    assert!(text.contains("15% left"), "{text}");
    app.apply_remote_account_usage(event(Vec::new()));
    let data = app.info_widget_data();
    assert!(!data.usage_info.as_ref().unwrap().available);
    let text = crate::tui::info_widget::dock_text_lines(&data, 46).join("\n");
    assert!(text.contains("Usage unavailable"), "{text}");
    assert!(!text.contains("15% left"), "{text}");
    app.usage_reset.remote_cli_accounts = vec![report("work", 85.0, chrono::Utc::now())];
    app.reset_account_requests_for_new_connection();
    assert!(app.usage_reset.remote_cli_accounts.is_empty());
}
