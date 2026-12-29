// Purpose: Change the model, the account or the agent profile while a limited follow-up waits through a daemon restart.
// Invariants: Whatever changed, the follow-up goes on once and the user sees no error. Its own prompt never runs again.
use super::*;

fn configure_accounts(cli: &FakeCli) {
    let other = cli.root.path().join("personal");
    let path = crate::storage::jcode_dir().unwrap().join("config.toml");
    let accounts = format!(
        "[[provider.claude_code.instances]]\nid = 'default'\n\
         [[provider.claude_code.instances]]\nid = 'personal'\nhome = '{}'\n",
        other.display()
    );
    let config = std::fs::read_to_string(&path).unwrap() + &accounts;
    std::fs::write(path, config).unwrap();
    crate::config::Config::invalidate_cache();
}

fn restored_beside(change: &str) {
    let _sandbox = crate::auth::test_sandbox::AuthTestSandbox::new().unwrap();
    let (cli, id) = (FakeCli::new(), idle_session());
    configure_accounts(&cli);
    if change == "profile" {
        let mut session = Session::load(&id).unwrap();
        session.agent_profile = Some(crate::agent_profile::AgentProfile {
            name: "tester".into(),
            instructions: "Be brief.".into(),
            instruction_sources: Vec::new(),
        });
        session.save().unwrap();
    }
    let session = id.clone();
    clocked_daemon(move |server| async move {
        let mut bus = Bus::global().subscribe();
        let (mut client, wakes) = (terminal(&server, &session).await, StdMutex::default());
        start_turn(&server, &session, "selflimit").await;
        tokio::select! {
            _ = client.until(parked) => {}
            () = deliver_wakes(&server, &session, &mut bus, &wakes) => {}
        }
    });
    overdue(&id, 1);
    let request = match change {
        "model" => json!({"type":"set_model","id":9,"model":"claude-code:claude-sonnet-5"}),
        "account" => json!({"type":"set_session_account","id":9,"provider":"claude-code",
            "label":"personal"}),
        _ => json!({"type":"ping","id":9}),
    };
    let errors = clocked_daemon(move |server| async move {
        let mut client = terminal(&server, &id).await;
        client.send(&request.to_string()).await;
        told(&mut client, time_for_a_retry()).await.1
    });
    let ended: Vec<_> = errors.iter().filter(|(_, _, resumes)| !resumes).collect();
    let sent = cli.prompts();
    assert!(ended.is_empty(), "{change}: {ended:?}");
    assert_eq!(sent.len(), 2, "{change}: {sent:?}");
    let goes_on = ["its notification is above", "was replaced by this new one"];
    let asked = goes_on.map(|text| cli.delivered(text));
    assert_eq!(asked.iter().sum::<usize>(), 1, "{change}: {sent:?}");
}

#[test]
fn a_restored_follow_up_goes_on_after_a_model_change() {
    restored_beside("model");
}

#[test]
fn a_restored_follow_up_goes_on_after_an_account_change() {
    restored_beside("account");
}

/// The restart alone resets the provider session of an agent with a profile.
#[test]
fn a_restored_follow_up_goes_on_in_a_session_with_a_profile() {
    restored_beside("profile");
}

/// Only the native session changes. The first request is longer than the
/// transcript budget, so a context copy cannot satisfy the delivery check.
fn unread_after_switch(structured: bool) {
    let _sandbox = crate::auth::test_sandbox::AuthTestSandbox::new().unwrap();
    let (cli, id) = (FakeCli::new(), idle_session());
    configure_accounts(&cli);
    let fake = cli.clone();
    let request = format!("text MOVE {} END", "x".repeat(30333));
    let input = request.clone();
    clocked_daemon(move |server| async move {
        let mut client = idle(&server, &fake, &id).await;
        fake.hang(ALL);
        start_turn(&server, &id, &input).await;
        fake.time_out(ALL).await;
        client
            .until(|e| {
                matches!(
                    e,
                    ServerEvent::TurnStopped { .. } | ServerEvent::Error { .. }
                )
            })
            .await;
        assert!(Session::claude_unread_path(&id).unwrap().exists());
        if structured {
            client.send(&json!({"type":"set_route","id":9,"selection":{
                "model":"claude-sonnet-5@20270708","runtime_key":{"kind":"claude-code","instance":"personal"},
                "api_method":"claude-code:personal","provider_label":"Claude Code"}}).to_string()).await;
            client
                .until(|e| matches!(e, ServerEvent::ModelChanged { error: None, .. }))
                .await;
        } else {
            client
                .send(
                    &json!({"type":"set_session_account","id":9,
                "provider":"claude-code","label":"personal"})
                    .to_string(),
                )
                .await;
            client
                .until(|e| matches!(e, ServerEvent::Done { id: 9 }))
                .await;
        }
        for prompt in ["text unrelated", "text last"] {
            start_turn(&server, &id, prompt).await;
            client.until(done).await;
        }
    });
    let sent = cli.prompts();
    assert_eq!(sent.len(), 3);
    assert_eq!(cli.delivered(&request), 1);
    assert!(sent[1].1.contains(&format!(r"{request}\n\ntext unrelated")));
    let argv = cli.read("argv.log");
    let last = argv
        .lines()
        .rfind(|row| row.contains("--session-id=") || row.contains("--resume="))
        .unwrap();
    assert!(last.contains("--session-id="), "{last}");
}

#[test]
fn unread_survives_manual_account_change() {
    unread_after_switch(false);
}

#[test]
fn unread_survives_structured_account_change() {
    unread_after_switch(true);
}

/// A Stop after launch failure must commit history even when no active
/// foreground task remains to run the usual cancellation cleanup.
#[test]
fn idle_stop_after_launch_failure_commits_the_boundary() {
    stop_after_failure(false);
}

#[test]
fn retry_stale_and_shared_close_preserve_input_until_stop() {
    stop_after_failure(true);
}

fn stop_after_failure(check_guards: bool) {
    let _sandbox = crate::auth::test_sandbox::AuthTestSandbox::new().unwrap();
    let (cli, id) = (FakeCli::new(), idle_session());
    let fake = cli.clone();
    let session = id.clone();
    clocked_daemon(move |server| async move {
        let mut client = idle(&server, &fake, &session).await;
        fake.hang(ALL);
        start_turn(&server, &session, "text abandoned").await;
        fake.time_out(ALL).await;
        client
            .until(|e| {
                matches!(
                    e,
                    ServerEvent::TurnStopped { .. } | ServerEvent::Error { .. }
                )
            })
            .await;
        let proof = Session::claude_unread_path(&session).unwrap();
        assert!(proof.exists());
        if check_guards {
            let other = terminal(&server, &session).await;
            for request in [
                json!({"type":"cancel", "id":10, "turn":{"runtime_generation":"old", "turn_id":1}}),
                json!({"type":"cancel", "id":10, "close":session}),
                json!({"type":"cancel", "id":10, "retry":true}),
            ] {
                client.send(&request.to_string()).await;
                if request["retry"] == true {
                    client
                        .until(|e| matches!(e, ServerEvent::Interrupted))
                        .await;
                }
                client
                    .send(&json!({"type":"ping", "id":11}).to_string())
                    .await;
                client
                    .until(|e| matches!(e, ServerEvent::Pong { .. }))
                    .await;
                assert!(proof.exists(), "{request}");
            }
            drop(other);
        }
        client
            .send(&json!({"type":"cancel", "id":12}).to_string())
            .await;
        client
            .until(|e| matches!(e, ServerEvent::Ack { id: 12 }))
            .await;
        client
            .until(|e| matches!(e, ServerEvent::Interrupted))
            .await;
        assert!(
            !proof.exists(),
            "proof still present after Stop, observer {:?}",
            server
                .sessions
                .turn_observer(&session)
                .map(|o| o.snapshot())
        );
    });
    let saved = Session::load(&id).unwrap();
    assert_eq!(
        saved.retained_through.as_ref(),
        saved.messages.last().map(|m| &m.id)
    );
    assert!(!Session::claude_unread_path(&id).unwrap().exists());
    clocked_daemon(move |server| async move {
        let mut client = terminal(&server, &id).await;
        start_turn(&server, &id, "text unrelated").await;
        client.until(done).await;
    });
    assert_eq!(cli.delivered("unrelated"), 1);
    let sent = cli.prompts();
    assert!(
        !sent
            .last()
            .unwrap()
            .1
            .rsplit("</previous_conversation>")
            .next()
            .unwrap()
            .contains("abandoned")
    );
}
