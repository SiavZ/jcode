// Purpose: Exercise telemetry settings, back navigation and recent-project prefetch.
// Invariants: Choosing no telemetry disables collection and the start screen prepares the project before Enter.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/tests/onboarding_flow_telemetry.rs
// ├── crates/jcode-base/src/external_auth.rs
// ├── crates/jcode-base/src/import.rs
// ├── crates/jcode-env/src/lib.rs
// ├── crates/jcode-telemetry-core/src/lib.rs
// ├── crates/jcode-tui/src/tui/app.rs
// ├── crates/jcode-tui/src/tui/app/onboarding_flow.rs
// ├── crates/jcode-tui/src/tui/app/onboarding_flow_control.rs
// ├── crates/jcode-tui/src/tui/app/onboarding_flow_control_helpers_01.rs
// ├── crates/jcode-tui/src/tui/app/tests/onboarding_flow.rs
// ├── crates/jcode-tui/src/tui/app/tests/support_failover/part_01.rs
// ├── external: crossterm [test]
// └── external: std [test]
// Onboarding flow: telemetry settings page and recent-project prefetch.

fn age_telemetry_page(app: &mut App) {
    let flow = app.onboarding_flow.as_mut().unwrap();
    let OnboardingPhase::Login {
        import: Some(review),
    } = &mut flow.phase
    else {
        panic!("expected login review");
    };
    assert!(review.telemetry.is_some());
    review.shown_at -= crate::tui::app::onboarding_flow::DECISION_TIMEOUT;
    assert!(!flow.decision_timed_out());
}

#[test]
fn telemetry_pill_opens_settings_page_and_commits_choice() {
    use crate::external_auth::ExternalAuthReviewCandidate;
    use crate::tui::app::onboarding_flow::ImportReview;

    with_temp_jcode_home(|| {
        let mut app = create_test_app();
        app.onboarding_flow = None;
        app.begin_onboarding_flow_at_login();
        let review =
            ImportReview::new(vec![ExternalAuthReviewCandidate::fixture("OpenAI/Codex", "Codex auth.json")])
                .unwrap();
        if let Some(flow) = app.onboarding_flow.as_mut() {
            flow.phase = OnboardingPhase::Login {
                import: Some(review),
            };
        }

        // Right twice: Subscription -> Import less -> Telemetry settings.
        assert!(app.handle_onboarding_continue_prompt_key(KeyCode::Right));
        assert!(app.handle_onboarding_continue_prompt_key(KeyCode::Right));
        assert!(app.handle_onboarding_continue_prompt_key(KeyCode::Enter));

        // The page opens with Continue focused, content sharing unchecked,
        // and every other category checked.
        match app.onboarding_phase() {
            Some(OnboardingPhase::Login {
                import: Some(review),
            }) => {
                let page = review.telemetry.expect("telemetry page open");
                assert_eq!(page.cursor, 0);
                if !crate::telemetry::opt_out_forced_by_env() {
                    assert_eq!(page.checked, [false, true, true, true, true, false]);
                }
            }
            other => panic!("expected telemetry page open, got {other:?}"),
        }
        // The import countdown is paused while the page is open, so the screen
        // cannot commit the import out from under the user.
        age_telemetry_page(&mut app);

        // `a` checks everything, then Enter on Continue commits: usage on,
        // content sharing on.
        assert!(app.handle_onboarding_continue_prompt_key(KeyCode::Char('a')));
        assert!(app.handle_onboarding_continue_prompt_key(KeyCode::Enter));
        assert!(!app.onboarding_flow.as_ref().unwrap().decision_timed_out());
        app.onboarding_tick();
        if !crate::telemetry::opt_out_forced_by_env() {
            assert!(crate::telemetry::is_enabled());
            assert!(crate::telemetry::content_sharing_enabled());
        }
        let no_telemetry_marker = std::path::Path::new(
            &jcode_env::var_os("JCODE_HOME").expect("temporary JCODE_HOME"),
        )
        .join("no_telemetry");
        assert!(
            !no_telemetry_marker.exists(),
            "Checking everything must remove the persisted opt-out marker"
        );
        // We are back on the summary screen with the import still pending.
        match app.onboarding_phase() {
            Some(OnboardingPhase::Login {
                import: Some(review),
            }) => {
                assert!(review.telemetry.is_none());
                assert!(!review.choosing);
                assert_eq!(
                    review.summary_pill,
                    crate::tui::app::onboarding_flow::SummaryPill::Continue,
                    "saving telemetry settings refocuses Continue"
                );
            }
            other => panic!("expected import summary, got {other:?}"),
        }
        assert!(app.onboarding_import_in_progress.is_none());
    });
}

#[test]
fn telemetry_page_send_nothing_disables_telemetry_and_esc_goes_back() {
    use crate::external_auth::ExternalAuthReviewCandidate;
    use crate::tui::app::onboarding_flow::ImportReview;

    with_temp_jcode_home(|| {
        let mut app = create_test_app();
        app.onboarding_flow = None;
        app.begin_onboarding_flow_at_login();
        let review =
            ImportReview::new(vec![ExternalAuthReviewCandidate::fixture("OpenAI/Codex", "Codex auth.json")])
                .unwrap();
        if let Some(flow) = app.onboarding_flow.as_mut() {
            flow.phase = OnboardingPhase::Login {
                import: Some(review),
            };
        }

        // t is the direct shortcut onto the telemetry page; Esc returns without
        // changing anything and keeps onboarding active.
        assert!(app.handle_onboarding_continue_prompt_key(KeyCode::Char('t')));
        age_telemetry_page(&mut app);
        assert!(app.handle_onboarding_continue_prompt_key(KeyCode::Esc));
        assert!(!app.onboarding_flow.as_ref().unwrap().decision_timed_out());
        app.onboarding_tick();
        assert!(matches!(
            app.onboarding_phase(),
            Some(OnboardingPhase::Login { import: Some(_) })
        ));
        if !crate::telemetry::opt_out_forced_by_env() {
            assert!(crate::telemetry::is_enabled());
        }

        // Reopen (Continue focused), uncheck everything with `n`, then
        // toggle the first category back on and off to exercise Space.
        assert!(app.handle_onboarding_continue_prompt_key(KeyCode::Char('t')));
        assert!(app.handle_onboarding_continue_prompt_key(KeyCode::Char('n')));
        assert!(app.handle_onboarding_continue_prompt_key(KeyCode::Down));
        assert!(app.handle_onboarding_continue_prompt_key(KeyCode::Char(' ')));
        assert!(app.handle_onboarding_continue_prompt_key(KeyCode::Char(' ')));
        assert!(app.handle_onboarding_continue_prompt_key(KeyCode::Up));
        // In the dependency build used by this crate, telemetry-core is not
        // compiled with cfg(test), so the in-app opt-out event would otherwise
        // use the real delivery path. Keep the UI preconditions above free of
        // inherited opt-out env, then force opt-out only for the commit action:
        // telemetry-core sees delivery blocked by env while still writing the
        // no_telemetry marker that this test verifies after the guard drops.
        let delivery_block = EnvRestoreGuard::set("JCODE_NO_TELEMETRY", "1");
        assert!(app.handle_onboarding_continue_prompt_key(KeyCode::Enter));
        drop(delivery_block);
        assert!(!crate::telemetry::is_enabled());
        assert!(!crate::telemetry::content_sharing_enabled());
        let no_telemetry_marker = std::path::Path::new(
            &jcode_env::var_os("JCODE_HOME").expect("temporary JCODE_HOME"),
        )
        .join("no_telemetry");
        assert!(
            no_telemetry_marker.exists(),
            "Unchecking everything must persist the opt-out marker"
        );
    });
}

#[test]
fn start_choice_prefetches_recent_project_so_enter_does_not_block() {
    let mut app = onboarding_test_app();
    assert!(
        app.onboarding_recent_project_prefetch.is_none(),
        "no prefetch before the start choice is shown"
    );

    app.onboarding_open_start_choice();

    let slot = app
        .onboarding_recent_project_prefetch
        .clone()
        .expect("opening the start choice should warm the recent-project lookup");

    // Wait briefly for the background scan; the action must not depend on it.
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    while std::time::Instant::now() < deadline {
        if slot.lock().expect("prefetch slot").is_some() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    assert!(
        slot.lock().expect("prefetch slot").is_some(),
        "prefetch should resolve in the background"
    );

    // Opening the choice twice must not spawn a second scan.
    app.onboarding_open_start_choice();
    assert!(
        std::sync::Arc::ptr_eq(
            &slot,
            app.onboarding_recent_project_prefetch
                .as_ref()
                .expect("prefetch retained")
        ),
        "the warm prefetch should be reused"
    );

    // The resolved path is still the repository the session runs in.
    assert_eq!(
        app.onboarding_recent_project_path(),
        crate::import::repo_ranking::resolve_git_root(std::path::Path::new(
            app.session
                .working_dir
                .as_deref()
                .expect("test session working dir")
        ))
    );
}
