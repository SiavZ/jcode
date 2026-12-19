// Purpose: Check startup suppression, prior activity, validation results and catalog readiness.
// Invariants: Ignore stale session results and wait for the matching activation or catalog refresh.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/tests/onboarding_flow/startup_validation.rs
// ├── crates/jcode-base/src/bus/payloads.rs
// ├── crates/jcode-storage/src/lib.rs
// ├── crates/jcode-tui-messages/src/message.rs
// ├── crates/jcode-tui/src/tui/app/onboarding_flow.rs
// ├── crates/jcode-tui/src/tui/app/onboarding_flow_control.rs
// ├── crates/jcode-tui/src/tui/app/onboarding_flow_control/readiness.rs
// ├── crates/jcode-tui/src/tui/app/onboarding_flow_control/startup.rs
// ├── crates/jcode-tui/src/tui/app/onboarding_flow_control/validation.rs
// ├── crates/jcode-tui/src/tui/app/state_ui.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_messages.rs
// ├── crates/jcode-tui/src/tui/app/tests/support_failover/part_01.rs
// └── external: std [test]
use super::*;

#[test]
fn startup_check_skips_when_session_already_has_activity() {
    with_temp_jcode_home(|| {
        let mut app = create_test_app();
        app.onboarding_flow = None;
        app.onboarding_startup_checked = false;
        // Simulate a resumed session with a real user message.
        app.push_display_message(DisplayMessage::user("what does this repo do?".to_string()));

        app.maybe_begin_onboarding_flow_on_startup();

        // Settled, non-empty state: guard is committed and no flow starts.
        assert!(app.onboarding_startup_checked);
        assert!(app.onboarding_flow.is_none());
    });
}

#[test]
fn startup_check_ignores_synthetic_scaffolding_messages() {
    with_temp_jcode_home(|| {
        let mut app = create_test_app();
        app.onboarding_flow = None;
        app.onboarding_startup_checked = false;
        // Fresh sessions still carry a synthetic system-reminder (role=user) and
        // assorted system scaffolding. These must not count as real activity.
        app.push_display_message(DisplayMessage::user(
            "<system-reminder>\n# Session Context\nDate: 2026-05-30".to_string(),
        ));
        app.push_display_message(DisplayMessage::system("Switched to model: x".to_string()));

        app.maybe_begin_onboarding_flow_on_startup();

        // The guard must not be tripped by scaffolding alone. In a temp home with
        // no working credentials the flow begins at the in-TUI Login phase (the
        // fresh-install path no longer logs in at the CLI before the TUI).
        // Parallel tests can leak credential env vars (ANTHROPIC_API_KEY etc.),
        // which legitimately routes the fresh install through the credentialed
        // post-login path instead. Either way, the flow must have *started*:
        // scaffolding messages must not be mistaken for real activity.
        assert!(
            !app.display_messages.is_empty(),
            "precondition: scaffolding messages present"
        );
        assert!(app.onboarding_startup_checked);
        assert!(
            app.onboarding_flow_active(),
            "scaffolding-only sessions must still enter first-run onboarding"
        );
    });
}

#[test]
fn startup_check_skips_when_input_is_present() {
    with_temp_jcode_home(|| {
        let mut app = create_test_app();
        app.onboarding_flow = None;
        app.onboarding_startup_checked = false;
        app.input = "restored draft".to_string();

        app.maybe_begin_onboarding_flow_on_startup();

        assert!(app.onboarding_startup_checked);
        assert!(app.onboarding_flow.is_none());
    });
}

#[test]
fn startup_check_is_noop_once_committed() {
    with_temp_jcode_home(|| {
        let mut app = create_test_app();
        app.onboarding_flow = None;
        app.onboarding_startup_checked = true;

        app.maybe_begin_onboarding_flow_on_startup();

        // Already committed: never touches the flow.
        assert!(app.onboarding_flow.is_none());
    });
}

#[test]
fn startup_check_skips_selfdev_canary_session() {
    with_temp_jcode_home(|| {
        let mut app = create_test_app();
        app.onboarding_flow = None;
        app.onboarding_startup_checked = false;
        // Self-dev / canary sessions (e.g. the niri `jcode self-dev` hotkey) take
        // a launch path that never bumps `launch_count`, so without this guard the
        // new-user heuristic would re-onboard on every spawn.
        app.session.is_canary = true;

        app.maybe_begin_onboarding_flow_on_startup();

        assert!(app.onboarding_startup_checked);
        assert!(
            app.onboarding_flow.is_none(),
            "self-dev/canary sessions must never auto-start onboarding"
        );
    });
}

#[test]
fn model_validation_success_appends_single_ready_line() {
    let mut app = create_test_app();
    let session_id = app.session.id.clone();
    let before = app.display_messages().len();

    let consumed = app.handle_onboarding_model_validated(crate::bus::OnboardingModelValidated {
        session_id,
        model_label: "GPT-5.5 (low)".to_string(),
        provider_key: Some("openai".to_string()),
        ok: true,
        detail: None,
    });

    assert!(consumed);
    let messages = app.display_messages();
    assert_eq!(messages.len(), before + 1, "exactly one summary block");
    let line = &messages.last().unwrap().content;
    assert!(
        line.contains("Ready to use"),
        "has a ready section: {line:?}"
    );
    assert!(
        line.contains("GPT-5.5 (low) (default)"),
        "names the default model: {line:?}"
    );
    assert!(
        line.contains('\u{2713}'),
        "marks ready rows with a check: {line:?}"
    );
}

#[test]
fn model_validation_failure_appends_single_warning_line_with_detail() {
    let mut app = create_test_app();
    let session_id = app.session.id.clone();
    let before = app.display_messages().len();

    let consumed = app.handle_onboarding_model_validated(crate::bus::OnboardingModelValidated {
        session_id,
        model_label: "Claude Opus 4.8".to_string(),
        provider_key: Some("anthropic".to_string()),
        ok: false,
        detail: Some("timed out after 30s".to_string()),
    });

    assert!(consumed);
    let messages = app.display_messages();
    assert_eq!(messages.len(), before + 1, "exactly one summary block");
    let line = &messages.last().unwrap().content;
    assert!(
        line.contains("Needs attention"),
        "has an attention section: {line:?}"
    );
    assert!(
        line.contains("Claude Opus 4.8 (default)"),
        "names the default model: {line:?}"
    );
    assert!(
        line.contains("timed out after 30s"),
        "includes detail: {line:?}"
    );
    assert!(line.contains("/model"), "offers a way out: {line:?}");
    assert!(
        line.contains('\u{2715}'),
        "marks attention rows with a cross: {line:?}"
    );
}

#[test]
fn model_validation_auth_failure_offers_login_fix() {
    let mut app = create_test_app();
    let session_id = app.session.id.clone();

    let consumed = app.handle_onboarding_model_validated(crate::bus::OnboardingModelValidated {
        session_id,
        model_label: "Claude Opus 4.8".to_string(),
        provider_key: Some("anthropic".to_string()),
        ok: false,
        detail: Some(
            "Anthropic API error (401 Unauthorized): Invalid authentication credentials"
                .to_string(),
        ),
    });

    assert!(consumed);
    let messages = app.display_messages();
    let line = &messages.last().unwrap().content;
    // Auth failures should point the user at /login to re-authenticate, while
    // still offering /model as an alternative.
    assert!(
        line.contains("/login"),
        "auth failure offers /login: {line:?}"
    );
    assert!(line.contains("/model"), "still offers /model: {line:?}");
}

#[test]
fn model_validation_ignores_stale_session_result() {
    let mut app = create_test_app();
    let before = app.display_messages().len();

    let consumed = app.handle_onboarding_model_validated(crate::bus::OnboardingModelValidated {
        session_id: "some-other-session".to_string(),
        model_label: "GPT-5.5".to_string(),
        provider_key: Some("openai".to_string()),
        ok: true,
        detail: None,
    });

    assert!(!consumed, "stale result is not consumed");
    assert_eq!(
        app.display_messages().len(),
        before,
        "stale result appends nothing"
    );
}

#[test]
fn remote_post_login_validation_waits_for_catalog_refresh() {
    use crate::tui::app::onboarding_flow::OnboardingPendingValidation;
    with_temp_jcode_home(|| {
        let mut app = create_test_app();
        app.is_remote = true;
        // Simulate the state right after a remote login: a pending validation
        // armed to wait for the catalog generation to advance past 3.
        app.remote_model_catalog_generation = 3;
        app.onboarding_pending_model_validation = Some(
            OnboardingPendingValidation::awaiting_catalog_refresh(app.session.id.clone(), 3),
        );

        // Catalog hasn't refreshed yet (generation unchanged): not ready to fire.
        assert!(!app.onboarding_pending_validation_ready_to_fire());

        // The server pushes the post-login catalog (generation advances): now
        // the validation is ready to fire with the freshly-selected model.
        app.remote_model_catalog_generation = 4;
        assert!(app.onboarding_pending_validation_ready_to_fire());
    });
}

#[test]
fn local_post_import_validation_waits_for_model_activation() {
    use crate::tui::app::onboarding_flow::OnboardingPendingValidation;
    with_temp_jcode_home(|| {
        let mut app = create_test_app();
        app.is_remote = false;
        app.auth_catalog_refresh_pending = true;
        app.onboarding_pending_model_validation = Some(
            OnboardingPendingValidation::awaiting_catalog_refresh(app.session.id.clone(), 0),
        );

        assert!(
            !app.onboarding_pending_validation_ready_to_fire(),
            "Continue must not validate the stale pre-import model"
        );

        app.auth_catalog_refresh_pending = false;
        assert!(
            app.onboarding_pending_validation_ready_to_fire(),
            "validation should start once local provider/model activation finishes"
        );
    });
}

#[test]
fn startup_check_skips_user_with_established_session_history() {
    with_temp_jcode_home(|| {
        // A low/missing launch_count alone must NOT classify someone as a new
        // user when their jcode home has a substantial native session history
        // (e.g. setup_hints.json was reset or lost). Seed >=10 native session
        // files in the temp home.
        let sessions_dir = crate::storage::jcode_dir()
            .expect("jcode dir")
            .join("sessions");
        std::fs::create_dir_all(&sessions_dir).expect("create sessions dir");
        for i in 0..10 {
            std::fs::write(sessions_dir.join(format!("session_test_{i:02}.json")), "{}")
                .expect("write session file");
        }

        let mut app = create_test_app();
        app.onboarding_flow = None;
        app.onboarding_startup_checked = false;

        app.maybe_begin_onboarding_flow_on_startup();

        assert!(app.onboarding_startup_checked);
        assert!(
            app.onboarding_flow.is_none(),
            "established users (many native sessions) must never re-onboard"
        );
    });
}

#[test]
fn startup_check_imported_transcripts_do_not_count_as_history() {
    with_temp_jcode_home(|| {
        // Imported Codex/Claude transcripts exist on genuinely fresh installs
        // that chose to import history; they must not suppress onboarding.
        let sessions_dir = crate::storage::jcode_dir()
            .expect("jcode dir")
            .join("sessions");
        std::fs::create_dir_all(&sessions_dir).expect("create sessions dir");
        for i in 0..20 {
            std::fs::write(
                sessions_dir.join(format!("imported_codex_{i:02}.json")),
                "{}",
            )
            .expect("write imported file");
        }

        let mut app = create_test_app();
        app.onboarding_flow = None;
        app.onboarding_startup_checked = false;

        app.maybe_begin_onboarding_flow_on_startup();

        assert!(app.onboarding_startup_checked);
        assert!(
            app.onboarding_flow.is_some(),
            "imported transcripts alone should still onboard a fresh install"
        );
    });
}
