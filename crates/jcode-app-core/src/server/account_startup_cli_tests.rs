// Purpose: Exercise completion verification, reconnect, cancellation and revocation during Claude CLI activation.
// Invariants: Activate only a captured Claude route eligible for CLI login and reject a changed completion source.
// Outbound module/file tree:
// crates/jcode-app-core/src/server/account_startup_cli_tests.rs
// ├── crates/jcode-app-core/src/agent.rs
// ├── crates/jcode-app-core/src/server/account_startup.rs
// ├── crates/jcode-app-core/src/server/account_startup/capture.rs
// ├── crates/jcode-app-core/src/server/account_startup_choice.rs
// ├── crates/jcode-app-core/src/server/account_startup_control.rs
// ├── crates/jcode-app-core/src/server/account_startup_tests.rs
// ├── crates/jcode-app-core/src/server/session_manager.rs
// ├── crates/jcode-app-core/src/tool/mod.rs
// ├── crates/jcode-base/src/auth/account_pins.rs
// ├── crates/jcode-base/src/auth/claude.rs
// ├── crates/jcode-base/src/auth/claude_cli_completion.rs
// ├── crates/jcode-base/src/config.rs
// ├── crates/jcode-base/src/protocol.rs
// ├── crates/jcode-base/src/session.rs
// ├── crates/jcode-base/src/storage.rs
// ├── external: serde_json [test]
// ├── external: std [test]
// └── external: tokio [test]
//! Regress CLI completion acknowledgement, cancellation and original route ownership.
use super::*;
use auth::claude_cli_completion::{self as completion, LoginFlow, LoginSource};

fn completed() -> (LoginFlow, String, String) {
    let label = saved(Family::Claude, "cli-completed", "offline-cli");
    let source = auth::claude::ExternalClaudeAuthSource::ClaudeCode
        .path()
        .unwrap();
    std::fs::create_dir_all(source.parent().unwrap()).unwrap();
    crate::storage::write_json_secret(&source, &serde_json::json!({"claudeAiOauth": {"accessToken": "offline-cli", "refreshToken": "offline-cli-refresh", "expiresAt": 4_102_444_800_000_i64}})).unwrap();
    crate::config::Config::allow_external_auth_source_for_path(
        auth::claude::CLAUDE_CODE_AUTH_SOURCE_ID,
        &source,
    )
    .unwrap();
    let credentials = auth::claude::load_claude_code_credentials().unwrap();
    let completed = completion::capture(&credentials, LoginSource::File(source), None).unwrap();
    assert_eq!(completed.saved_account.as_deref(), Some(label.as_str()));
    let fingerprint = completed.fingerprint.clone();
    let flow = LoginFlow::new().unwrap();
    let attempt = completion::claim(&flow.path).unwrap();
    completion::finish(&flow.path, &attempt, Some(completed)).unwrap();
    (flow, fingerprint, label)
}
fn cli_input(attempt: &str, session: &str) -> StartupAccountRequest {
    let mut input = input(vec![], Some(session.into()));
    input.attempt = attempt.into();
    input
}
fn capture_cli(
    input: &StartupAccountRequest,
    sessions: &SessionAgents,
    agent: &Agent,
    binding: &mut Option<Prepared>,
    connection: &str,
    resume: bool,
) -> Result<Arc<Receipt>> {
    let frame = request(input, if resume { "cli-resume" } else { "cli-capture" });
    let receipt = capture(&frame, sessions, Some(agent.provider_handle().as_ref()))?;
    control::bind_cli(
        receipt.clone(),
        binding,
        connection,
        Some(&input.client_instance_id),
        agent.session_id(),
        sessions,
    )?;
    Ok(receipt)
}
async fn register(agent: Agent, sessions: &SessionAgents) -> Arc<Mutex<Agent>> {
    let session = agent.session_id().to_owned();
    let agent = Arc::new(Mutex::new(agent));
    sessions.register_new(session, agent.clone()).await.unwrap();
    agent
}

#[tokio::test]
async fn verified_completion_activates_only_captured_claude_non_api_route() {
    for (family, mode, activates) in [
        (Family::Claude, CredentialMode::Auto, true),
        (Family::Claude, CredentialMode::ApiKey, false),
        (Family::OpenAi, CredentialMode::OAuth, false),
    ] {
        let _home = Home::new();
        let other_label = saved(Family::OpenAi, "cli-other-family", "offline-other");
        let other = auth::account_pins::openai_pin(&other_label).unwrap();
        let provider = Arc::new(Api::new(family, mode));
        provider
            .set_account_pin(Family::OpenAi, Some(other.clone()))
            .unwrap();
        let mut session = crate::session::Session::create(None, None);
        session.account_pins.insert("openai".into(), other.clone());
        let sessions = sessions();
        let agent = register(
            Agent::new_with_session(provider.clone(), Registry::empty(), session, None),
            &sessions,
        )
        .await;
        let mut held = agent.lock().await;
        let model = held.provider_model();
        let flow = LoginFlow::new().unwrap();
        let input = cli_input(&flow.attempt, held.session_id());
        let mut bound = None;
        let receipt = capture_cli(&input, &sessions, &held, &mut bound, "cli", false).unwrap();
        let (finished, fingerprint, label) = completed();
        let completed = finished.result().unwrap().flatten().unwrap();
        let attempt = completion::claim(&flow.path).unwrap();
        completion::finish(&flow.path, &attempt, Some(completed)).unwrap();
        let data =
            choice::apply(&receipt, "cli", &mut held, Some((&flow.path, &fingerprint))).unwrap();
        assert_eq!(data["startup_account"]["applied"], true);
        assert_eq!(held.provider_model(), model);
        assert_eq!(held.account_pins()["openai"], other);
        assert_eq!(
            held.account_pins()
                .get("claude")
                .map(|pin| pin.label.as_str()),
            activates.then_some(label.as_str())
        );
        if !activates {
            assert_eq!(held.provider_handle().credential_mode(), mode);
        }
        let revision = held.user_choice_revision();
        let recovered = capture_cli(&input, &sessions, &held, &mut bound, "cli", true).unwrap();
        assert!(Arc::ptr_eq(&receipt, &recovered));
        assert_eq!(
            choice::acknowledge(&receipt, "cli", &held).unwrap()["startup_account"]["applied"],
            true
        );
        choice::apply(&receipt, "cli", &mut held, Some((&flow.path, &fingerprint))).unwrap();
        assert_eq!(held.user_choice_revision(), revision);
        let model = held.provider_model();
        held.set_model("manual-other").unwrap();
        held.set_model(&model).unwrap();
        assert!(choice::acknowledge(&receipt, "cli", &held).is_err());
        assert!(
            choice::apply(&receipt, "cli", &mut held, Some((&flow.path, &fingerprint))).is_err()
        );
    }
}

#[tokio::test]
async fn reconnect_rebinds_original_receipt_and_missing_receipts_never_recapture() {
    let _home = Home::new();
    let sessions = sessions();
    let agent = register(agent(), &sessions).await;
    let mut held = agent.lock().await;
    let (flow, fingerprint, _) = completed();
    let input = cli_input(&flow.attempt, held.session_id());
    let mut first = None;
    assert!(capture_cli(&input, &sessions, &held, &mut first, "first", true).is_err());
    let receipt = capture_cli(&input, &sessions, &held, &mut first, "first", false).unwrap();
    choice::acknowledge(&receipt, "first", &held).unwrap();
    disconnected(&first);
    let mut second = None;
    capture_cli(&input, &sessions, &held, &mut second, "second", true).unwrap();
    drop(first);
    assert!(
        choice::apply(
            &receipt,
            "first",
            &mut held,
            Some((&flow.path, &fingerprint))
        )
        .is_err()
    );
    choice::apply(
        &receipt,
        "second",
        &mut held,
        Some((&flow.path, &fingerprint)),
    )
    .unwrap();
    let mut changed = input.clone();
    changed.client_instance_id = "other-client".into();
    assert!(capture_cli(&changed, &sessions, &held, &mut second, "second", true).is_err());
    control::retire(&receipt);
    assert!(capture_cli(&input, &sessions, &held, &mut second, "second", true).is_err());
    assert!(capture_cli(&input, &sessions, &held, &mut second, "second", false).is_err());
}

#[tokio::test]
async fn cancellation_or_revocation_while_agent_busy_blocks_queued_activation() {
    for action in ["cancel", "revoke", "manual-aba", "fingerprint"] {
        let _home = Home::new();
        let sessions = sessions();
        let agent = register(
            Agent::new(
                Arc::new(Api::new(Family::Claude, CredentialMode::Auto)),
                Registry::empty(),
            ),
            &sessions,
        )
        .await;
        let mut held = agent.clone().lock_owned().await;
        let (flow, fingerprint, _) = completed();
        let input = cli_input(&flow.attempt, held.session_id());
        let session = held.session_id().to_owned();
        let mut bound = None;
        let receipt = capture_cli(&input, &sessions, &held, &mut bound, "busy", false).unwrap();
        let (tx, mut rx) = mpsc::unbounded_channel();
        let frame = Request::RuntimeCommand {
            id: 20,
            command: "ssh_account".into(),
            args: vec![
                "cli-apply".into(),
                input.attempt.clone(),
                flow.path.to_string_lossy().into_owned(),
                if action == "fingerprint" {
                    "different-result".into()
                } else {
                    fingerprint
                },
            ],
        };
        assert!(control::handle_attached(
            &frame,
            &None,
            &mut bound,
            &sessions,
            &agent,
            "busy",
            Some(&input.client_instance_id),
            &session,
            &tx
        ));
        match action {
            "cancel" => {
                flow.cancel().unwrap();
                let cancel = Request::RuntimeCommand {
                    id: 21,
                    command: "ssh_account".into(),
                    args: vec!["cli-cancel".into(), input.attempt.clone()],
                };
                assert!(control::handle_attached(
                    &cancel,
                    &None,
                    &mut bound,
                    &sessions,
                    &agent,
                    "busy",
                    Some(&input.client_instance_id),
                    &session,
                    &tx
                ));
                assert!(matches!(
                    rx.try_recv().unwrap(),
                    ServerEvent::RuntimeCommandResult { id: 21, .. }
                ));
            }
            "revoke" => {
                let source = auth::claude::ExternalClaudeAuthSource::ClaudeCode
                    .path()
                    .unwrap();
                crate::config::Config::revoke_external_auth_source_for_path(
                    auth::claude::CLAUDE_CODE_AUTH_SOURCE_ID,
                    &source,
                )
                .unwrap();
            }
            "manual-aba" => {
                let model = held.provider_model();
                held.set_model("another-choice").unwrap();
                held.set_model(&model).unwrap();
            }
            "fingerprint" => (),
            _ => unreachable!(),
        }
        drop(held);
        assert!(matches!(
            rx.recv().await,
            Some(ServerEvent::Error { id: 20, .. })
        ));
        let held = agent.lock().await;
        assert!(held.account_pins().is_empty());
        assert_eq!(held.provider_model(), "initial");
        assert!(receipt.state.lock().unwrap().applied.is_none());
    }
}

#[tokio::test]
async fn lost_apply_ack_never_confirms_a_revoked_completion_source() {
    let _home = Home::new();
    let sessions = sessions();
    let agent = register(agent(), &sessions).await;
    let mut held = agent.lock().await;
    let (flow, fingerprint, _) = completed();
    let input = cli_input(&flow.attempt, held.session_id());
    let mut binding = None;
    let receipt = capture_cli(&input, &sessions, &held, &mut binding, "revoke", false).unwrap();
    choice::apply(
        &receipt,
        "revoke",
        &mut held,
        Some((&flow.path, &fingerprint)),
    )
    .unwrap();
    let path = auth::claude::ExternalClaudeAuthSource::ClaudeCode
        .path()
        .unwrap();
    crate::config::Config::revoke_external_auth_source_for_path(
        auth::claude::CLAUDE_CODE_AUTH_SOURCE_ID,
        &path,
    )
    .unwrap();
    assert!(choice::acknowledge(&receipt, "revoke", &held).is_err());
    assert!(
        choice::apply(
            &receipt,
            "revoke",
            &mut held,
            Some((&flow.path, &fingerprint))
        )
        .is_err()
    );
    assert!(held.account_pins().is_empty());
}
