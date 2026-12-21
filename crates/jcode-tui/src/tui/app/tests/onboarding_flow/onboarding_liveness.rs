// Purpose: Exercise single-key escapes, declined imports and the stalled-import watchdog.
// Invariants: Every guided phase offers an exit and a stuck import returns to a usable prompt.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/tests/onboarding_flow/onboarding_liveness.rs
// ├── crates/jcode-base/src/external_auth.rs
// ├── crates/jcode-tui/src/tui/app.rs
// ├── crates/jcode-tui/src/tui/app/onboarding_flow.rs
// ├── crates/jcode-tui/src/tui/app/onboarding_flow/review.rs
// ├── crates/jcode-tui/src/tui/app/onboarding_flow_control.rs
// ├── crates/jcode-tui/src/tui/app/onboarding_flow_control/navigation.rs
// ├── crates/jcode-tui/src/tui/app/onboarding_flow_control/startup.rs
// ├── crates/jcode-tui/src/tui/app/onboarding_flow_control_helpers_01.rs
// ├── crates/jcode-tui/src/tui/app/tests/support_failover/part_01.rs
// ├── crates/jcode-tui/src/tui/onboarding_views.rs
// ├── external: crossterm [test]
// └── external: std [test]
use super::*;

// ---------------------------------------------------------------------------
// Liveness: a first-run user can never be permanently stranded.
//
// The dangerous failure mode is a phase whose only exit depends on an external
// async event (a `LoginCompleted` bus message) that might never arrive. These
// tests prove that from every reachable phase there is *always* a forward path
// using only inputs the user is guaranteed to have: a key press, or the passage
// of time via the tick watchdog. No test here depends on an async event firing.
// ---------------------------------------------------------------------------

/// A phase is a "safe resting/exit state" if the user is no longer trapped by
/// the guided flow: onboarding finished (`None`/`Done`), they reached a ready
/// surface (`Suggestions`/`StartChoice`), or an interactive picker overlay is
/// open for them to act in.
fn onboarding_state_is_escapable(app: &App) -> bool {
    use crate::tui::app::onboarding_flow::OnboardingPhase;
    if app.inline_interactive_state.is_some() || app.session_picker_overlay.is_some() {
        return true;
    }
    match app.onboarding_phase() {
        None => true, // flow finished / inactive
        Some(OnboardingPhase::Suggestions) => true,
        Some(OnboardingPhase::StartChoice { .. }) => true,
        Some(OnboardingPhase::Done) => true,
        _ => false,
    }
}

#[test]
fn liveness_every_login_phase_has_a_single_keypress_exit() {
    use crate::tui::app::onboarding_flow::OnboardingPhase;
    with_temp_jcode_home(|| {
        // Each interactive Login-family phase must leave itself after exactly one
        // decisive key, with no dependence on an async event. We use the "skip /
        // decline" key, which is always synchronous (it never spawns an import).
        let cases: Vec<(&str, OnboardingPhase, KeyCode)> = vec![
            // OpenAI prompt: "n" declines and finishes onboarding immediately.
            (
                "LoginOpenAi",
                OnboardingPhase::LoginOpenAi {
                    choice: crate::tui::OnboardingLoginChoice::OpenAi,
                },
                KeyCode::Char('n'),
            ),
            // Recovery fallback: Enter opens the provider picker overlay.
            (
                "Login{import:None}",
                OnboardingPhase::Login { import: None },
                KeyCode::Enter,
            ),
        ];
        for (label, phase, key) in cases {
            let mut app = create_test_app();
            app.onboarding_flow = None;
            app.begin_onboarding_flow_at_login();
            if let Some(flow) = app.onboarding_flow.as_mut() {
                flow.phase = phase;
            }
            assert!(
                !onboarding_state_is_escapable(&app),
                "{label}: precondition - should start trapped in the flow"
            );
            let consumed = app.handle_onboarding_continue_prompt_key(key);
            assert!(consumed, "{label}: the exit key must be consumed");
            assert!(
                onboarding_state_is_escapable(&app),
                "{label}: one key press must reach an escapable state"
            );
        }
    });
}

#[test]
fn liveness_import_review_decline_all_then_enter_escapes() {
    use crate::external_auth::ExternalAuthReviewCandidate;
    use crate::tui::app::onboarding_flow::{ImportReview, OnboardingPhase};
    with_temp_jcode_home(|| {
        // The import list is the richest interactive phase. Declining every login
        // ("n") then committing (Enter) must never spawn an async import (so it
        // can't hang) and must land on the recovery screen, from which a final
        // Enter opens the provider picker. Whole path is synchronous.
        let mut app = create_test_app();
        app.onboarding_flow = None;
        app.begin_onboarding_flow_at_login();
        let mut review = ImportReview::new(vec![
            ExternalAuthReviewCandidate::fixture("OpenAI/Codex", "Codex auth.json"),
            ExternalAuthReviewCandidate::fixture("Claude", "Claude Code"),
        ])
        .unwrap();
        // Start in choose mode: this liveness path declines each login row.
        review.enter_choose_mode();
        if let Some(flow) = app.onboarding_flow.as_mut() {
            flow.phase = OnboardingPhase::Login {
                import: Some(review),
            };
        }
        assert!(app.handle_onboarding_continue_prompt_key(KeyCode::Char('n')));
        assert!(app.handle_onboarding_continue_prompt_key(KeyCode::Down));
        // Down past the last row focuses Continue; Enter there commits.
        assert!(app.handle_onboarding_continue_prompt_key(KeyCode::Char('n')));
        assert!(app.handle_onboarding_continue_prompt_key(KeyCode::Down));
        assert!(app.handle_onboarding_continue_prompt_key(KeyCode::Enter));
        // No async import was spawned (declined all), so we are not stuck on the
        // progress screen; we are on the recovery screen.
        assert!(app.onboarding_import_in_progress.is_none());
        assert!(matches!(
            app.onboarding_phase(),
            Some(OnboardingPhase::Login { import: None })
        ));
        // Final Enter opens the provider picker -> escapable.
        assert!(app.handle_onboarding_continue_prompt_key(KeyCode::Enter));
        assert!(
            onboarding_state_is_escapable(&app),
            "recovery screen + Enter must open the provider picker"
        );
    });
}

#[test]
fn liveness_stuck_import_is_recovered_by_the_tick_watchdog() {
    use crate::tui::app::onboarding_flow::OnboardingPhase;
    with_temp_jcode_home(|| {
        // Simulate the dangerous state: the import was committed (progress screen
        // showing) but its `LoginCompleted` event never arrived. The flow sits in
        // Login{import:None} with `onboarding_import_in_progress` set. Without the
        // watchdog the user is stranded forever. We backdate the start time past
        // the watchdog window and assert a single tick recovers the flow into the
        // failure-aware recovery screen (which has a guaranteed keypress exit).
        let mut app = create_test_app();
        app.onboarding_flow = None;
        app.begin_onboarding_flow_at_login();
        if let Some(flow) = app.onboarding_flow.as_mut() {
            flow.phase = OnboardingPhase::Login { import: None };
        }
        // Enter the "importing" wait, backdated so the watchdog fires immediately.
        app.onboarding_import_in_progress =
            Some(std::time::Instant::now() - std::time::Duration::from_secs(120));
        app.onboarding_import_error = None;

        // Precondition: with the import flag set and no error yet, the screen
        // shows progress and offers no keypress exit.
        assert!(app.onboarding_import_in_progress.is_some());

        let changed = app.onboarding_tick();
        assert!(changed, "watchdog tick should change state");
        // Recovered: no longer "importing", and an error is set so the recovery
        // screen explains what happened.
        assert!(
            app.onboarding_import_in_progress.is_none(),
            "watchdog must clear the stuck import progress flag"
        );
        assert!(
            app.onboarding_import_error.is_some(),
            "watchdog recovery must surface a failure reason to the user"
        );
        assert!(matches!(
            app.onboarding_phase(),
            Some(OnboardingPhase::Login { import: None })
        ));
        // And from there a single Enter still reaches the provider picker.
        assert!(app.handle_onboarding_continue_prompt_key(KeyCode::Enter));
        assert!(onboarding_state_is_escapable(&app));
    });
}

#[test]
fn onboarding_esc_does_not_skip_guided_screens() {
    use OnboardingPhase::{Done, StartChoice, Suggestions};
    with_temp_jcode_home(|| {
        for (label, phase) in all_onboarding_phases() {
            // StartChoice has its own picker. Suggestions and Done are no longer guided.
            if matches!(phase, StartChoice { .. } | Suggestions | Done) {
                continue;
            }
            let mut app = app_in_phase(phase.clone());
            for _ in 0..2 {
                app.handle_key(KeyCode::Esc, KeyModifiers::NONE).unwrap();
                assert_eq!(app.onboarding_phase(), Some(&phase), "{label}");
            }
            assert!(app.session_picker_overlay.is_none(), "{label}");
            assert!(app.inline_interactive_state.is_none(), "{label}");
        }
    });
}

#[test]
fn onboarding_esc_preserves_import_selection_progress_and_errors() {
    use crate::external_auth::ExternalAuthReviewCandidate;
    use crate::tui::app::onboarding_flow::ImportReview;

    with_temp_jcode_home(|| {
        let mut review = ImportReview::new(vec![ExternalAuthReviewCandidate::fixture(
            "OpenAI/Codex",
            "Codex auth.json",
        )])
        .unwrap();
        review.enter_choose_mode();
        review.toggle_current();
        let mut app = app_in_phase(OnboardingPhase::Login {
            import: Some(review),
        });
        let selection = app.onboarding_phase().cloned();
        assert!(app.handle_onboarding_continue_prompt_key(KeyCode::Esc));
        assert_eq!(app.onboarding_phase(), selection.as_ref());

        let phase = OnboardingPhase::Login { import: None };
        let mut app = app_in_phase(phase.clone());
        let started = std::time::Instant::now();
        app.onboarding_import_in_progress = Some(started);
        assert!(app.handle_onboarding_continue_prompt_key(KeyCode::Esc));
        assert_eq!(app.onboarding_phase(), Some(&phase));
        assert_eq!(app.onboarding_import_in_progress, Some(started));

        app.onboarding_import_in_progress = None;
        app.onboarding_import_error = Some("failed".into());
        assert!(app.handle_onboarding_continue_prompt_key(KeyCode::Esc));
        assert_eq!(app.onboarding_phase(), Some(&phase));
        assert_eq!(app.onboarding_import_error.as_deref(), Some("failed"));
    });
}

#[test]
fn onboarding_esc_backs_out_of_email_entry_but_not_the_account_chooser() {
    use crate::tui::app::onboarding_serverless::{ServerlessPage, ServerlessStep};

    with_temp_jcode_home(|| {
        let chooser = OnboardingPhase::Serverless {
            page: ServerlessPage::new(None, vec![]),
        };
        let mut app = app_in_phase(chooser.clone());
        app.handle_key(KeyCode::Enter, KeyModifiers::NONE).unwrap();
        assert!(matches!(
            app.onboarding_phase(),
            Some(OnboardingPhase::Serverless { page }) if page.step == ServerlessStep::EnterEmail
        ));
        for _ in 0..2 {
            app.handle_key(KeyCode::Esc, KeyModifiers::NONE).unwrap();
            assert_eq!(app.onboarding_phase(), Some(&chooser));
        }
    });
}
