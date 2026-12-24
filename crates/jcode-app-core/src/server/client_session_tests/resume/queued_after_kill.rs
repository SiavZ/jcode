// Purpose: Prove a message queued behind a busy session survives a daemon kill, runs once, and that a dead Claude Code wake is shown.
// Invariants: Each daemon ends without a clean close, as after SIGKILL, so only what is on disk reaches the next one.
use super::*;
use crate::server::queue_soft_interrupt_for_session;
use jcode_agent_runtime::SoftInterruptSource;

const DONE: &str = "Background task bg-7 finished: tests pass";

/// Park a turn, queue `text` behind it, then kill the daemon.
fn park_then_queue(cli: &Arc<Cli>, text: String) -> String {
    let id = idle_session();
    daemon(cli, move |server| async move {
        let mut client = Client::connect(&server, &id, &[]).await;
        client.until(attached).await;
        let deploy = "deploy the release";
        assert!(run_live_turn_if_idle(&id, deploy, None, &server.sessions, context(&server)).await);
        client.until(parked).await;
        assert!(
            queue_soft_interrupt_for_session(
                &id,
                text,
                false,
                SoftInterruptSource::BackgroundTask,
                &server.soft_interrupt_queues,
                &server.sessions,
            )
            .await
        );
        id
    })
}

/// Attach to a new daemon for `time`, and return the notices the client reads.
fn restart(cli: &Arc<Cli>, id: &str, time: Duration) -> Vec<String> {
    let id = id.to_string();
    daemon(&cli.restarted(), move |server| async move {
        let mut client = Client::connect(&server, &id, &[]).await;
        let notices = StdMutex::new(Vec::new());
        let read = client.until(|event| {
            if let ServerEvent::Notification { message, .. } = event {
                notices.lock().unwrap().push(message.clone());
            }
            false
        });
        assert!(tokio::time::timeout(time, read).await.is_err());
        notices.into_inner().unwrap()
    })
}

fn runs(cli: &Cli, text: &str) -> usize {
    // Every sent text carries a time tag.
    cli.sent().iter().filter(|sent| sent.contains(text)).count()
}

#[test]
fn a_follow_up_queued_behind_a_parked_turn_survives_kills_and_runs_once() {
    let _sandbox = crate::auth::test_sandbox::AuthTestSandbox::new().unwrap();
    let cli = Cli::new("L");
    let id = park_then_queue(&cli, DONE.into());
    // A second kill, before the wait ends.
    restart(&cli, &id, Duration::from_secs(60));
    assert_eq!(cli.sent().len(), 1, "the wait still holds the session");
    let store = crate::storage::jcode_dir()
        .unwrap()
        .join(format!("pending-soft-interrupts/{id}.json"));
    let queued = std::fs::read(&store).expect("the follow-up is on disk");

    restart(&cli, &id, DAY / 2);
    assert_eq!(runs(&cli, "deploy the release"), 2, "limited, then resumed");
    assert_eq!(runs(&cli, DONE), 1, "{:?}", cli.sent());
    assert!(!store.exists(), "a delivered follow-up leaves the disk");

    // A kill after the delivery was saved and before the copy was dropped.
    std::fs::write(&store, queued).unwrap();
    restart(&cli, &id, DAY / 2);
    assert_eq!(cli.sent().len(), 3, "nothing runs twice: {:?}", cli.sent());
}

#[test]
fn a_claude_code_wake_the_restart_cut_off_is_shown_once() {
    let _sandbox = crate::auth::test_sandbox::AuthTestSandbox::new().unwrap();
    let cli = Cli::new("L");
    let id = park_then_queue(&cli, wake());
    let told = [DAY / 2, DAY / 2].map(|time| {
        let notices = restart(&cli, &id, time);
        let unread = |notice: &&String| notice.contains("its result was not read");
        notices.iter().filter(unread).count()
    });
    assert_eq!(told, [1, 0]);
    assert_eq!(runs(&cli, &wake()), 0, "its process is gone");
    assert_eq!(runs(&cli, "deploy the release"), 2);
}
