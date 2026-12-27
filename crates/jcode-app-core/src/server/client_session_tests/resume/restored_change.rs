// Purpose: Change the model, the account or the agent profile while a limited follow-up waits through a daemon restart.
// Invariants: Whatever changed, the follow-up goes on once and the user sees no error. Its own prompt never runs again.
use super::*;

fn restored_beside(change: &str) {
    let _sandbox = crate::auth::test_sandbox::AuthTestSandbox::new().unwrap();
    let (cli, id) = (FakeCli::new(), idle_session());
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
