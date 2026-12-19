// Purpose: Check Muse cancellation, progress, canonical completion, failure and slow-down timing.
// Invariants: Progress cannot activate the provider and cancelled attempts cannot publish a successful login.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/auth/muse_tests.rs
// ├── crates/jcode-app-core/src/setup_hints.rs
// ├── crates/jcode-base/src/auth/muse.rs
// ├── crates/jcode-base/src/bus.rs
// ├── crates/jcode-base/src/bus/payloads.rs
// ├── crates/jcode-base/src/env.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-env/src/lib.rs
// ├── crates/jcode-tui/src/tui/app.rs
// ├── crates/jcode-tui/src/tui/app/auth/auth_muse.rs
// ├── crates/jcode-tui/src/tui/app/auth/completion.rs
// ├── crates/jcode-tui/src/tui/app/auth_tests.rs
// ├── crates/jcode-tui/src/tui/app/auth_types.rs
// ├── crates/jcode-tui/src/tui/app/conversation_state/notices.rs
// ├── crates/jcode-tui/src/tui/app/state_ui.rs
// ├── crates/jcode-tui/src/tui/app/tui_lifecycle.rs
// └── external: anyhow [test]
use super::*;
#[test]
fn muse_subscription_pending_holds_attempt_cancel_slot() {
    use super::super::auth_types::PendingLogin;

    let cancelled = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let approved = std::sync::Arc::new(std::sync::Mutex::new(None));
    let pending = PendingLogin::MuseSubscription {
        attempt: "muse-subscription#abc123".to_string(),
        cancelled: std::sync::Arc::clone(&cancelled),
        approved: std::sync::Arc::clone(&approved),
    };
    // Telemetry still attributes the device-code method.
    assert_eq!(
        pending.telemetry_context(),
        Some(("muse-subscription".to_string(), "device_code".to_string()))
    );
    // /cancel flips the shared flag and drops the slot: the background task
    // observes the flag before every poll and before handoff, and the handler
    // takes credentials from the slot only for a matching attempt.
    if let PendingLogin::MuseSubscription {
        cancelled,
        approved,
        ..
    } = &pending
    {
        cancelled.store(true, std::sync::atomic::Ordering::Release);
        if let Ok(mut slot) = approved.lock() {
            *slot = None;
        }
    }
    assert!(cancelled.load(std::sync::atomic::Ordering::Acquire));
    assert!(approved.lock().map(|slot| slot.is_none()).unwrap_or(false));
}

#[test]
fn muse_subscription_code_progress_renders_without_success_side_effects() {
    let _env_guard = crate::storage::lock_test_env();
    let mut app = App::new_for_remote(None);
    app.pending_login = Some(super::super::auth_types::PendingLogin::MuseSubscription {
        attempt: "muse-subscription#abc123".to_string(),
        cancelled: std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)),
        approved: std::sync::Arc::new(std::sync::Mutex::new(None)),
    });
    assert!(app.recent_authenticated_provider.is_none());

    app.handle_login_completed(crate::bus::LoginCompleted {
        provider: "muse_subscription_code#abc123".to_string(),
        success: true,
        message: "Muse Subscription Login\n\nYour code: ABCD-1234\n\nWaiting...".to_string(),
    });

    // Pending approval must not mark a completed login, trigger catalog
    // refresh, or record auth success.
    assert!(app.recent_authenticated_provider.is_none());
    assert!(!app.auth_catalog_refresh_pending);
    assert_eq!(
        app.status_notice
            .as_ref()
            .map(|(notice, _)| notice.as_str()),
        Some("Login: enter ABCD-1234 at Meta")
    );
}

#[test]
fn muse_subscription_stale_events_after_cancel_are_ignored() {
    let _env_guard = crate::storage::lock_test_env();
    let mut app = App::new_for_remote(None);

    // A stale progress event for a superseded attempt renders nothing.
    app.handle_login_completed(crate::bus::LoginCompleted {
        provider: "muse_subscription_code#old999".to_string(),
        success: true,
        message: "Muse Subscription Login\n\nYour code: STALE-0000\n\nWaiting...".to_string(),
    });
    assert!(app.recent_authenticated_provider.is_none());
    assert!(app.status_notice.is_none());

    // A stale approval event with no matching pending attempt saves nothing
    // and switches no provider.
    app.handle_login_completed(crate::bus::LoginCompleted {
        provider: "muse-subscription#old999".to_string(),
        success: true,
        message: "Muse subscription approved in the browser; finalizing...".to_string(),
    });
    assert!(app.recent_authenticated_provider.is_none());
    assert!(!app.auth_catalog_refresh_pending);

    // A cancelled pending attempt rejects even its own approval event.
    let cancelled = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(true));
    app.pending_login = Some(super::super::auth_types::PendingLogin::MuseSubscription {
        attempt: "muse-subscription#cancelled1".to_string(),
        cancelled,
        approved: std::sync::Arc::new(std::sync::Mutex::new(None)),
    });
    app.handle_login_completed(crate::bus::LoginCompleted {
        provider: "muse-subscription#cancelled1".to_string(),
        success: true,
        message: "Muse subscription approved in the browser; finalizing...".to_string(),
    });
    assert!(app.recent_authenticated_provider.is_none());
    assert!(!app.auth_catalog_refresh_pending);
}

#[test]
fn muse_subscription_canonical_success_publishes_untagged_event_and_updates_local_state()
-> anyhow::Result<()> {
    with_temp_jcode_home(|| {
        let prev_opt_in = jcode_env::var(crate::auth::muse::EXPERIMENTAL_ENV_VAR).ok();
        crate::env::set_var(crate::auth::muse::EXPERIMENTAL_ENV_VAR, "1");
        struct RestoreOptIn(Option<String>);
        impl Drop for RestoreOptIn {
            fn drop(&mut self) {
                if let Some(val) = &self.0 {
                    crate::env::set_var(crate::auth::muse::EXPERIMENTAL_ENV_VAR, val);
                } else {
                    crate::env::remove_var(crate::auth::muse::EXPERIMENTAL_ENV_VAR);
                }
            }
        }
        let _restore = RestoreOptIn(prev_opt_in);

        // This test exercises returning-user login state. A fresh install
        // intentionally replaces the ready notice with onboarding guidance.
        let mut hints = crate::setup_hints::SetupHintsState::load();
        hints.onboarding_start_choice_shown = true;
        hints.save()?;
        let mut app = App::new_for_remote(None);
        let cancelled = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let approved = std::sync::Arc::new(std::sync::Mutex::new(None));
        let attempt = "attempt_succ_123";

        // Subscribe to Bus before the approval is processed
        let mut bus_rx = crate::bus::Bus::global().subscribe();

        app.pending_login = Some(super::super::auth_types::PendingLogin::MuseSubscription {
            attempt: attempt.to_string(),
            cancelled: std::sync::Arc::clone(&cancelled),
            approved: std::sync::Arc::clone(&approved),
        });

        // Place approved credentials in the slot
        *approved.lock().unwrap() = Some(crate::auth::muse::MuseCredentials {
            api_key: "test_key_123".to_string(),
            access_token: "test_token_123".to_string(),
            base_url: crate::auth::muse::EXPECTED_API_BASE_URL.to_string(),
            user_email: Some("user@example.com".to_string()),
            user_full_name: Some("Test User".to_string()),
            is_subs_active: true,
            minted_at_ms: 1000,
            subs_usage: None,
        });

        // Handle the attempt-scoped approval event
        app.handle_login_completed(crate::bus::LoginCompleted {
            provider: format!("muse-subscription#{attempt}"),
            success: true,
            message: "Muse subscription approved in the browser; finalizing...".to_string(),
        });

        // Credentials must be saved to disk
        assert!(crate::auth::muse::load_credentials().is_ok());

        // Exactly one canonical untagged event must be published
        let mut canonical_event = None;
        while let Ok(event) = bus_rx.try_recv() {
            if let crate::bus::BusEvent::LoginCompleted(login) = event
                && login.provider == "muse-subscription"
            {
                canonical_event = Some(login);
                break;
            }
        }
        let canonical = canonical_event.expect("canonical untagged event must be published");
        assert!(canonical.success);
        assert_eq!(canonical.provider, "muse-subscription");

        // Verify remote classification helper:
        // is_completed_login is true for canonical event, false for attempt-scoped event
        assert!(super::super::auth_muse_helpers::is_completed_login(
            &canonical
        ));
        assert!(!super::super::auth_muse_helpers::is_completed_login(
            &crate::bus::LoginCompleted {
                provider: format!("muse-subscription#{attempt}"),
                success: true,
                message: "tagged".to_string(),
            }
        ));

        // Now dispatch the canonical event into handle_login_completed
        app.handle_login_completed(canonical);

        // Local state must now be fully updated
        assert_eq!(
            app.recent_authenticated_provider
                .as_ref()
                .map(|(p, _)| p.as_str()),
            Some("muse-subscription")
        );
        assert!(app.auth_catalog_refresh_pending);
        assert_eq!(
            app.status_notice.as_ref().map(|(n, _)| n.as_str()),
            Some("Login: muse-subscription ready")
        );
        assert!(app.pending_login.is_none());
        Ok(())
    })
}

#[test]
fn muse_subscription_failed_attempt_surfaces_message_and_clears_pending() {
    let _env_guard = crate::storage::lock_test_env();
    let mut app = App::new_for_remote(None);
    let attempt = "attempt_fail_456";
    let cancelled = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let approved = std::sync::Arc::new(std::sync::Mutex::new(None));

    app.pending_login = Some(super::super::auth_types::PendingLogin::MuseSubscription {
        attempt: attempt.to_string(),
        cancelled,
        approved,
    });

    // Handle a failed attempt event (denial, expiry, or network failure)
    app.handle_login_completed(crate::bus::LoginCompleted {
        provider: format!("muse-subscription#{attempt}"),
        success: false,
        message: "Muse subscription login was denied or cancelled in the browser.".to_string(),
    });

    // The failure message must be surfaced to the user
    let error_displayed = app.display_messages().iter().any(|m| {
        m.content
            .contains("Muse subscription login was denied or cancelled in the browser.")
    });
    assert!(error_displayed, "error message must be displayed to user");

    // Status notice must indicate failure rather than remaining stuck waiting
    assert_eq!(
        app.status_notice.as_ref().map(|(n, _)| n.as_str()),
        Some("Login: muse-subscription failed")
    );

    // Pending login must be cleared
    assert!(app.pending_login.is_none());
    assert!(app.recent_authenticated_provider.is_none());
}

#[test]
fn muse_subscription_stale_and_cancelled_progress_and_failure_are_ignored() {
    let _env_guard = crate::storage::lock_test_env();
    let mut app = App::new_for_remote(None);
    let active_attempt = "active_attempt_789";
    let cancelled_flag = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let approved = std::sync::Arc::new(std::sync::Mutex::new(None));

    app.pending_login = Some(super::super::auth_types::PendingLogin::MuseSubscription {
        attempt: active_attempt.to_string(),
        cancelled: std::sync::Arc::clone(&cancelled_flag),
        approved: std::sync::Arc::clone(&approved),
    });
    app.set_status_notice("Login: active waiting");

    // 1. Stale progress from an old attempt is ignored
    app.handle_login_completed(crate::bus::LoginCompleted {
        provider: "muse_subscription_code#old_stale_attempt".to_string(),
        success: true,
        message: "Muse Subscription Login\n\nYour code: OLD-CODE\n\nWaiting...".to_string(),
    });
    assert_eq!(
        app.status_notice.as_ref().map(|(n, _)| n.as_str()),
        Some("Login: active waiting")
    );
    assert!(
        !app.display_messages()
            .iter()
            .any(|m| m.content.contains("OLD-CODE"))
    );

    // 2. Stale failure from an old attempt is ignored
    app.handle_login_completed(crate::bus::LoginCompleted {
        provider: "muse-subscription#old_stale_attempt".to_string(),
        success: false,
        message: "Old attempt failed".to_string(),
    });
    assert!(app.pending_login.is_some());
    assert_eq!(
        app.status_notice.as_ref().map(|(n, _)| n.as_str()),
        Some("Login: active waiting")
    );

    // 3. Mark the active attempt cancelled
    cancelled_flag.store(true, std::sync::atomic::Ordering::Release);

    // Queued progress for the cancelled attempt must be ignored
    app.handle_login_completed(crate::bus::LoginCompleted {
        provider: format!("muse_subscription_code#{active_attempt}"),
        success: true,
        message: "Muse Subscription Login\n\nYour code: CANCELLED-CODE\n\nWaiting...".to_string(),
    });
    assert_eq!(
        app.status_notice.as_ref().map(|(n, _)| n.as_str()),
        Some("Login: active waiting")
    );
    assert!(
        !app.display_messages()
            .iter()
            .any(|m| m.content.contains("CANCELLED-CODE"))
    );

    // Queued failure for the cancelled attempt must be ignored
    app.handle_login_completed(crate::bus::LoginCompleted {
        provider: format!("muse-subscription#{active_attempt}"),
        success: false,
        message: "Cancelled attempt failure".to_string(),
    });
    assert_eq!(
        app.status_notice.as_ref().map(|(n, _)| n.as_str()),
        Some("Login: active waiting")
    );
}

#[test]
fn muse_subscription_accumulating_backoff_increases_interval() {
    use super::super::auth_muse_helpers::{next_slow_down_interval, pending_attempt_matches};

    // Test attempt matching helper with and without prefix
    assert!(pending_attempt_matches("muse-subscription#abc", "abc"));
    assert!(pending_attempt_matches("abc", "muse-subscription#abc"));
    assert!(pending_attempt_matches(
        "muse-subscription#abc",
        "muse-subscription#abc"
    ));
    assert!(pending_attempt_matches("abc", "abc"));
    assert!(!pending_attempt_matches("abc", "def"));
    assert!(!pending_attempt_matches(
        "muse-subscription#abc",
        "muse-subscription#def"
    ));

    let initial_interval = 5u64;

    // First slow_down response with retry_after = 10
    let interval_1 = next_slow_down_interval(initial_interval, 10);
    assert_eq!(interval_1, 10);

    // Second consecutive slow_down: carrying forward interval_1 (10), next retry_after = 15
    let interval_2 = next_slow_down_interval(interval_1, 15);
    assert_eq!(interval_2, 15);

    // Third slow_down: server returns a non-increasing retry_after (e.g. 5)
    // RFC 8628 requires that each slow_down increases the interval by at least 5 seconds.
    let interval_3 = next_slow_down_interval(interval_2, 5);
    assert!(interval_3 >= 20);
    assert_eq!(interval_3, 20);

    // Fourth slow_down: server returns retry_after = 0
    let interval_4 = next_slow_down_interval(interval_3, 0);
    assert!(interval_4 >= 25);
    assert_eq!(interval_4, 25);
}
