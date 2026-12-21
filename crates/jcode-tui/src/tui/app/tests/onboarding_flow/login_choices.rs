// Purpose: Drive import checkboxes, provider choices, decision timers and manual key entry.
// Invariants: Pending login owns typed keys and the temporary credential file stays scoped to the test home.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/tests/onboarding_flow/login_choices.rs
// ├── crates/jcode-base/src/external_auth.rs
// ├── crates/jcode-env/src/lib.rs
// ├── crates/jcode-provider-env/src/lib.rs
// ├── crates/jcode-provider-metadata/src/catalog.rs
// ├── crates/jcode-storage/src/lib.rs
// ├── crates/jcode-telemetry-core/src/consent.rs
// ├── crates/jcode-tui/src/tui/app/auth/providers.rs
// ├── crates/jcode-tui/src/tui/app/auth_types.rs
// ├── crates/jcode-tui/src/tui/app/input/events.rs
// ├── crates/jcode-tui/src/tui/app/onboarding_flow.rs
// ├── crates/jcode-tui/src/tui/app/onboarding_flow/review.rs
// ├── crates/jcode-tui/src/tui/app/onboarding_flow_control.rs
// ├── crates/jcode-tui/src/tui/app/onboarding_flow_control/navigation.rs
// ├── crates/jcode-tui/src/tui/app/onboarding_flow_control/startup.rs
// ├── crates/jcode-tui/src/tui/app/state_ui.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_input_helpers.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_input_helpers_onboarding.rs
// ├── crates/jcode-tui/src/tui/app/tests/onboarding_flow_helpers_01.rs
// ├── crates/jcode-tui/src/tui/app/tests/support_failover/part_01.rs
// ├── crates/jcode-tui/src/tui/onboarding_views.rs
// ├── crates/jcode-tui/src/tui/render_state.rs
// ├── external: crossterm [test]
// └── external: std [test]
use super::*;

#[test]
fn login_welcome_kind_shows_import_checkbox_list() {
    use crate::external_auth::ExternalAuthReviewCandidate;
    use crate::tui::OnboardingWelcomeKind;
    use crate::tui::app::onboarding_flow::ImportReview;

    let mut app = create_test_app();
    app.onboarding_flow = None;
    app.begin_onboarding_flow_at_login();
    // Inject a multi-select import list as if external logins were detected at
    // startup.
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
    match app.onboarding_welcome_kind() {
        OnboardingWelcomeKind::Login {
            import: Some(prompt),
            ..
        } => {
            assert_eq!(prompt.rows.len(), 2);
            assert_eq!(prompt.rows[0].provider_summary, "OpenAI/Codex");
            assert_eq!(prompt.rows[0].source_name, "Codex auth.json");
            // Every login is pre-checked by default.
            assert!(prompt.rows.iter().all(|r| r.checked));
            assert_eq!(prompt.checked_count, 2);
            assert_eq!(prompt.cursor, 0);
        }
        other => panic!("expected Login welcome with import prompt, got {other:?}"),
    }
}

#[test]
fn import_review_collects_checked_logins() {
    use crate::external_auth::ExternalAuthReviewCandidate;
    use crate::tui::app::onboarding_flow::ImportReview;

    let mut review = ImportReview::new(vec![
        ExternalAuthReviewCandidate::fixture("OpenAI/Codex", "Codex auth.json"),
        ExternalAuthReviewCandidate::fixture("Claude", "Claude Code"),
        ExternalAuthReviewCandidate::fixture("Gemini", "Gemini CLI"),
    ])
    .unwrap();
    // The default is the summary screen with Import preselected.
    assert!(!review.choosing);
    assert!(review.continue_focused);
    assert_eq!(review.total(), 3);
    // All candidates remain pre-checked when the user chooses an import action.
    assert_eq!(review.approved_indices(), vec![0, 1, 2]);
    assert_eq!(review.checked_count(), 3);

    // Switch to the checkbox list and uncheck the middle login (cursor on row 1).
    review.enter_choose_mode();
    assert!(review.choosing);
    assert_eq!(review.position(), 1);
    review.cursor_down();
    review.toggle_current();
    assert_eq!(review.approved_indices(), vec![0, 2]);
    assert_eq!(review.checked_count(), 2);
}

#[test]
fn import_review_cursor_navigation_wraps() {
    use crate::external_auth::ExternalAuthReviewCandidate;
    use crate::tui::app::onboarding_flow::ImportReview;

    let mut review = ImportReview::new(vec![
        ExternalAuthReviewCandidate::fixture("Cursor", "Cursor"),
        ExternalAuthReviewCandidate::fixture("Gemini", "Gemini CLI"),
    ])
    .unwrap();
    review.enter_choose_mode();
    assert_eq!(review.position(), 1);
    assert!(!review.continue_focused);
    review.cursor_down();
    assert_eq!(review.position(), 2);
    assert!(!review.continue_focused);
    // Down past the last row lands on the navigable Continue pill.
    review.cursor_down();
    assert!(review.continue_focused);
    // Down again wraps from Continue to the first row.
    review.cursor_down();
    assert!(!review.continue_focused);
    assert_eq!(review.position(), 1);
    // Up from the first row lands on the Continue pill.
    review.cursor_up();
    assert!(review.continue_focused);
    // Up from Continue lands on the last row.
    review.cursor_up();
    assert!(!review.continue_focused);
    assert_eq!(review.position(), 2);
    // Toggling the current row flips just that row.
    assert!(review.current_checked());
    review.toggle_current();
    assert!(!review.current_checked());
    // Toggling while Continue is focused is a no-op (no row changes).
    review.cursor_down(); // back onto Continue
    assert!(review.continue_focused);
    let before = review.approved_indices();
    review.toggle_current();
    assert_eq!(review.approved_indices(), before);
}

#[test]
fn login_phase_advances_to_model_select_without_telemetry_prompt() {
    with_temp_jcode_home(|| {
        mark_serverless_offer_answered();
        let mut app = create_test_app();
        app.onboarding_flow = None;
        // Force the bare Login phase (the recovery/import path) so we exercise
        // onboarding_after_login directly regardless of host logins.
        app.begin_onboarding_flow_at_login();
        if let Some(flow) = app.onboarding_flow.as_mut() {
            flow.phase = OnboardingPhase::Login { import: None };
        }
        assert!(matches!(
            app.onboarding_phase(),
            Some(OnboardingPhase::Login { .. })
        ));
        // After login we no longer ask a telemetry-consent question; we advance
        // straight through model selection into the first-run start choice and
        // leave content sharing off.
        app.onboarding_after_login();
        assert!(matches!(
            app.onboarding_phase(),
            Some(OnboardingPhase::ModelSelect)
                | Some(OnboardingPhase::Suggestions)
                | Some(OnboardingPhase::StartChoice { .. })
        ));
        assert!(!crate::telemetry::content_sharing_enabled());
    });
}

#[test]
fn login_openai_phase_is_default_when_no_imports() {
    use crate::tui::{OnboardingLoginChoice, OnboardingWelcomeKind};
    with_temp_jcode_home(|| {
        let mut app = create_test_app();
        app.onboarding_flow = None;
        // Fresh temp home has no importable logins, so begin_at_login lands on
        // the 4-option login choice screen defaulting to OpenAI.
        app.begin_onboarding_flow_at_login();
        assert!(matches!(
            app.onboarding_phase(),
            Some(OnboardingPhase::LoginOpenAi {
                choice: OnboardingLoginChoice::OpenAi
            })
        ));
        assert!(matches!(
            app.onboarding_welcome_kind(),
            OnboardingWelcomeKind::LoginOpenAi {
                choice: OnboardingLoginChoice::OpenAi
            }
        ));
    });
}

#[test]
fn login_openai_no_finishes_onboarding_with_login_hint() {
    use crate::tui::OnboardingLoginChoice;
    with_temp_jcode_home(|| {
        let mut app = create_test_app();
        app.onboarding_flow = None;
        app.begin_onboarding_flow_at_login();
        if let Some(flow) = app.onboarding_flow.as_mut() {
            flow.phase = OnboardingPhase::LoginOpenAi {
                choice: OnboardingLoginChoice::OpenAi,
            };
        }
        assert!(app.inline_interactive_state.is_none());
        let before = app.display_messages().len();
        // 'n' (or 's' / Skip) exits onboarding straight to the normal screen
        // and tells the user to run /login when ready.
        assert!(app.handle_onboarding_continue_prompt_key(KeyCode::Char('n')));
        assert!(app.inline_interactive_state.is_none());
        assert!(app.onboarding_phase().is_none());
        assert!(!app.onboarding_flow_active());
        let messages = app.display_messages();
        assert_eq!(messages.len(), before + 1, "exactly one guidance message");
        assert!(
            messages.last().unwrap().content.contains("/login"),
            "guidance message should mention /login: {:?}",
            messages.last().unwrap().content
        );
    });
}

#[test]
fn login_openai_arrows_cycle_four_choices_and_api_key_launches_auto_detect() {
    use crate::tui::OnboardingLoginChoice;
    with_temp_jcode_home(|| {
        let mut app = create_test_app();
        app.onboarding_flow = None;
        app.begin_onboarding_flow_at_login();
        if let Some(flow) = app.onboarding_flow.as_mut() {
            flow.phase = OnboardingPhase::LoginOpenAi {
                choice: OnboardingLoginChoice::OpenAi,
            };
        }
        // Right steps OpenAI -> Claude -> API key -> Skip -> OpenAI.
        assert!(app.handle_onboarding_continue_prompt_key(KeyCode::Right));
        assert!(matches!(
            app.onboarding_phase(),
            Some(OnboardingPhase::LoginOpenAi {
                choice: OnboardingLoginChoice::Claude
            })
        ));
        assert!(app.handle_onboarding_continue_prompt_key(KeyCode::Right));
        assert!(matches!(
            app.onboarding_phase(),
            Some(OnboardingPhase::LoginOpenAi {
                choice: OnboardingLoginChoice::ApiKey
            })
        ));
        assert!(app.handle_onboarding_continue_prompt_key(KeyCode::Right));
        assert!(matches!(
            app.onboarding_phase(),
            Some(OnboardingPhase::LoginOpenAi {
                choice: OnboardingLoginChoice::Skip
            })
        ));
        assert!(app.handle_onboarding_continue_prompt_key(KeyCode::Left));
        assert!(matches!(
            app.onboarding_phase(),
            Some(OnboardingPhase::LoginOpenAi {
                choice: OnboardingLoginChoice::ApiKey
            })
        ));
        assert!(app.inline_interactive_state.is_none());

        // Pressing Enter on API key launches the paste-any-API-key flow and
        // yields the welcome screen takeover so the prompt + masked input show.
        assert!(app.handle_onboarding_continue_prompt_key(KeyCode::Enter));
        assert!(matches!(
            app.pending_login,
            Some(crate::tui::app::PendingLogin::AutoApiKey)
        ));
        assert!(app.login_input_is_secret());
        assert!(!app.onboarding_welcome_active());
    });
}

#[test]
fn import_review_decision_timer_counts_down_and_times_out() {
    use crate::external_auth::ExternalAuthReviewCandidate;
    use crate::tui::app::onboarding_flow::{DECISION_TIMEOUT, ImportReview};

    let mut review = ImportReview::new(vec![ExternalAuthReviewCandidate::fixture(
        "Cursor", "Cursor",
    )])
    .unwrap();
    // Fresh review: a full timeout's worth of seconds remain and it hasn't
    // timed out yet.
    assert!(review.seconds_remaining() <= DECISION_TIMEOUT.as_secs());
    assert!(!review.timed_out());
    // Force the clock past the timeout.
    review.shown_at =
        std::time::Instant::now() - (DECISION_TIMEOUT + std::time::Duration::from_secs(1));
    assert_eq!(review.seconds_remaining(), 0);
    assert!(review.timed_out());
}

#[test]
fn login_phase_enter_opens_login_picker() {
    with_temp_jcode_home(|| {
        let mut app = create_test_app();
        app.onboarding_flow = None;
        app.begin_onboarding_flow_at_login();
        // Force the no-detected-imports case so this test exercises the manual
        // login fallback regardless of any external logins on the host. (The
        // import walkthrough has its own dedicated tests.)
        if let Some(flow) = app.onboarding_flow.as_mut() {
            flow.phase = OnboardingPhase::Login { import: None };
        }
        assert!(app.inline_interactive_state.is_none());
        // Enter from the welcome screen opens the interactive login picker.
        assert!(app.handle_onboarding_continue_prompt_key(KeyCode::Enter));
        assert!(app.inline_interactive_state.is_some());
        // The picker owns Enter and Esc while open. Closing it leaves onboarding active.
        assert!(!app.onboarding_welcome_active());
        let phase = app.onboarding_phase().cloned();
        assert!(!app.handle_onboarding_continue_prompt_key(KeyCode::Enter));
        assert!(!app.handle_onboarding_continue_prompt_key(KeyCode::Esc));
        app.handle_key(KeyCode::Esc, KeyModifiers::NONE).unwrap();
        assert!(app.inline_interactive_state.is_none());
        assert!(app.onboarding_welcome_active());
        assert_eq!(app.onboarding_phase(), phase.as_ref());
    });
}

#[test]
fn pending_login_entry_is_not_intercepted_by_onboarding_login_phase() {
    // Regression for the OpenRouter (and any API-key provider) login loop:
    // after selecting a provider during onboarding, the Login phase stays
    // active while the user types their API key. Pressing Enter to submit the
    // key must NOT be intercepted by the onboarding welcome-screen handler
    // (which would re-open the provider picker), and key characters must not be
    // swallowed as Yes/No navigation.
    with_temp_jcode_home(|| {
        let mut app = create_test_app();
        app.onboarding_flow = None;
        app.begin_onboarding_flow_at_login();
        if let Some(flow) = app.onboarding_flow.as_mut() {
            flow.phase = OnboardingPhase::Login { import: None };
        }
        // Simulate having chosen OpenRouter: the picker closed and a pending
        // API-key login prompt is now active.
        app.inline_interactive_state = None;
        app.start_login_provider(
            crate::provider_catalog::resolve_login_provider("openrouter").unwrap(),
        );
        assert!(app.pending_login.is_some());
        assert!(app.inline_interactive_state.is_none());

        // Enter must fall through to the normal input/pending-login handler
        // instead of re-opening the provider picker.
        assert!(!app.handle_onboarding_continue_prompt_key(KeyCode::Enter));
        assert!(!app.handle_onboarding_continue_prompt_key(KeyCode::Esc));
        assert!(app.inline_interactive_state.is_none());
        // Letters that double as Yes/No navigation must also fall through.
        assert!(!app.handle_onboarding_continue_prompt_key(KeyCode::Char('y')));
        assert!(!app.handle_onboarding_continue_prompt_key(KeyCode::Char('n')));
    });
}

#[test]
fn openrouter_key_typed_through_full_key_path_does_not_reopen_picker() {
    // End-to-end regression for the OpenRouter login loop, driven through the
    // real production key dispatch (`handle_key`) instead of calling the
    // onboarding helper directly. This reproduces exactly what the user does:
    // they are mid-onboarding (Login phase still active), a pending API-key
    // login prompt is showing, and they type a key like "sk-or-..." then press
    // Enter. Before the fix, the onboarding welcome handler intercepted the
    // typed characters (y/n/h/l/j/k as Yes/No nav) and Enter (re-opening the
    // provider picker), creating the infinite loop. Now every keystroke must
    // flow to the input buffer and Enter must submit the key.
    use crossterm::event::{KeyCode, KeyModifiers};

    with_temp_jcode_home(|| {
        let mut app = create_test_app();
        app.onboarding_flow = None;
        app.begin_onboarding_flow_at_login();
        if let Some(flow) = app.onboarding_flow.as_mut() {
            flow.phase = OnboardingPhase::Login { import: None };
        }
        // Simulate having chosen OpenRouter from the picker: the picker is closed
        // and a pending API-key login prompt is active.
        app.inline_interactive_state = None;
        app.start_login_provider(
            crate::provider_catalog::resolve_login_provider("openrouter").unwrap(),
        );
        assert!(app.pending_login.is_some());
        assert!(app.inline_interactive_state.is_none());

        // Type a fake key. It deliberately contains characters that doubled as
        // Yes/No navigation in the buggy code path (k, n, l, y) to prove they
        // are no longer swallowed.
        let key = "sk-or-key-no-loop";
        for ch in key.chars() {
            app.handle_key(KeyCode::Char(ch), KeyModifiers::NONE)
                .unwrap();
            // The picker must never re-open while typing.
            assert!(
                app.inline_interactive_state.is_none(),
                "picker re-opened while typing '{ch}'"
            );
        }
        assert_eq!(
            app.input, key,
            "every typed character must reach the input buffer"
        );

        // Pressing Enter submits the key to the pending-login handler instead of
        // re-opening the provider picker (the old loop).
        app.handle_key(KeyCode::Enter, KeyModifiers::NONE).unwrap();
        assert!(
            app.pending_login.is_none(),
            "Enter must consume the pending login, not bounce back to the picker"
        );
        assert!(
            app.inline_interactive_state.is_none(),
            "Enter must not re-open the provider picker"
        );
        assert!(
            app.input.is_empty(),
            "input buffer should clear after submit"
        );

        // Crucially: the key must actually be *persisted*, not just "not loop".
        // It is written to $JCODE_HOME/config/jcode/openrouter.env, which is
        // where the provider resolves it from at request time. It must not be
        // copied into the process env, where it would shadow later edits of the
        // file and leak into child processes (#1386).
        let env_file = crate::storage::app_config_dir()
            .unwrap()
            .join("openrouter.env");
        let contents = std::fs::read_to_string(&env_file)
            .unwrap_or_else(|e| panic!("openrouter.env should exist at {env_file:?}: {e}"));
        assert!(
            contents.contains(&format!("OPENROUTER_API_KEY={key}")),
            "saved env file must contain the typed key, got:\n{contents}"
        );
        assert_eq!(
            crate::provider_catalog::load_api_key_from_env_or_config(
                "OPENROUTER_API_KEY",
                "openrouter.env"
            )
            .as_deref(),
            Some(key),
            "the saved key must be immediately resolvable for authentication"
        );
        assert!(
            jcode_env::var_os("OPENROUTER_API_KEY").is_none(),
            "the key must not be copied into the process env (#1386)"
        );
    });
}
