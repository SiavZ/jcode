// Purpose: Drive individual login choices and seed a prior serverless decision for later onboarding steps.
// Invariants: Enter toggles the chosen import row and the decision timer stays paused during selection.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/tests/onboarding_flow_helpers_01.rs
// ├── crates/jcode-base/src/config.rs
// ├── crates/jcode-base/src/external_auth.rs
// ├── crates/jcode-env/src/lib.rs
// ├── crates/jcode-tui/src/tui/app/onboarding_flow.rs
// ├── crates/jcode-tui/src/tui/app/onboarding_flow_control.rs
// ├── crates/jcode-tui/src/tui/app/tests/support_failover/part_01.rs
// ├── external: crossterm [test]
// └── external: std [test]
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/app/tests/onboarding_flow_helpers_01.rs
// ├── crates/jcode-tui/src/tui/app/tests/onboarding_flow.rs
// ├── crates/jcode-tui/src/tui/app/tests/onboarding_flow/import_recovery.rs
// └── crates/jcode-tui/src/tui/app/tests/onboarding_flow/login_choices.rs

#[test]
fn import_less_enter_on_row_toggles_instead_of_committing() {
    use crate::external_auth::ExternalAuthReviewCandidate;
    use crate::tui::app::onboarding_flow::ImportReview;

    with_temp_jcode_home(|| {
        let mut app = create_test_app();
        app.onboarding_flow = None;
        app.begin_onboarding_flow_at_login();
        let review = ImportReview::new(vec![
            ExternalAuthReviewCandidate::fixture("OpenAI/Codex", "Codex auth.json"),
            ExternalAuthReviewCandidate::fixture("Claude", "Claude Code"),
            ExternalAuthReviewCandidate::fixture("Cursor", "Cursor auth.json"),
        ])
        .unwrap();
        if let Some(flow) = app.onboarding_flow.as_mut() {
            flow.phase = OnboardingPhase::Login {
                import: Some(review),
            };
        }
        // Summary -> Import less.
        assert!(app.handle_onboarding_continue_prompt_key(KeyCode::Right));
        assert!(app.handle_onboarding_continue_prompt_key(KeyCode::Enter));
        // Move to the second row and press Enter: it must only deselect it.
        assert!(app.handle_onboarding_continue_prompt_key(KeyCode::Down));
        assert!(app.handle_onboarding_continue_prompt_key(KeyCode::Enter));
        match app.onboarding_phase() {
            Some(OnboardingPhase::Login {
                import: Some(review),
            }) => {
                assert!(review.choosing, "still on the Import less list");
                assert_eq!(review.checked, vec![true, false, true]);
                // The auto-commit countdown is paused while choosing.
                let mut stale = review.clone();
                stale.shown_at = std::time::Instant::now()
                    - crate::tui::app::onboarding_flow::DECISION_TIMEOUT
                    - std::time::Duration::from_secs(1);
                assert!(!stale.timed_out());
            }
            other => panic!("Enter on a row must not leave the import list: {other:?}"),
        }
        assert!(app.onboarding_import_in_progress.is_none());
        assert!(app.session_picker_overlay.is_none());
    });
}


/// Record that the one-time serverless offer was already answered, so a test
/// that drives the post-login path lands where it did before that page existed.
fn mark_serverless_offer_answered() {
    let home = jcode_env::var("JCODE_HOME").expect("temp JCODE_HOME");
    std::fs::write(
        std::path::Path::new(&home).join("config.toml"),
        "[features]\nserverless = false\n",
    )
    .expect("seed serverless choice");
    crate::config::invalidate_config_cache();
}
