// Purpose: Prove a message queued behind a busy session survives a daemon kill, runs once, and that a dead Claude Code wake is shown.
// Invariants: Each daemon ends without a clean close, as after SIGKILL, so only what is on disk reaches the next one.
use super::*;
use crate::server::queue_soft_interrupt_for_session;
use jcode_agent_runtime::SoftInterruptSource;

const PHONE: &str = "phone: also update the changelog";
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

fn store_of(id: &str) -> std::path::PathBuf {
    let home = crate::storage::jcode_dir().unwrap();
    home.join(format!("pending-soft-interrupts/{id}.json"))
}

/// Send `text` as a phone does while a turn holds the session.
async fn send_from_phone(server: &Server, id: &str, text: &str) {
    use crate::mobile_runner::LocalSessionHost;
    let set_status = async |status: &str| {
        let mut members = server.swarm_state.members.write().await;
        members.get_mut(id).unwrap().status = status.into();
    };
    let phone = crate::server::mobile_local::DaemonSessions {
        provider: server.provider.clone(),
        mcp_pool: Default::default(),
        sessions: server.sessions.clone(),
        soft_interrupt_queues: server.soft_interrupt_queues.clone(),
        swarm: context(server),
    };
    set_status("running").await;
    phone.deliver(id, text).await.unwrap();
    set_status("ready").await;
}

/// Rounds 1 and 3 run a waiting wake through a drain, round 2B from the disk:
/// it must stay on disk until one of the two delivered it, and run once.
#[test]
fn a_wake_that_waits_for_a_brief_holder_is_on_disk_and_runs_once() {
    for killed in [false, true] {
        let _sandbox = crate::auth::test_sandbox::AuthTestSandbox::new().unwrap();
        let cli = Cli::new("");
        let id = idle_session();
        let session = id.clone();
        let queued = daemon(&cli, move |server| async move {
            let mut client = Client::connect(&server, &session, &[]).await;
            client.until(attached).await;
            let agent = server.sessions.read().await[&session].clone();
            let holder = agent.lock().await;
            crate::server::background_tasks::deliver_wake_message(
                &session,
                DONE.into(),
                "test",
                SoftInterruptSource::PeerMessage,
                &server.sessions,
                &server.soft_interrupt_queues,
                context(&server),
                |_| true,
            )
            .await;
            let queued = std::fs::read(store_of(&session)).expect("the wake is on disk");
            if !killed {
                drop(holder);
                pass(Duration::from_secs(60)).await;
            }
            queued
        });
        assert_eq!(runs(&cli, DONE), usize::from(!killed), "the first daemon");
        assert_eq!(store_of(&id).exists(), killed);
        // Attached twice: the restore and the drains must not both run it.
        restart(&cli, &id, DAY / 2);
        restart(&cli, &id, DAY / 2);
        assert_eq!(runs(&cli, DONE), 1, "killed: {killed}, {:?}", cli.sent());
        assert!(!store_of(&id).exists());
        // Killed after the turn saved it and before the copy was dropped.
        std::fs::write(store_of(&id), queued).unwrap();
        restart(&cli, &id, DAY / 2);
        assert_eq!(cli.sent().len(), 1, "{:?}", cli.sent());
    }
}

#[test]
fn a_phone_prompt_the_kill_caught_in_the_queue_runs_once() {
    let _sandbox = crate::auth::test_sandbox::AuthTestSandbox::new().unwrap();
    let cli = Cli::new("");
    let id = idle_session();
    let session = id.clone();
    daemon(&cli, move |server| async move {
        let mut client = Client::connect(&server, &session, &[]).await;
        client.until(attached).await;
        let agent = server.sessions.read().await[&session].clone();
        let _turn = agent.lock().await;
        send_from_phone(&server, &session, PHONE).await;
    });
    assert!(store_of(&id).exists());
    restart(&cli, &id, DAY / 2);
    assert_eq!(runs(&cli, PHONE), 1, "{:?}", cli.sent());
    assert!(!store_of(&id).exists());
    restart(&cli, &id, DAY / 2);
    assert_eq!(cli.sent().len(), 1, "{:?}", cli.sent());
}

#[test]
fn a_phone_prompt_of_an_unloaded_session_runs_once_at_the_next_attach() {
    let _sandbox = crate::auth::test_sandbox::AuthTestSandbox::new().unwrap();
    let cli = Cli::new("");
    let id = idle_session();
    let sent = cli.clone();
    daemon(&cli, move |server| async move {
        let mut client = Client::connect(&server, &id, &[]).await;
        client.until(attached).await;
        let agent = server.sessions.read().await[&id].clone();
        let mut turn = agent.lock_owned().await;
        send_from_phone(&server, &id, PHONE).await;
        // What a disconnect cleanup does, before the waiting message gets the lock.
        crate::server::remove_session_entry(&server.sessions, &id)
            .await
            .unwrap();
        turn.mark_closed();
        drop((turn, client));
        pass(Duration::from_secs(60)).await;
        assert_eq!(runs(&sent, PHONE), 0, "an unloaded session runs nothing");
        assert!(store_of(&id).exists());

        let mut client = Client::connect(&server, &id, &[]).await;
        let prompt = |event: &ServerEvent| matches!(event, ServerEvent::PeerUserMessage { content, .. } if content == PHONE);
        client.until(prompt).await;
        pass(Duration::from_secs(60)).await;
        assert_eq!(runs(&sent, PHONE), 1, "{:?}", sent.sent());
        assert!(!store_of(&id).exists());
    });
}

/// A completion that finished during a reload is kept twice, as a pending
/// completion and in the queue: both are shown, and one of them wakes.
#[test]
fn a_completion_kept_by_a_reload_and_by_the_queue_wakes_once() {
    use crate::bus::{BackgroundTaskCompleted, BackgroundTaskStatus, Bus, BusEvent};
    let _sandbox = crate::auth::test_sandbox::AuthTestSandbox::new().unwrap();
    for queued in [true, false] {
        let cli = Cli::new("");
        let id = idle_session();
        if queued {
            let message = jcode_agent_runtime::SoftInterruptMessage {
                content: DONE.into(),
                images: Vec::new(),
                urgent: false,
                source: SoftInterruptSource::BackgroundTask,
                client_id: None,
            };
            crate::soft_interrupt_store::append(&id, message).unwrap();
        }
        let finished = BackgroundTaskCompleted {
            task_id: "bg-7".into(),
            tool_name: "bash".into(),
            display_name: None,
            session_id: id.clone(),
            status: BackgroundTaskStatus::Completed,
            exit_code: Some(0),
            output_preview: "tests pass".into(),
            output_file: "bg-7.output".into(),
            duration_secs: 1.0,
            notify: true,
            wake: true,
        };
        let pending =
            crate::todo::store::background_task_dir().join("reload-pending-completions.json");
        crate::storage::write_json(&pending, &[finished]).unwrap();
        daemon(&cli, move |server| async move {
            let mut bus = Bus::global().subscribe();
            let mut client = Client::connect(&server, &id, &[]).await;
            client.until(attached).await;
            let finished = async {
                loop {
                    if let Ok(BusEvent::BackgroundTaskCompleted(task)) = bus.recv().await
                        && task.session_id == id
                    {
                        return task;
                    }
                }
            };
            let task = tokio::time::timeout(DAY, finished)
                .await
                .expect("published");
            crate::server::background_tasks::dispatch_background_task_completion(
                &task,
                &server.sessions,
                &server.soft_interrupt_queues,
                &server.swarm_state.members,
                &server.swarm_state.swarms_by_id,
                &server.event_history,
                &server.event_counter,
                &server.swarm_event_tx,
            )
            .await;
            let shown = |event: &ServerEvent| matches!(event, ServerEvent::Notification { message, .. } if message.contains("bg-7"));
            client.until(shown).await;
            pass(DAY / 2).await;
        });
        assert_eq!(runs(&cli, "bg-7"), 1, "queued: {queued}, {:?}", cli.sent());
    }
}

#[test]
fn a_client_that_comes_back_at_once_waits_for_its_old_runtime_to_go() {
    let _sandbox = crate::auth::test_sandbox::AuthTestSandbox::new().unwrap();
    let cli = Cli::new("");
    let id = idle_session();
    daemon(&cli, move |server| async move {
        let mut client = Client::connect(&server, &id, &[]).await;
        client.until(attached).await;
        let old = server.sessions.read().await[&id].clone();
        client.disconnect().await;
        assert!(!server.sessions.read().await.contains_key(&id));
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(100)).await;
            drop(old);
        });
        let mut back = Client::connect(&server, &id, &[]).await;
        back.until(attached).await;
        assert!(server.sessions.read().await.contains_key(&id));
    });
}
