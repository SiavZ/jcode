// Purpose: Check when a session goes back to its assigned account.
// Invariants: Leaving a backup never ends work its process still runs or holds.
use super::*;

/// Once the assigned account reset, the session goes back to it, but not while
/// the backup's CLI process still runs background work or holds the follow-up
/// this turn shows: leaving would end it.
#[tokio::test]
async fn a_reset_account_is_taken_back_only_when_the_backup_is_idle() {
    let _sandbox = crate::auth::test_sandbox::AuthTestSandbox::new().unwrap();
    let provider = ClaudeCodeInstances {
        instance: Arc::new(StdMutex::new("backup".into())),
        ids: ["default", "backup"],
        spent: "none",
        before_limit: BeforeLimit::Nothing,
        calls: Default::default(),
        home: Default::default(),
        task: Arc::new(StdMutex::new(Some(running_task()))),
    };
    let provider_dyn: Arc<dyn Provider> = Arc::new(provider.clone());
    let registry = crate::tool::Registry::new(Arc::clone(&provider_dyn)).await;
    let mut session =
        crate::session::Session::create_with_id("session_cc_return_home".into(), None, None);
    let home = crate::provider::AccountPin::new("default", None);
    session.route_api_method = Some("claude-code:backup".into());
    session
        .account_failover_home
        .insert("claude-code".into(), home.clone());
    let agent = Arc::new(Mutex::new(Agent::new_with_session(
        provider_dyn,
        registry,
        session,
        None,
    )));
    *provider.home.lock().unwrap() = Some(home);
    let wake = format!("{} (wake t1)", jcode_message_types::PROVIDER_WAKE_MESSAGE);
    for (text, reminder) in [("hello", None), (&wake, Some(QUEUED)), ("hello", None)] {
        let (tx, _rx) = mpsc::unbounded_channel();
        let reminder = reminder.map(String::from);
        process_message_with_server_failover(agent.clone(), text, vec![], reminder, tx, true)
            .await
            .unwrap();
        *provider.task.lock().unwrap() = None;
    }
    assert_eq!(
        *provider.calls.lock().unwrap(),
        ["backup", "backup", "default"]
    );
    let agent = agent.lock().await;
    assert_eq!(
        agent.session_for_split().route_api_method.as_deref(),
        Some("claude-code"),
        "a restart restores the account the session is back on"
    );
}
