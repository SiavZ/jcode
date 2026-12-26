// Purpose: Prove a turn whose next request is refused before its stream opens waits again on its saved tool result.
// Invariants: The bash tool, the server driver and the wait are real; only the provider is a fake.
use super::*;

/// The second request is refused before its stream opens. The saved result is
/// the turn's own, so it waits again, and the command runs only once.
#[test]
fn a_refused_request_after_a_saved_result_waits_again() {
    let _sandbox = crate::auth::test_sandbox::AuthTestSandbox::new().unwrap();
    let provider = Native::new("claude-code", "MR");
    let id = idle_session();
    let waits = real_daemon(&provider, move |server| async move {
        let mut client = start_native(&server, &id).await;
        let mut waits = Vec::new();
        for _ in 0..2 {
            let resumes = StdMutex::new(false);
            let limited = client.until(|event| match event {
                ServerEvent::Error { server_resumes, .. } => {
                    *resumes.lock().unwrap() = *server_resumes;
                    true
                }
                _ => false,
            });
            let limited = tokio::time::timeout(Duration::from_secs(120), limited).await;
            limited.expect("the limit is told");
            waits.push(resumes.into_inner().unwrap());
            // Stands in for the reset, two hours of real time away.
            let agent = server.sessions.read().await[&id].clone();
            let agent = agent.lock().await;
            usage_limit_resume::resume_after_account_change(&agent, "claude-code", None);
        }
        let answer = client.until(|event| matches!(event, ServerEvent::TextDelta { .. }));
        let answer = tokio::time::timeout(Duration::from_secs(120), answer).await;
        answer.expect("the turn goes on");
        std::mem::forget(client);
        waits
    });
    assert_eq!(waits, [true, true]);
    assert_eq!((provider.calls(), provider.effects()), (3, 1));
}
