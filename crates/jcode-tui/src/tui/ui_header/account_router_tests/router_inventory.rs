// Purpose: Check the order, exclusion, expiry and privacy of account rows.
// Invariants: Status changes never change the account order.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/ui_header/account_router_tests/router_inventory.rs
// ├── crates/jcode-base/src/auth/account_pool.rs
// ├── crates/jcode-base/src/auth/active_method.rs
// ├── crates/jcode-base/src/auth/status_types.rs
// ├── crates/jcode-base/src/usage.rs
// ├── crates/jcode-tui-style/src/color.rs
// ├── crates/jcode-tui/src/tui/ui_header.rs
// ├── crates/jcode-tui/src/tui/ui_header/account_router.rs
// ├── crates/jcode-tui/src/tui/ui_header/account_router_inventory.rs
// ├── crates/jcode-tui/src/tui/ui_header/account_router_tests.rs
// └── crates/jcode-tui/src/tui/ui_header/provider_label.rs
use super::*;

#[test]
fn router_inventory_follows_pool_order_within_priority_without_promoting_active() {
    let inventory = Inventory {
        logins: vec![
            login("claude", "a", "alice@example.com"),
            login("openai", "a", "anna@example.com"),
            login("openai", "b", "bob@example.com"),
        ],
        pool: AccountPool {
            members: vec![
                "openai:b".into(),
                "claude:a".into(),
                "openai-api".into(),
                "openai:a".into(),
            ],
            excluded: vec![],
            priorities: [("openai-api".into(), 1)].into_iter().collect(),
        },
        ..Default::default()
    };
    let lines = inventory_lines(
        &auth(),
        ActiveCredentialOverrides {
            openai: Some(ActiveCredential::OAuth),
            anthropic: Some(ActiveCredential::OAuth),
        },
        &inventory,
        "openai",
        Some("a"),
        None,
        119,
    );
    let rendered = text(lines.clone());
    assert_eq!(lines.len(), 4, "{rendered}");
    assert!(text(vec![lines[0].clone()]).contains("b***b@example.com"));
    assert!(text(vec![lines[1].clone()]).contains("a***e@example.com"));
    assert!(text(vec![lines[2].clone()]).contains("API key"));
    assert!(text(vec![lines[3].clone()]).contains("a***a@example.com"));
    assert_eq!(lines[3].spans[1].content, "○");
    assert_eq!(lines[0].spans[1].content, "○");
    assert_eq!(rendered.matches('●').count(), 1);
    assert_eq!(lines[3].spans[0].content, "> ");
    assert_eq!(rendered.matches('>').count(), 1);
    for (index, line) in lines.iter().enumerate() {
        let state = if index == 2 {
            AuthState::Available
        } else {
            AuthState::NotConfigured
        };
        assert_eq!(line.spans[1].style.fg, Some(auth_dot_color(state)));
    }
    for word in [
        "active",
        "standby",
        "fallback",
        "manual",
        "alice@example.com",
        "bob@example.com",
        "anthropic-api",
    ] {
        assert!(!rendered.contains(word), "{rendered}");
    }
}

#[test]
fn router_inventory_hides_excluded_and_manual_credentials_even_if_active() {
    let inventory = Inventory {
        logins: vec![
            login("openai", "excluded", "secret@example.com"),
            login("claude", "a", "alice@example.com"),
        ],
        pool: AccountPool {
            members: vec!["openrouter".into()],
            excluded: vec!["openai:excluded".into()],
            ..Default::default()
        },
        ..Default::default()
    };
    let rendered = text(inventory_lines(
        &auth(),
        ActiveCredentialOverrides {
            openai: Some(ActiveCredential::ApiKey),
            anthropic: None,
        },
        &inventory,
        "openai",
        Some("excluded"),
        None,
        119,
    ));
    assert!(rendered.contains("openrouter"));
    assert!(rendered.contains("API key"));
    assert!(rendered.contains("a***e@example.com"));
    assert!(!rendered.contains("openai"));
    assert!(!rendered.contains("s***t@example.com"));
    assert_eq!(rendered.matches("API key").count(), 1);
}

#[test]
fn router_inventory_default_subscriptions_and_expiry_are_account_scoped() {
    let mut status = auth();
    status.openai_oauth_state = AuthState::Expired;
    let inventory = Inventory {
        logins: vec![
            login("openai", "old", "old@example.com"),
            login("openai", "bound", "new@example.com"),
        ],
        expired: vec![("openai", "old".into())],
        ..Default::default()
    };
    let lines = inventory_lines(
        &status,
        ActiveCredentialOverrides {
            openai: Some(ActiveCredential::OAuth),
            anthropic: None,
        },
        &inventory,
        "openai",
        Some("bound"),
        None,
        119,
    );
    assert_eq!(lines.len(), 2);
    assert_eq!(lines[0].spans[1].content, "◐");
    assert_eq!(
        lines[0].spans[1].style.fg,
        Some(auth_dot_color(AuthState::Expired))
    );
    assert_eq!(lines[0].spans[0].content, "  ");
    assert_eq!(lines[1].spans[0].content, "> ");
    assert_eq!(lines[1].spans[1].content, "○");
    assert_eq!(
        lines[1].spans[1].style.fg,
        Some(auth_dot_color(AuthState::NotConfigured))
    );
    assert!(!text(lines).contains("API key"));
}

#[test]
fn router_inventory_selection_is_independent_of_status() {
    for state in [
        AuthState::Available,
        AuthState::Expired,
        AuthState::NotConfigured,
    ] {
        for selected in [false, true] {
            let row = detail(state, "credential".into(), selected);
            assert_eq!(row.spans[0].content, if selected { "> " } else { "  " });
            assert_eq!(row.spans[1].content, auth_dot_char(state));
            assert_eq!(row.spans[1].style.fg, Some(auth_dot_color(state)));
            assert_eq!(row.width(), 14);
        }
    }
}

#[test]
fn router_priorities_only_dim_original_identity_colors_and_fit_narrow_headers() {
    let usage = crate::usage::AccountUsageSnapshot {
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
    for selected in [false, true] {
        let mut row = detail(
            AuthState::Available,
            "openai 界界@example.com".into(),
            selected,
        );
        row.spans
            .extend(remaining_bar(&usage, false).unwrap().spans);
        let high = priority_row(row.clone(), 20, &[20, 30, 90]);
        let low = priority_row(row.clone(), 90, &[20, 30, 90]);
        assert_eq!(low.spans[2].content, row.spans[2].content);
        assert_eq!(high.spans[2].style.fg, row.spans[2].style.fg);
        assert_eq!(low.spans[..2], row.spans[..2]);
        assert_eq!(low.spans[3..], row.spans[3..]);
        assert_ne!(high.spans[2].style.fg, low.spans[2].style.fg);
        assert_eq!(
            high.spans[2].style.fg,
            priority_row(row.clone(), 0, &[0, 1, 2]).spans[2].style.fg
        );
        assert_eq!(
            high.spans[2].style.fg,
            priority_row(row.clone(), 90, &[90]).spans[2].style.fg
        );
        for width in [0, 1, 4, 12, 24, 40, 80] {
            let fitted = fit_header_lines(vec![low.clone()], width);
            assert!(fitted[0].width() <= usize::from(width.saturating_sub(1)));
        }
    }
}

#[test]
fn router_inventory_usability_requires_account_scoped_evidence() {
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
    assert_eq!(
        oauth_credential_status(false, None),
        CredentialStatus::Unknown
    );
    assert_eq!(
        oauth_credential_status(true, None),
        CredentialStatus::Attention
    );
    assert_eq!(
        oauth_credential_status(false, Some(&usage)),
        CredentialStatus::Available
    );
    usage.exhausted = true;
    assert_eq!(
        oauth_credential_status(false, Some(&usage)),
        CredentialStatus::Blocked
    );
    usage.exhausted = false;
    usage.five_hour_ratio = Some(1.0);
    assert_eq!(
        oauth_credential_status(false, Some(&usage)),
        CredentialStatus::Blocked
    );
    usage.five_hour_ratio = Some(0.48);
    usage.seven_day_ratio = Some(1.0);
    assert_eq!(
        oauth_credential_status(false, Some(&usage)),
        CredentialStatus::Blocked
    );
    usage.seven_day_ratio = None;
    for error in [
        "Usage API error (401 Unauthorized): invalid token",
        "API error (401 Unauthorized)",
        "HTTP 401",
    ] {
        usage.error = Some(error.into());
        assert_eq!(
            oauth_credential_status(false, Some(&usage)),
            CredentialStatus::Blocked,
            "{error}"
        );
    }
    // Probe failures cannot make old quota values look authoritative.
    usage.exhausted = true;
    for error in [
        "timeout",
        "API error (403 Forbidden)",
        "API error (429 Too Many Requests)",
        "API error (500): body mentions 401 Unauthorized",
        "HTTP 4010",
    ] {
        usage.error = Some(error.into());
        assert_eq!(
            oauth_credential_status(false, Some(&usage)),
            CredentialStatus::Unknown,
            "{error}"
        );
    }
    usage.error = None;
    usage.exhausted = false;
    for ratio in [None, Some(f32::NAN), Some(-0.1), Some(1.1)] {
        usage.five_hour_ratio = ratio;
        assert_eq!(
            oauth_credential_status(false, Some(&usage)),
            CredentialStatus::Unknown
        );
    }
    for (status, dot, color) in [
        (
            CredentialStatus::Available,
            "●",
            auth_dot_color(AuthState::Available),
        ),
        (
            CredentialStatus::Attention,
            "◐",
            auth_dot_color(AuthState::Expired),
        ),
        (CredentialStatus::Blocked, "●", rgb(255, 100, 100)),
        (
            CredentialStatus::Unknown,
            "○",
            auth_dot_color(AuthState::NotConfigured),
        ),
    ] {
        for selected in [false, true] {
            let row = detail(status, "credential".into(), selected);
            assert_eq!(row.spans[0].content, if selected { "> " } else { "  " });
            assert_eq!(row.spans[1].content, dot);
            assert_eq!(row.spans[1].style.fg, Some(color));
            assert_eq!(row.width(), 14);
        }
    }
}

#[test]
fn router_inventory_empty_and_unknown_identities_remain_private() {
    assert_eq!(masked_identity(None), "saved account");
    assert_eq!(
        masked_identity(Some("secret-not-an-email")),
        "saved account"
    );
    assert_eq!(masked_identity(Some("a@bad\ndomain")), "saved account");
    assert_eq!(masked_identity(Some("éx@example.com")), "é*@example.com");
    let rendered = text(inventory_lines(
        &AuthStatus::default(),
        ActiveCredentialOverrides::default(),
        &Inventory::default(),
        "",
        None,
        None,
        119,
    ));
    assert!(rendered.contains("No auto-routing accounts"));
    assert!(rendered.contains("/login"));
}
