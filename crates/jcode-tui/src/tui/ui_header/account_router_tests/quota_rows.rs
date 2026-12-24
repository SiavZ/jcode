// Purpose: Check quota bars, reset times and email masking at several widths.
// Invariants: No row is wider than the terminal.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/ui_header/account_router_tests/quota_rows.rs
// ├── crates/jcode-base/src/protocol.rs
// ├── crates/jcode-base/src/provider/antigravity.rs
// ├── crates/jcode-base/src/usage.rs
// ├── crates/jcode-tui/src/tui/ui_header.rs
// ├── crates/jcode-tui/src/tui/ui_header/account_router.rs
// ├── crates/jcode-tui/src/tui/ui_header/account_router_inventory.rs
// ├── crates/jcode-tui/src/tui/ui_header/account_router_inventory/loading.rs
// ├── crates/jcode-tui/src/tui/ui_header/account_router_inventory/quota.rs
// ├── crates/jcode-tui/src/tui/ui_header/account_router_tests.rs
// └── crates/jcode-tui/src/tui/ui_header/provider_label.rs
use super::*;

#[test]
fn remote_rows_mask_email_and_show_quota() {
    let account = crate::usage::AccountUsageSnapshot {
        additional_windows: Vec::new(),
        label: "work".into(),
        email: Some("jeremy@example.com".into()),
        exhausted: false,
        primary_label: Some("5-hour".into()),
        five_hour_ratio: Some(0.15),
        secondary_label: None,
        five_hour_resets_at: Some(reset_after(TimeDelta::minutes(15))),
        seven_day_resets_at: None,
        seven_day_ratio: None,
        resets_at: None,
        error: None,
    };
    let out = text(remote_inventory_lines(
        &[],
        &[account],
        "openai",
        Some("work"),
        None,
        119,
    ));
    assert!(out.contains("openai"), "{out}");
    assert!(out.contains("j***y@example.com"), "{out}");
    assert!(!out.contains("jeremy@"), "{out}");
    assert!(out.contains("85%"), "{out}");
    assert!(out.contains("↻ 15m"), "{out}");
}

#[test]
fn quota_reset_countdowns_only_show_time_remaining() {
    for (offset, expected) in [
        (TimeDelta::zero(), "1m"),
        (TimeDelta::minutes(45), "45m"),
        (TimeDelta::minutes(135), "2h 15m"),
        (TimeDelta::hours(51), "2d 3h"),
    ] {
        assert_eq!(
            inventory::reset_countdown(&reset_after(offset)).as_deref(),
            Some(expected)
        );
    }
    let now = Utc::now();
    for invalid in [
        (now - TimeDelta::days(1)).to_rfc3339(),
        now.to_rfc3339(),
        "not a date".into(),
    ] {
        assert_eq!(inventory::reset_countdown(&invalid), None);
    }
}

#[test]
fn exhausted_window_keeps_its_own_reset_before_other_times_and_banked_expiry() {
    let session = reset_after(TimeDelta::minutes(135));
    let usage = crate::usage::AccountUsageSnapshot {
        label: "work".into(),
        email: None,
        exhausted: true,
        primary_label: None,
        five_hour_ratio: Some(0.35),
        five_hour_resets_at: Some(session.clone()),
        secondary_label: None,
        seven_day_ratio: Some(1.0),
        seven_day_resets_at: Some(reset_after(TimeDelta::days(3) + TimeDelta::hours(5))),
        resets_at: Some(session),
        additional_windows: vec![crate::protocol::AccountUsageWindow {
            label: "Spark".into(),
            usage_ratio: 0.25,
            resets_at: Some(reset_after(TimeDelta::days(4) + TimeDelta::hours(8))),
        }],
        error: None,
    };
    let mut identity = detail(
        CredentialStatus::Blocked,
        "openai    界***界@example.test".into(),
        true,
    );
    append_banked_resets(
        &mut identity,
        &crate::usage::AccountBankedResets {
            available: 1,
            next_available_at: None,
            expires_at: Some(reset_after(TimeDelta::days(8))),
        },
    );
    for display_used in [false, true] {
        let reset = "resets in 3d 5h";
        let mut two_windows = remaining_bars(&usage, display_used);
        two_windows.pop();
        let typical = inline_account_row(identity.clone(), two_windows, 99);
        assert!(typical.width() <= 99);
        let out = typical.to_string();
        assert!(out.contains(reset) && out.contains("↻ 1 reset"), "{out}");
        assert!(out.contains("界***界@example.test"), "{out}");
        for width in 0u16..=180 {
            let budget = usize::from(width.saturating_sub(1));
            let row = inline_account_row(
                identity.clone(),
                remaining_bars(&usage, display_used),
                budget,
            );
            let fitted = fit_header_lines(vec![row], width);
            assert_eq!(fitted.len(), 1);
            assert!(fitted[0].width() <= budget);
            let out = text(fitted);
            if width >= 80 {
                let weekly_part = out
                    .split_once("7d ")
                    .unwrap()
                    .1
                    .split_once("Spark ")
                    .unwrap()
                    .0;
                assert!(weekly_part.contains(reset), "{width}: {out}");
                assert!(
                    weekly_part.contains(if display_used { "100%" } else { "0%" }),
                    "{out}"
                );
            }
            if width == 180 {
                assert!(out.contains("↻ 2h 15m"), "{out}");
                assert!(out.contains("↻ 4d 8h"), "{out}");
                assert!(out.contains("↻ 1 reset · exp "), "{out}");
            }
        }
    }
}

#[test]
fn inline_account_rows_prioritize_all_limits_at_80_cells() {
    let usage = crate::usage::AccountUsageSnapshot {
        label: "work".into(),
        email: Some("界界界@example.com".into()),
        exhausted: false,
        primary_label: Some("5-hour".into()),
        five_hour_ratio: Some(0.15),
        secondary_label: Some("7-day".into()),
        five_hour_resets_at: None,
        seven_day_resets_at: None,
        seven_day_ratio: Some(0.42),
        additional_windows: vec![crate::protocol::AccountUsageWindow {
            label: "Fable 7d".into(),
            usage_ratio: 0.73,
            resets_at: None,
        }],
        resets_at: None,
        error: None,
    };
    for display_used in [false, true] {
        let mut identity = detail(
            CredentialStatus::Available,
            "anthropic 界***界@example.com".into(),
            true,
        );
        identity
            .spans
            .push(Span::raw(" · ↻ 2 resets · exp tomorrow"));
        let render = |budget| {
            inline_account_row(
                identity.clone(),
                remaining_bars(&usage, display_used),
                budget,
            )
        };
        for budget in [79, 119, 239] {
            let fitted = render(budget);
            assert!(fitted.width() <= budget);
            let rendered = text(vec![fitted]);
            for label in ["5h", "7d", "Fable 7d"] {
                assert!(rendered.contains(label), "{rendered}");
            }
            for percent in if display_used {
                ["15%", "42%", "73%"]
            } else {
                ["85%", "58%", "27%"]
            } {
                assert!(rendered.contains(percent), "{rendered}");
            }
        }
        let narrow = render(39);
        assert!(narrow.width() <= 39);
        assert!(text(vec![narrow]).contains('…'));
        assert!(text(vec![render(239)]).contains("2 resets"));
    }
}

#[test]
fn account_headers_render_all_usage_windows_and_fit_unicode_widths() {
    let mut usage = crate::usage::AccountUsageSnapshot {
        label: "work".into(),
        email: Some("界界@example.com".into()),
        exhausted: false,
        primary_label: Some("session".into()),
        five_hour_ratio: Some(0.15),
        secondary_label: Some("7-day".into()),
        five_hour_resets_at: None,
        seven_day_resets_at: None,
        seven_day_ratio: Some(0.42),
        additional_windows: vec![
            crate::protocol::AccountUsageWindow {
                label: "Fable 7d".into(),
                usage_ratio: 0.73,
                resets_at: None,
            },
            crate::protocol::AccountUsageWindow {
                label: "Spark 界".into(),
                usage_ratio: 0.91,
                resets_at: None,
            },
            crate::protocol::AccountUsageWindow {
                label: "future model / month".into(),
                usage_ratio: 0.32,
                resets_at: None,
            },
        ],
        resets_at: None,
        error: None,
    };
    for display_used in [false, true] {
        let rendered = text(vec![remaining_bar(&usage, display_used).unwrap()]);
        for label in [
            "session",
            "7d",
            "Fable 7d",
            "Spark 界",
            "future model / month",
        ] {
            assert!(rendered.contains(label), "{rendered}");
        }
        for percent in if display_used {
            [15, 42, 73, 91, 32]
        } else {
            [85, 58, 27, 9, 68]
        } {
            assert!(rendered.contains(&format!("{percent}%")), "{rendered}");
        }
    }
    for (anthropic, openai, provider) in [
        (vec![], vec![usage.clone()], "openai"),
        (vec![usage.clone()], vec![], "anthropic"),
    ] {
        for width in [0u16, 1, 2, 8, 24, 40, 80, 120, 240] {
            let rows = remote_inventory_lines(
                &anthropic,
                &openai,
                provider,
                Some("work"),
                None,
                usize::from(width.saturating_sub(1)),
            );
            let fitted = fit_header_lines(rows, width);
            assert_eq!(
                fitted.len(),
                1,
                "identity and all quotas share one logical row"
            );
            for result in &fitted {
                assert!(result.width() <= usize::from(width.saturating_sub(1)));
            }
            if width >= 120 {
                let rendered = text(fitted);
                for label in [
                    "session",
                    "7d",
                    "Fable 7d",
                    "Spark 界",
                    "future model / month",
                ] {
                    assert!(rendered.contains(label), "width={width}: {rendered}");
                }
            }
        }
    }
    // One malformed window must not hide the valid windows that follow it.
    usage.five_hour_ratio = Some(f32::NAN);
    usage.seven_day_ratio = None;
    let rendered = text(vec![remaining_bar(&usage, false).unwrap()]);
    assert!(!rendered.contains("session"));
    assert!(rendered.contains("Fable 7d"));
    assert!(rendered.contains("future model / month"));
}

#[test]
fn monthly_key_cap_is_only_on_the_local_openai_key_row() {
    let mut inventory = snapshot_fixture();
    inventory
        .pool
        .members
        .extend(["openai-api".into(), "anthropic-api".into()]);
    let render = |inventory: &Inventory| {
        inventory_lines(
            &auth(),
            ActiveCredentialOverrides::default(),
            inventory,
            "openai",
            None,
            Some("openai-api"),
            119,
        )
    };
    let before = render(&inventory);
    assert!(!text(before.clone()).contains("monthly cap"));
    inventory.openai_remaining_usd = Some(12.3456);
    let after = render(&inventory);
    assert_eq!(before.len(), after.len());
    for (old, new) in before.iter().zip(&after) {
        let line = text(vec![new.clone()]);
        if line.contains("openai") && line.contains("API key") {
            assert!(line.starts_with("> "), "{line}");
            assert!(line.ends_with("monthly cap: ~$12.35 left"), "{line}");
        } else {
            assert_eq!(new, old);
        }
    }
    assert_eq!(text(after.clone()).matches("monthly cap").count(), 1);
    for width in [0, 1, 20, 40, 60, 80, 120] {
        let fitted = fit_header_lines(after.clone(), width);
        assert_eq!(fitted.len(), after.len());
        assert!(
            fitted
                .iter()
                .all(|row| row.width() <= usize::from(width.saturating_sub(1)))
        );
    }
    inventory.openai_remaining_usd = Some(0.0);
    assert!(text(render(&inventory)).contains("monthly cap: ~$0.00 left"));
    let remote = remote_inventory_lines(&[], &[], "openai", None, Some("openai-api"), 119);
    assert!(!text(remote).contains("monthly cap"));
}

#[test]
fn antigravity_quota_groups_models_into_shared_pools() {
    let model = |id: &str, remaining: Option<u16>, reset: &str| {
        crate::provider::antigravity::CatalogModel {
            id: id.into(),
            display_name: None,
            reset_time: Some(reset.into()),
            tag_title: None,
            model_provider: None,
            max_tokens: None,
            max_output_tokens: None,
            recommended: false,
            available: true,
            remaining_fraction_milli: remaining,
        }
    };
    let pools = inventory::antigravity_quota_pools(&[
        model("claude-opus-5-5-high", Some(1000), "b"),
        model("gemini-4-neon-high", Some(984), "a"),
        model("gemini-3.8-flash-low", Some(984), "a"),
        model("gemini-4-argon-low", Some(500), "c"),
        model("tab_flash_lite_preview", Some(1000), "a"),
        model("gemini-4-carbon-disabled", None, "a"),
    ]);
    let labels: Vec<_> = pools.iter().map(|(l, u, _)| (l.as_str(), *u)).collect();
    assert_eq!(labels, [("Gemini", 16), ("Argon", 500), ("Claude", 0)]);
}
