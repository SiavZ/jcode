// Purpose: Check rows for missing, partial and invalid usage and for banked resets.
// Invariants: Missing usage is never shown as a full quota.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/ui_header/account_router_tests/usage_status.rs
// ├── crates/jcode-base/src/usage.rs
// ├── crates/jcode-tui/src/tui/ui_header/account_router.rs
// └── crates/jcode-tui/src/tui/ui_header/account_router_tests.rs
use super::*;

#[test]
fn router_inventory_missing_usage_has_explicit_safe_status() {
    assert_eq!(usage_status_label(None), "limits pending");
    let mut usage = crate::usage::AccountUsageSnapshot {
        additional_windows: Vec::new(),
        label: "test".into(),
        email: None,
        exhausted: false,
        primary_label: None,
        five_hour_ratio: None,
        secondary_label: None,
        five_hour_resets_at: None,
        seven_day_resets_at: None,
        seven_day_ratio: None,
        resets_at: None,
        error: None,
    };
    assert_eq!(usage_status_label(Some(&usage)), "limits not reported");
    for (error, expected) in [
        (
            "Usage temporarily rate limited (429)",
            "usage throttled, retrying soon",
        ),
        (
            "Couldn't fetch usage (429: lookup throttled)",
            "usage throttled, retrying soon",
        ),
        (
            "Usage authentication failed (401)",
            "usage fetch needs login",
        ),
        ("secret transport diagnostic", "usage fetch failed"),
    ] {
        usage.error = Some(error.into());
        assert_eq!(usage_status_label(Some(&usage)), expected);
        assert!(remaining_bar(&usage, false).is_none());
    }
    usage.error = Some("Usage authentication failed (401)".into());
    assert_eq!(
        oauth_credential_status(false, Some(&usage)),
        CredentialStatus::Blocked
    );
}

#[test]
fn banked_expiry_colors_cover_boundaries_and_unknown() {
    let now = chrono::DateTime::parse_from_rfc3339("2026-11-06T08:00:00Z")
        .unwrap()
        .with_timezone(&chrono::Utc);
    for (hours, expected) in [
        (-1, Color::Rgb(255, 100, 100)),
        (24, Color::Rgb(255, 100, 100)),
        (25, Color::Rgb(255, 180, 80)),
        (72, Color::Rgb(255, 180, 80)),
        (73, Color::Rgb(230, 210, 100)),
        (168, Color::Rgb(230, 210, 100)),
        (169, Color::Rgb(100, 210, 130)),
    ] {
        let expiry = (now + chrono::Duration::hours(hours)).to_rfc3339();
        assert_eq!(banked_expiry_color(Some(&expiry), now), expected);
    }
    for expiry in [None, Some("invalid")] {
        assert_eq!(banked_expiry_color(expiry, now), Color::Rgb(120, 190, 255));
    }
}

#[test]
fn banked_resets_suffix_shows_count_or_next_unlock() {
    let suffix = |banked: &crate::usage::AccountBankedResets| {
        let mut row = Line::default();
        append_banked_resets(&mut row, banked);
        row.to_string()
    };
    let ready = crate::usage::AccountBankedResets {
        available: 2,
        next_available_at: None,
        expires_at: None,
    };
    assert_eq!(suffix(&ready), " · ↻ 2 resets");
    let expiring = crate::usage::AccountBankedResets {
        available: 1,
        next_available_at: None,
        expires_at: Some("2099-01-01T00:00:00Z".into()),
    };
    assert!(suffix(&expiring).starts_with(" · ↻ 1 reset · exp "));
    let spent = crate::usage::AccountBankedResets {
        available: 0,
        next_available_at: Some("2099-01-01T00:00:00Z".into()),
        expires_at: None,
    };
    assert!(suffix(&spent).starts_with(" · ↻ in "));
    let past = Some("2020-01-01T00:00:00Z".to_string());
    for (available, expected) in [(1, " · ↻ 1 reset"), (0, "")] {
        let stale = crate::usage::AccountBankedResets {
            available,
            next_available_at: past.clone(),
            expires_at: past.clone(),
        };
        assert_eq!(suffix(&stale), expected);
    }
    let none = crate::usage::AccountBankedResets {
        available: 0,
        next_available_at: None,
        expires_at: None,
    };
    assert!(suffix(&none).is_empty());
}

#[test]
fn router_inventory_weekly_only_usage_shows_reported_window() {
    let mut usage = crate::usage::AccountUsageSnapshot {
        additional_windows: Vec::new(),
        label: "weekly-only".into(),
        email: None,
        exhausted: false,
        primary_label: None,
        five_hour_ratio: None,
        secondary_label: Some("7-day window".into()),
        five_hour_resets_at: None,
        seven_day_resets_at: None,
        seven_day_ratio: Some(0.0),
        resets_at: None,
        error: None,
    };
    let bar = remaining_bar(&usage, false).unwrap();
    assert_eq!(bar.spans[0].content, "7d ");
    assert!(text(vec![bar]).contains("100% left"));
    usage.seven_day_ratio = Some(0.996);
    assert!(text(vec![remaining_bar(&usage, false).unwrap()]).contains(" 1% left"));
    usage.seven_day_ratio = Some(1.0);
    assert!(text(vec![remaining_bar(&usage, false).unwrap()]).contains("0% left"));
    usage.resets_at = Some(reset_after(TimeDelta::minutes(135)));
    assert!(
        text(vec![remaining_bar(&usage, false).unwrap()]).contains("0% left · resets in 2h 15m")
    );
    usage.five_hour_ratio = Some(0.5);
    assert!(!text(vec![remaining_bar(&usage, false).unwrap()]).contains("2h 15m"));
    usage.five_hour_ratio = None;
    for ratio in [None, Some(f32::NAN), Some(-0.1), Some(1.1)] {
        usage.seven_day_ratio = ratio;
        assert!(remaining_bar(&usage, false).is_none());
    }
    usage.seven_day_ratio = Some(0.0);
    usage.error = Some("Usage unavailable".into());
    let stale = text(vec![remaining_bar(&usage, false).unwrap()]);
    assert!(stale.contains("100% left"));
    assert!(stale.contains("7d stale"));
    assert!(stale.contains("usage fetch failed"));
}

#[test]
fn router_inventory_remaining_bar_rejects_unknown_and_invalid_usage() {
    let mut usage = crate::usage::AccountUsageSnapshot {
        additional_windows: Vec::new(),
        label: "one".into(),
        email: None,
        exhausted: false,
        primary_label: Some("5h".into()),
        five_hour_ratio: Some(0.48),
        secondary_label: None,
        five_hour_resets_at: None,
        seven_day_resets_at: None,
        seven_day_ratio: None,
        resets_at: None,
        error: None,
    };
    let bar = remaining_bar(&usage, false).unwrap();
    assert!(text(vec![bar.clone()]).contains("52% left"));
    assert!(text(vec![bar.clone()]).contains('▰'));
    assert!(text(vec![bar.clone()]).contains('▱'));
    assert!(!text(vec![bar.clone()]).contains('['));
    assert_eq!(bar.spans[0].content, "5h ");
    let shared = crate::tui::info_widget::render_usage_limit_bar("5h", 48, 52, None, 22, false);
    assert_eq!(bar.spans[1..], shared.spans[1..]);
    assert!(text(vec![remaining_bar(&usage, true).unwrap()]).contains("48% used"));
    for ratio in [None, Some(f32::NAN), Some(-0.1), Some(1.1)] {
        usage.five_hour_ratio = ratio;
        assert!(remaining_bar(&usage, false).is_none());
    }
    usage.five_hour_ratio = Some(0.0);
    usage.error = Some("HTTP 429".into());
    let stale = text(vec![remaining_bar(&usage, false).unwrap()]);
    assert!(stale.contains("100% left"));
    assert!(stale.contains("5h stale"));
    assert!(stale.contains("usage throttled, retrying soon"));
    usage.error = Some("HTTP 429 (retry at 2099-01-01T00:00:00Z)".into());
    let stale = text(vec![remaining_bar(&usage, false).unwrap()]);
    assert!(stale.contains("usage throttled, retry in "), "{stale}");
    usage.error = Some("HTTP 429".into());
    assert_eq!(
        oauth_credential_status(false, Some(&usage)),
        CredentialStatus::Unknown
    );
}
