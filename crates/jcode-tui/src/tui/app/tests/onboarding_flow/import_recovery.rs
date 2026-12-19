// Purpose: Drive failed imports, repair prompts, checkbox review and quality-first activation.
// Invariants: Repair requires a recorded error and successful import waits for provider readiness.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/tests/onboarding_flow/import_recovery.rs
// ├── crates/jcode-base/src/auth/codex.rs
// ├── crates/jcode-base/src/auth/status_cache.rs
// ├── crates/jcode-base/src/bus.rs
// ├── crates/jcode-base/src/external_auth.rs
// ├── crates/jcode-env/src/lib.rs
// ├── crates/jcode-provider-core/src/models.rs
// ├── crates/jcode-tui/src/tui/app/auth/activation.rs
// ├── crates/jcode-tui/src/tui/app/auth/completion.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive/catalog_refresh.rs
// ├── crates/jcode-tui/src/tui/app/onboarding_flow.rs
// ├── crates/jcode-tui/src/tui/app/onboarding_flow/review.rs
// ├── crates/jcode-tui/src/tui/app/onboarding_flow_control.rs
// ├── crates/jcode-tui/src/tui/app/onboarding_flow_control/navigation.rs
// ├── crates/jcode-tui/src/tui/app/onboarding_flow_control/startup.rs
// ├── crates/jcode-tui/src/tui/app/onboarding_repair.rs
// ├── crates/jcode-tui/src/tui/app/state_ui.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_input_helpers_onboarding.rs
// ├── crates/jcode-tui/src/tui/app/tests/onboarding_flow_helpers_01.rs
// ├── crates/jcode-tui/src/tui/app/tests/onboarding_quality_first_fixture.rs
// ├── crates/jcode-tui/src/tui/app/tests/support_failover/part_01.rs
// ├── crates/jcode-tui/src/tui/onboarding_views.rs
// ├── external: crossterm [test]
// ├── external: std [test]
// └── external: tokio [test]
use super::*;

#[test]
fn import_failure_resets_login_to_manual_prompt() {
    use crate::external_auth::ExternalAuthReviewCandidate;
    use crate::tui::app::onboarding_flow::ImportReview;

    with_temp_jcode_home(|| {
        let mut app = create_test_app();
        app.onboarding_flow = None;
        app.begin_onboarding_flow_at_login();
        // Simulate the walkthrough having approved a candidate and kicked off an
        // import (the per-candidate sub-state is cleared once the import spawns).
        let review = ImportReview::new(vec![ExternalAuthReviewCandidate::fixture(
            "Cursor", "Cursor",
        )])
        .unwrap();
        if let Some(flow) = app.onboarding_flow.as_mut() {
            flow.phase = OnboardingPhase::Login {
                import: Some(review),
            };
        }
        // The async import later fails -> handle_login_failed must reset the
        // Login phase to the clean manual-login prompt so the welcome card stops
        // fighting the error message / donut.
        app.onboarding_handle_login_failed(Some("Auto import failed: token expired".to_string()));
        assert!(matches!(
            app.onboarding_phase(),
            Some(OnboardingPhase::Login { import: None })
        ));
        // Still in Login: Enter opens the manual login picker so the user can
        // recover.
        assert!(app.handle_onboarding_continue_prompt_key(KeyCode::Enter));
        assert!(app.inline_interactive_state.is_some());
    });
}

#[test]
fn import_review_decline_all_falls_back_to_manual_login() {
    use crate::external_auth::ExternalAuthReviewCandidate;
    use crate::tui::app::onboarding_flow::ImportReview;

    with_temp_jcode_home(|| {
        let mut app = create_test_app();
        app.onboarding_flow = None;
        app.begin_onboarding_flow_at_login();
        let mut review = ImportReview::new(vec![ExternalAuthReviewCandidate::fixture(
            "OpenAI/Codex",
            "Codex auth.json",
        )])
        .unwrap();
        // Start in choose mode: this test exercises the per-login decline path.
        review.enter_choose_mode();
        if let Some(flow) = app.onboarding_flow.as_mut() {
            flow.phase = OnboardingPhase::Login {
                import: Some(review),
            };
        }
        // Uncheck the only login ("n"), then commit with Enter. With nothing
        // checked we don't spawn an import, the list clears, and the card falls
        // back to the manual-login prompt.
        assert!(app.handle_onboarding_continue_prompt_key(KeyCode::Char('n')));
        assert!(app.handle_onboarding_continue_prompt_key(KeyCode::Char('c')));
        assert!(matches!(
            app.onboarding_phase(),
            Some(OnboardingPhase::Login { import: None })
        ));
        // Still in Login: Enter now opens the manual login picker.
        assert!(app.handle_onboarding_continue_prompt_key(KeyCode::Enter));
        assert!(app.inline_interactive_state.is_some());
    });
}

#[test]
fn import_failure_reason_is_cleaned_and_capitalized() {
    use crate::external_auth::ExternalAuthReviewCandidate;
    use crate::tui::app::onboarding_flow::{ImportReview, OnboardingPhase};
    with_temp_jcode_home(|| {
        let mut app = create_test_app();
        app.onboarding_flow = None;
        app.begin_onboarding_flow_at_login();
        // Must be in the Login phase for the failure handler to apply.
        let review = ImportReview::new(vec![ExternalAuthReviewCandidate::fixture(
            "Cursor", "Cursor",
        )])
        .unwrap();
        if let Some(flow) = app.onboarding_flow.as_mut() {
            flow.phase = OnboardingPhase::Login {
                import: Some(review),
            };
        }
        // A multi-line markdown failure message with marker noise and a
        // lowercase first word, mimicking the importer's render_markdown output.
        let raw =
            "**Logins imported**\n\nthe token has expired\n- \u{2715} Cursor (from Cursor): bad";
        app.onboarding_handle_login_failed(Some(raw.to_string()));
        let shown = app
            .onboarding_import_error
            .as_deref()
            .expect("failure reason should be recorded");
        // Markdown bold headers and the "Logins imported" line are stripped; the
        // first meaningful line is kept, marker trimmed, first letter uppercased.
        assert!(!shown.contains("**"), "markdown bold stripped: {shown}");
        assert!(
            !shown.contains('\u{2715}'),
            "marker glyph stripped: {shown}"
        );
        assert!(
            shown.starts_with("The token has expired"),
            "first meaningful line kept + capitalized: {shown}"
        );
    });
}

#[test]
fn import_failure_h_key_prepares_agent_repair_brief() {
    use crate::tui::app::onboarding_flow::OnboardingPhase;
    with_temp_jcode_home(|| {
        let mut app = create_test_app();
        app.onboarding_flow = None;
        app.begin_onboarding_flow_at_login();
        if let Some(flow) = app.onboarding_flow.as_mut() {
            flow.phase = OnboardingPhase::Login { import: None };
        }
        // Simulate a failed import that recorded a reason.
        app.onboarding_import_error = Some("the saved credential was rejected".to_string());
        app.onboarding_import_failed_provider = Some("openai".to_string());
        let before = app.display_messages.len();

        // H on the failure screen prepares the agent repair brief.
        assert!(app.handle_onboarding_continue_prompt_key(KeyCode::Char('H')));

        // A brief was pushed into the transcript with the agent-runnable
        // commands and the failure reason, so it works even without a clipboard.
        assert!(app.display_messages.len() > before, "brief message pushed");
        let brief = app
            .display_messages
            .iter()
            .rev()
            .find(|m| m.content.contains("Agent repair brief"))
            .map(|m| m.content.clone())
            .expect("repair brief message");
        assert!(
            brief.contains("jcode auth-test --provider openai --json"),
            "{brief}"
        );
        assert!(brief.contains("--api-key-stdin"), "{brief}");
        assert!(
            brief.contains("the saved credential was rejected"),
            "{brief}"
        );
        // The brief was also persisted to a stable path a helper agent can read.
        let brief_path =
            crate::tui::app::onboarding_repair::repair_brief_path().expect("repair brief path");
        assert!(
            brief_path.exists(),
            "brief file should be written: {brief_path:?}"
        );
        let on_disk = std::fs::read_to_string(&brief_path).expect("read brief file");
        assert!(
            on_disk.contains("jcode auth-test --provider openai --json"),
            "{on_disk}"
        );
        assert!(
            brief.contains(&brief_path.display().to_string()),
            "brief cites its own path"
        );
        // Staying on the recovery screen, Enter still opens the provider picker.
        assert!(app.handle_onboarding_continue_prompt_key(KeyCode::Enter));
        assert!(app.inline_interactive_state.is_some());
    });
}

#[test]
fn import_failure_h_key_is_inert_without_a_recorded_error() {
    use crate::tui::app::onboarding_flow::OnboardingPhase;
    with_temp_jcode_home(|| {
        let mut app = create_test_app();
        app.onboarding_flow = None;
        app.begin_onboarding_flow_at_login();
        if let Some(flow) = app.onboarding_flow.as_mut() {
            flow.phase = OnboardingPhase::Login { import: None };
        }
        // Recovery screen reached by declining all (no error reason recorded):
        // H must NOT be intercepted, so normal input handling can use it.
        app.onboarding_import_error = None;
        assert!(!app.handle_onboarding_continue_prompt_key(KeyCode::Char('H')));
    });
}

#[test]
fn import_summary_defaults_to_continue_and_enter_imports_all() {
    use crate::external_auth::ExternalAuthReviewCandidate;
    use crate::tui::app::onboarding_flow::ImportReview;

    with_temp_jcode_home(|| {
        let mut app = create_test_app();
        app.onboarding_flow = None;
        app.begin_onboarding_flow_at_login();
        let mut review = ImportReview::new(vec![
            ExternalAuthReviewCandidate::fixture("OpenAI/Codex", "Codex auth.json"),
            ExternalAuthReviewCandidate::fixture("Claude", "Claude Code"),
        ])
        .unwrap();
        // Import tests explicitly select Continue because the product default is
        // now Jcode subscription.
        assert!(!review.choosing);
        review.focus_summary_pill(crate::tui::app::onboarding_flow::SummaryPill::Continue);
        assert!(review.continue_focused);
        if let Some(flow) = app.onboarding_flow.as_mut() {
            flow.phase = OnboardingPhase::Login {
                import: Some(review),
            };
        }
        // Enter on the preselected Continue commits the whole import: the list
        // clears. On a live runtime the async import is marked in-flight; the
        // test harness has no tokio runtime, so the graceful fallback lands on
        // the recovery screen instead (never a panic, never a stuck screen).
        assert!(app.handle_onboarding_continue_prompt_key(KeyCode::Enter));
        assert!(matches!(
            app.onboarding_phase(),
            Some(OnboardingPhase::Login { import: None })
        ));
        assert!(
            app.onboarding_import_in_progress.is_some() || app.onboarding_import_error.is_some(),
            "Continue must either start the import or fail it gracefully"
        );
    });
}

#[test]
fn import_continue_reaches_ready_quality_first_openai_model() {
    use crate::external_auth::ExternalAuthReviewCandidate;
    use crate::tui::app::onboarding_flow::ImportReview;

    with_temp_jcode_home(|| {
        // This fixture models first launch, not an inherited explicit provider choice.
        crate::env::remove_var("JCODE_INITIAL_PROVIDER_EXPLICIT");
        let legacy_auth = crate::auth::codex::legacy_auth_file_path().expect("legacy auth path");
        std::fs::create_dir_all(legacy_auth.parent().expect("legacy auth parent"))
            .expect("create legacy auth dir");
        std::fs::write(legacy_auth, r#"{"OPENAI_API_KEY":"sk-onboarding-test"}"#)
            .expect("seed importable Codex key");
        crate::auth::AuthStatus::invalidate_cache();

        // App construction performs synchronous runtime-backed setup, so build
        // it before entering the async test runtime to avoid nested `block_on`.
        mark_serverless_offer_answered();
        let mut app = quality_first_openai_test_app();
        let runtime = tokio::runtime::Runtime::new().expect("test runtime");
        runtime.block_on(async {
            app.onboarding_flow = None;
            app.begin_onboarding_flow_at_login();
            let mut review = ImportReview::new(vec![ExternalAuthReviewCandidate::fixture(
                "OpenAI/Codex",
                "Codex auth.json",
            )])
            .unwrap();
            review.focus_summary_pill(crate::tui::app::onboarding_flow::SummaryPill::Continue);
            if let Some(flow) = app.onboarding_flow.as_mut() {
                flow.phase = OnboardingPhase::Login {
                    import: Some(review),
                };
            }

            let mut bus_rx = crate::bus::Bus::global().subscribe();
            assert!(app.handle_onboarding_continue_prompt_key(KeyCode::Enter));

            let login = tokio::time::timeout(std::time::Duration::from_secs(3), async {
                loop {
                    if let Ok(crate::bus::BusEvent::LoginCompleted(login)) = bus_rx.recv().await {
                        break login;
                    }
                }
            })
            .await
            .expect("import completion event");
            assert!(
                login.success,
                "Continue should complete the approved import: {}",
                login.message
            );
            assert_eq!(
                login.provider, "openai-api",
                "import completion must preserve the concrete provider route"
            );
            assert!(
                app.onboarding_should_prefer_strongest_model(),
                "first-run import without explicit defaults should use global ranking"
            );

            app.handle_login_completed(login);
            assert!(matches!(
                app.onboarding_phase(),
                Some(OnboardingPhase::StartChoice { .. })
            ));
            // The bus is process-global: only this app's activation counts.
            let own_session = app.session.id.clone();
            let (model, provider_key) =
                tokio::time::timeout(std::time::Duration::from_secs(4), async {
                    loop {
                        match bus_rx.recv().await {
                            Ok(crate::bus::BusEvent::ProviderModelActivated {
                                session_id,
                                model,
                                provider_key,
                                ..
                            }) if session_id == own_session => break (model, provider_key),
                            Ok(crate::bus::BusEvent::AuthCatalogRefreshReady) => {
                                app.finish_auth_catalog_refresh();
                            }
                            _ => {}
                        }
                    }
                })
                .await
                .expect("strongest model activation event");

            assert_eq!(model, jcode_provider_core::DEFAULT_OPENAI_MODEL);
            assert_eq!(provider_key.as_deref(), Some("openai-api"));
        });
    });
}

#[test]
fn import_summary_choose_pill_opens_checkbox_list() {
    use crate::external_auth::ExternalAuthReviewCandidate;
    use crate::tui::app::onboarding_flow::ImportReview;

    with_temp_jcode_home(|| {
        let mut app = create_test_app();
        app.onboarding_flow = None;
        app.begin_onboarding_flow_at_login();
        let review = ImportReview::new(vec![
            ExternalAuthReviewCandidate::fixture("OpenAI/Codex", "Codex auth.json"),
            ExternalAuthReviewCandidate::fixture("Claude", "Claude Code"),
        ])
        .unwrap();
        if let Some(flow) = app.onboarding_flow.as_mut() {
            flow.phase = OnboardingPhase::Login {
                import: Some(review),
            };
        }
        // Arrow from the default subscription option to the "Import less" pill,
        // then commit it.
        assert!(app.handle_onboarding_continue_prompt_key(KeyCode::Right));
        assert!(app.handle_onboarding_continue_prompt_key(KeyCode::Enter));
        // Now in choose mode: the checkbox list with the cursor on row 1 and
        // nothing imported yet.
        match app.onboarding_phase() {
            Some(OnboardingPhase::Login {
                import: Some(review),
            }) => {
                assert!(review.choosing);
                assert!(!review.continue_focused);
                assert_eq!(review.cursor, 0);
                assert_eq!(review.checked_count(), 2);
            }
            other => panic!("expected choose-mode import review, got {other:?}"),
        }
        assert!(app.onboarding_import_in_progress.is_none());

        // The welcome snapshot reports choose mode so the renderer switches.
        match app.onboarding_welcome_kind() {
            crate::tui::OnboardingWelcomeKind::Login {
                import: Some(prompt),
                ..
            } => assert!(prompt.choosing),
            other => panic!("expected Login welcome with import prompt, got {other:?}"),
        }
    });
}
