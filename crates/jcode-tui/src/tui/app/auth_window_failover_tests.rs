use super::*;
use crate::protocol::{Request, ServerEvent};
use tokio::io::AsyncBufReadExt;

fn command(app: &mut App, command: &str) {
    assert!(crate::tui::app::auth::auth_account_commands::handle_auth_command(app, command));
}

#[test]
fn standalone_policy_commands_save_and_update_the_live_provider_without_touching_billing() {
    let _home = TestHome::new();
    let provider = Arc::new(WindowAccount::default());
    provider.1.store(true, std::sync::atomic::Ordering::Release);
    let mut app = crate::tui::app::tests::create_test_app();
    app.provider = provider.clone();
    app.provider_session_id = Some("keep-api-conversation".into());
    app.session.route_api_method = Some("openai-api".into());
    let route = app.session.route_api_method.clone();
    for (input, expected) in [
        ("/account failover off", Some(false)),
        ("/accounts failover on", Some(true)),
        ("/account failover default", None),
        ("/account failover status", None),
        ("/account failover invalid", None),
    ] {
        command(&mut app, input);
        assert_eq!(app.session.account_failover, expected);
        assert_eq!(provider.account_failover(), expected);
        assert_eq!(
            crate::session::Session::load(&app.session.id)
                .unwrap()
                .account_failover,
            expected
        );
        assert_eq!(
            app.provider_session_id.as_deref(),
            Some("keep-api-conversation")
        );
        assert_eq!(app.session.route_api_method, route);
        assert_eq!(
            provider.active_resolved_credential(),
            Some(jcode_provider_core::ResolvedCredential::ApiKey)
        );
    }
}

#[test]
fn remote_policy_command_is_host_owned_and_only_correlated_metadata_changes_the_window() {
    let _home = TestHome::new();
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    for (input, action, policy, enabled) in [
        ("/account failover off", "off", Some(false), false),
        ("/account failover on", "on", Some(true), true),
        ("/accounts failover default", "default", None, false),
        ("/accounts failover status", "status", None, true),
    ] {
        for control in [
            "valid",
            "model",
            "generation",
            "session",
            "superseded",
            "failed",
        ] {
            let mut app = crate::tui::app::tests::create_test_app();
            app.is_remote = true;
            app.remote_session_id = Some("host-window".into());
            app.remote_provider_model = Some("host-model".into());
            app.remote_provider_name = Some("OpenAI".into());
            app.remote_resolved_credential = Some(jcode_provider_core::ResolvedCredential::Oauth);
            app.session.account_failover = Some(true);
            app.is_processing = true;
            app.current_message_id = Some(999);
            app.input = "keep draft".into();
            runtime.block_on(async {
                let mut remote = crate::tui::backend::RemoteConnection::dummy();
                let peer = remote.take_dummy_peer().unwrap();
                let (reader, _writer) = peer.into_split(); let mut reader=tokio::io::BufReader::new(reader);
                assert!(crate::tui::app::auth::auth_account_commands::handle_account_command_remote(&mut app, input, &mut remote).await.unwrap());
                assert_eq!(app.session.account_failover, Some(true), "sending is not acknowledgement");
                let mut line=String::new(); reader.read_line(&mut line).await.unwrap();
                let request: Request=serde_json::from_str(&line).unwrap();
                let Request::RuntimeCommand {id, command, args} = request else {panic!("host control required")};
                assert_eq!(command,"ssh_account"); assert_eq!(args,["failover",action]);
                let mut snapshot = super::snapshots::snapshot();
                snapshot.account_failover=policy; snapshot.account_failover_enabled=Some(enabled);
                let reply=|id| ServerEvent::RuntimeCommandResult {id, command:"ssh_account".into(), message:"Host policy applied".into(), data:serde_json::json!({"operation":"failover","policy_changed":action!="status", "account_window":snapshot})};
                app.handle_server_event(reply(id+100), &mut remote);
                assert_eq!(app.session.account_failover,Some(true));
                match control {
                    "model" => {app.remote_provider_model=Some("newer-model".into()); app.session.route_api_method=Some("keep-newer-route".into());},
                    "generation" => app.account_selection_changed(),
                    "session" => app.remote_session_id=Some("another-session".into()),
                    "superseded" => app.expect_window_policy(id+50, "host-window".into()),
                    "failed" => {app.handle_server_event(ServerEvent::Error {id,message:"host rejected change".into(),retry_after_secs:None},&mut remote);},
                    _ => {},
                }
                app.handle_server_event(reply(id), &mut remote);
                let applied=matches!(control,"valid"|"model"|"generation");
                assert_eq!(app.session.account_failover,if applied {policy} else {Some(true)},"{control} {action}");
                if applied {
                    assert_eq!(app.window_allows_account_failover_to("openai-oauth@host-next:host-model"),enabled);
                    assert!(app.window_allows_account_failover_to("claude-oauth@host-next:host-model"));
                }
                if control=="model" {assert_eq!(app.remote_provider_model.as_deref(),Some("newer-model")); assert_eq!(app.session.route_api_method.as_deref(),Some("keep-newer-route"));}
                assert!(app.is_processing); assert_eq!(app.current_message_id,Some(999)); assert_eq!(app.input,"keep draft");
            });
        }
    }
}

#[test]
fn disabling_window_policy_cancels_an_armed_countdown_and_restores_its_payload() {
    let _home = TestHome::new();
    let provider = Arc::new(WindowAccount::default());
    let mut app = crate::tui::app::tests::create_test_app();
    app.provider = provider;
    let prompt = crate::provider::ProviderFailoverPrompt {
        from_provider: "openai".into(),
        from_label: "current".into(),
        to_provider: "untrusted-display-label".into(),
        to_label: "next".into(),
        target_route: Some("openai-oauth@next:gpt-5.4".into()),
        reason: "quota exhausted".into(),
        estimated_input_chars: 3,
        estimated_input_tokens: 1,
    };
    app.pending_provider_failover = Some(crate::tui::app::PendingProviderFailover {
        prompt,
        deadline: std::time::Instant::now(),
        remote_resend: Some(crate::tui::app::FallbackResendPayload {
            retry_attempts: 0,
            content: "held prompt".into(),
            raw_input: Some("held prompt".into()),
            images: vec![],
            is_system: false,
            auto_retry: false,
            system_reminder: None,
        }),
    });
    app.session.account_failover = Some(false);
    assert!(app.maybe_progress_provider_failover_countdown());
    assert!(app.pending_provider_failover.is_none());
    assert!(app.pending_automatic_failover_route.is_none());
    assert!(app.pending_automatic_failover_request_id.is_none());
    assert!(app.input.contains("held prompt"));
    assert!(!app.pending_turn);
}
