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
fn liveness_esc_always_exits_onboarding_from_every_guided_phase() {
    use crate::external_auth::ExternalAuthReviewCandidate;
    use crate::tui::app::onboarding_flow::{ImportReview, OnboardingPhase};
    with_temp_jcode_home(|| {
        // The universal escape hatch: from ANY guided pre-ready phase, a single
        // Esc must leave onboarding to the normal screen. This is the strongest
        // liveness guarantee - it doesn't matter how the flow got wedged, Esc
        // always works. We cover every interactive/transient phase, including the
        // async "importing" wait (where Esc must abandon the in-flight import).
        let make_import = || {
            ImportReview::new(vec![ExternalAuthReviewCandidate::fixture(
                "OpenAI/Codex",
                "Codex auth.json",
            )])
            .unwrap()
        };
        let phases: Vec<(&str, OnboardingPhase, bool)> = vec![
            (
                "LoginOpenAi",
                OnboardingPhase::LoginOpenAi {
                    choice: crate::tui::OnboardingLoginChoice::OpenAi,
                },
                false,
            ),
            (
                "Login{import:Some}",
                OnboardingPhase::Login {
                    import: Some(make_import()),
                },
                false,
            ),
            (
                "Login{import:None} recovery",
                OnboardingPhase::Login { import: None },
                false,
            ),
            // The async "importing" wait: import committed, LoginCompleted not yet
            // arrived. Esc must still bail out cleanly.
            (
                "Login importing wait",
                OnboardingPhase::Login { import: None },
                true,
            ),
            ("ModelSelect", OnboardingPhase::ModelSelect, false),
            (
                "ContinuePrompt",
                OnboardingPhase::ContinuePrompt {
                    cli: ExternalCli::Codex,
                    yes_highlighted: true,
                    shown_at: std::time::Instant::now(),
                },
                false,
            ),
        ];
        for (label, phase, importing) in phases {
            let mut app = create_test_app();
            app.onboarding_flow = None;
            app.begin_onboarding_flow_at_login();
            if let Some(flow) = app.onboarding_flow.as_mut() {
                flow.phase = phase;
            }
            if importing {
                app.onboarding_import_in_progress = Some(std::time::Instant::now());
            }
            assert!(
                !onboarding_state_is_escapable(&app),
                "{label}: precondition - should start trapped in the flow"
            );
            let consumed = app.handle_onboarding_continue_prompt_key(KeyCode::Esc);
            assert!(consumed, "{label}: Esc must be consumed");
            assert!(
                onboarding_state_is_escapable(&app),
                "{label}: Esc must reach an escapable state"
            );
            // Esc must not leave a stale import-progress flag spinning.
            assert!(
                app.onboarding_import_in_progress.is_none(),
                "{label}: Esc must clear any in-flight import progress"
            );
        }
    });
}
