// Purpose: Change the model while the Claude Code process holds a follow-up nobody has shown yet.
// Invariants: The process stays and its follow-up is shown as it was. The next prompt runs on the new model in the same session.
use super::*;

/// Returns the session launches of the CLI and the text shown after the change.
fn follow_up_after(request: serde_json::Value, refused: bool) -> (Vec<String>, String) {
    let _sandbox = crate::auth::test_sandbox::AuthTestSandbox::new().unwrap();
    let (cli, id) = (FakeCli::new(), idle_session());
    if refused {
        std::fs::write(cli.root.path().join("refuse-model"), "").unwrap();
    }
    let shown = clocked_daemon(move |server| async move {
        let mut bus = Bus::global().subscribe();
        let mut client = terminal(&server, &id).await;
        start_turn(&server, &id, "selfdone").await;
        client.until(done).await;
        let wake = loop {
            if let Ok(BusEvent::ProviderTurnStarted(event)) = bus.recv().await
                && event.session_id == id
            {
                break event;
            }
        };
        client.send(&request.to_string()).await;
        let changed = |event: &_| matches!(event, ServerEvent::ModelChanged { error: None, .. });
        client.until(changed).await;

        let shown = StdMutex::new(String::new());
        let read = |event: &ServerEvent| {
            match event {
                ServerEvent::TextDelta { text } => shown.lock().unwrap().push_str(text),
                ServerEvent::StatusDetail { detail } if detail.contains("follow-up") => {
                    shown.lock().unwrap().push_str(detail)
                }
                _ => {}
            }
            done(event)
        };
        crate::server::background_tasks::dispatch_provider_turn_started(
            &wake,
            &server.sessions,
            &server.soft_interrupt_queues,
            context(&server),
        )
        .await;
        client.until(read).await;
        shown.lock().unwrap().push('|');
        start_turn(&server, &id, "model").await;
        client.until(read).await;
        shown.into_inner().unwrap()
    });
    // A catalog probe is a process of its own and holds no session.
    let argv = cli.read("argv.log");
    let sessions = argv
        .lines()
        .filter(|argv| !argv.contains("--no-session-persistence"));
    (sessions.map(str::to_string).collect(), shown)
}

fn set_model() -> serde_json::Value {
    json!({"type":"set_model","id":9,"model":"claude-code:claude-sonnet-5"})
}

#[test]
fn a_model_change_keeps_the_process_that_holds_a_follow_up() {
    // An editor sends the whole route of the model it picks.
    let route = json!({"type":"set_route","id":9,"selection":{"model":"claude-sonnet-5",
        "runtime_key":{"kind":"claude-code"},"api_method":"claude-code",
        "provider_label":"Claude Code"}});
    for request in [set_model(), route] {
        let (launches, shown) = follow_up_after(request.clone(), false);
        assert_eq!(shown, "continued|model:claude-sonnet-5", "{request}");
        assert_eq!(launches.len(), 1, "{request}: {launches:#?}");
    }
}

/// The CLI refuses the model. It still shows its follow-up, and the prompt
/// after that gets a new process in the same session.
#[test]
fn a_model_the_cli_refuses_waits_for_the_follow_up() {
    let (launches, shown) = follow_up_after(set_model(), true);
    assert_eq!(shown, "continued|model:claude-sonnet-5");
    assert_eq!(launches.len(), 2, "{launches:#?}");
    assert!(launches[1].contains("--resume"), "{launches:#?}");
}
