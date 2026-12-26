// Purpose: Prove each queued message keeps its own identity and its disk copy until the transcript holds it.
// Invariants: Pictures tell two messages with one caption apart. Each daemon ends without a clean close.
use super::*;

const A: &str = "QQ==";
const B: &str = "Qg==";

/// Send a captioned picture as a phone does while a turn runs.
async fn send_picture(server: &Server, id: &str, data: &str) {
    use crate::mobile_runner::LocalSessionHost;
    let phone = crate::server::mobile_local::DaemonSessions {
        provider: server.provider.clone(),
        mcp_pool: Default::default(),
        sessions: server.sessions.clone(),
        soft_interrupt_queues: server.soft_interrupt_queues.clone(),
        swarm: context(server),
    };
    let picture = vec![("image/png".to_string(), data.to_string())];
    phone
        .deliver_prompt(id, "inspect", picture, false)
        .await
        .unwrap();
}

async fn asked(cli: &Cli, requests: usize) {
    let sent = async {
        while cli.sent().len() < requests {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    };
    tokio::time::timeout(DAY, sent).await.expect("a request");
}

/// A2-4: the turn read the first picture, and failed before it read the second.
/// The first one's callback finds only the second in the queue. Several rounds,
/// since tokio wakes the two waiting callbacks in random order.
#[test]
fn a_picture_the_turn_did_not_read_is_not_replaced_by_the_one_it_read() {
    let _sandbox = crate::auth::test_sandbox::AuthTestSandbox::new().unwrap();
    for _ in 0..8 {
        let cli = Cli::new("GE");
        let id = idle_session();
        let (session, asks) = (id.clone(), cli.clone());
        daemon(&cli, move |server| async move {
            let mut client = Client::connect(&server, &session, &[]).await;
            client.until(attached).await;
            let deploy = "deploy the release";
            let swarm = context(&server);
            let turn = run_live_turn_if_idle(&session, deploy, None, &server.sessions, swarm);
            assert!(turn.await);
            asked(&asks, 1).await;
            send_picture(&server, &session, A).await;
            asks.gate.add_permits(1);
            asked(&asks, 2).await;
            assert_eq!(*asks.pictures.lock().unwrap(), [A], "the turn read it");
            send_picture(&server, &session, B).await;
            asks.gate.add_permits(1);
            pass(Duration::from_secs(60)).await;
        });
        assert_eq!(*cli.pictures.lock().unwrap(), [A, B]);
        assert_eq!(cli.sent().len(), 3, "{:?}", cli.sent());
        assert!(!store_of(&id).exists());
        restart(&cli, &id, DAY / 2);
        assert_eq!(cli.sent().len(), 3, "nothing runs twice: {:?}", cli.sent());
    }
}

/// A2-4: killed after the first of two pictures was saved and before the second.
#[test]
fn a_saved_picture_does_not_stand_in_for_the_one_that_still_waits() {
    let _sandbox = crate::auth::test_sandbox::AuthTestSandbox::new().unwrap();
    let cli = Cli::new("EE");
    let id = idle_session();
    let (session, asks) = (id.clone(), cli.clone());
    daemon(&cli, move |server| async move {
        let mut client = Client::connect(&server, &session, &[]).await;
        client.until(attached).await;
        let deploy = "deploy the release";
        let turn =
            run_live_turn_if_idle(&session, deploy, None, &server.sessions, context(&server));
        assert!(turn.await);
        asked(&asks, 1).await;
        send_picture(&server, &session, A).await;
        send_picture(&server, &session, B).await;
    });
    let (session, asks) = (id.clone(), cli.clone());
    daemon(&cli.restarted(), move |server| async move {
        let _client = Client::connect(&server, &session, &[]).await;
        asked(&asks, 2).await;
    });
    assert_eq!(*cli.pictures.lock().unwrap(), [A], "killed while A runs");
    assert!(store_of(&id).exists());
    restart(&cli, &id, DAY / 2);
    assert_eq!(*cli.pictures.lock().unwrap(), [A, B]);
    assert!(!store_of(&id).exists());
    let asked = cli.sent().len();
    restart(&cli, &id, DAY / 2);
    assert_eq!(
        cli.sent().len(),
        asked,
        "nothing runs twice: {:?}",
        cli.sent()
    );
}

/// A2-5: a wake that arrives while a client attaches a parked session, after
/// the session is published and before the attach is complete.
#[test]
fn a_wake_that_arrives_during_the_attach_runs_once() {
    let _sandbox = crate::auth::test_sandbox::AuthTestSandbox::new().unwrap();
    let cli = Cli::new("L");
    let id = park(&cli, "deploy the release");
    let (session, sent) = (id.clone(), cli.clone());
    daemon(&cli.restarted(), move |server| async move {
        // The attach takes this lock after it retired its temporary session.
        let paused = server.swarm_state.coordinators.read().await;
        let mut client = Client::connect(&server, &session, &[]).await;
        pass(Duration::from_secs(5)).await;
        assert!(server.sessions.read().await.contains_key(&session));
        assert!(
            server.soft_interrupt_queues.read().await.len() == 1,
            "the temporary session is retired"
        );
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
        pass(Duration::from_secs(5)).await;
        drop(paused);
        client.until(attached).await;
        pass(Duration::from_secs(60)).await;
        assert_eq!(runs(&sent, DONE), 0, "the wait still holds the session");
        assert!(store_of(&session).exists(), "the waiting wake is on disk");
        pass(DAY / 2).await;
    });
    assert_eq!(runs(&cli, DONE), 1, "{:?}", cli.sent());
    assert!(!store_of(&id).exists());
    restart(&cli, &id, DAY / 2);
    assert_eq!(runs(&cli, DONE), 1, "{:?}", cli.sent());
}

fn finished(id: &str) -> crate::bus::BackgroundTaskCompleted {
    crate::bus::BackgroundTaskCompleted {
        task_id: "bg-7".into(),
        tool_name: "bash".into(),
        display_name: None,
        session_id: id.into(),
        status: crate::bus::BackgroundTaskStatus::Completed,
        exit_code: Some(0),
        output_preview: "tests pass".into(),
        output_file: "bg-7.output".into(),
        duration_secs: 1.0,
        notify: true,
        wake: true,
    }
}

fn keep_for_reload(finished: crate::bus::BackgroundTaskCompleted) {
    let pending = crate::todo::store::background_task_dir().join("reload-pending-completions.json");
    crate::storage::write_json(&pending, &[finished]).unwrap();
}

/// Attach until the completion of bg-7 is published, and dispatch it as the
/// daemon's monitor does when `dispatch` says so. Else the daemon dies there.
fn attach_and_publish(cli: &Arc<Cli>, id: &str, dispatch: bool) {
    use crate::bus::{Bus, BusEvent};
    let id = id.to_string();
    daemon(&cli.restarted(), move |server| async move {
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
        if !dispatch {
            return;
        }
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
        let shown = |event: &ServerEvent| matches!(event, ServerEvent::Notification { message, .. } if message.contains("tests pass"));
        client.until(shown).await;
        pass(DAY / 2).await;
    });
}

/// A completion that finished during a reload is kept twice, as a pending
/// completion and in the queue: both are shown, and one of them wakes. A2-9: a
/// stall notice or an elapsed review of the same task is not its completion.
#[test]
fn a_completion_kept_by_a_reload_wakes_once_whatever_the_queue_holds() {
    let _sandbox = crate::auth::test_sandbox::AuthTestSandbox::new().unwrap();
    let stalled = |id: &str, elapsed_review| crate::bus::BackgroundTaskStalled {
        elapsed_review,
        task_id: "bg-7".into(),
        tool_name: "bash".into(),
        display_name: None,
        session_id: id.into(),
        stall_wake_seconds: 300,
        running_secs: 400.0,
        output_tail: "still compiling".into(),
        output_file: "bg-7.output".into(),
        notify: true,
        wake: true,
    };
    for queued in ["", "completion", "stall", "review"] {
        let cli = Cli::new("");
        let id = idle_session();
        let content = match queued {
            "completion" => {
                crate::message::format_background_task_notification_markdown(&finished(&id))
            }
            "" => String::new(),
            _ => crate::message::format_background_task_stalled_markdown(&stalled(
                &id,
                queued == "review",
            )),
        };
        if !content.is_empty() {
            let message = jcode_agent_runtime::SoftInterruptMessage {
                content,
                images: Vec::new(),
                urgent: false,
                source: SoftInterruptSource::BackgroundTask,
                client_id: None,
            };
            crate::soft_interrupt_store::append(&id, message).unwrap();
        }
        keep_for_reload(finished(&id));
        attach_and_publish(&cli, &id, true);
        assert_eq!(runs(&cli, "tests pass"), 1, "{queued}: {:?}", cli.sent());
        let notices = usize::from(matches!(queued, "stall" | "review"));
        assert_eq!(runs(&cli, "still compiling"), notices, "{queued}");
        assert!(!store_of(&id).exists());
    }
}

/// A2-10: the daemon dies after it took the completion and before it started
/// or queued the wake.
#[test]
fn a_reload_completion_survives_a_kill_during_its_handoff() {
    let _sandbox = crate::auth::test_sandbox::AuthTestSandbox::new().unwrap();
    let cli = Cli::new("");
    let id = idle_session();
    keep_for_reload(finished(&id));
    attach_and_publish(&cli, &id, false);
    restart(&cli, &id, DAY / 2);
    restart(&cli, &id, DAY / 2);
    assert_eq!(runs(&cli, "tests pass"), 1, "{:?}", cli.sent());
    assert!(!store_of(&id).exists());
}

#[cfg(unix)]
#[path = "unsaved_input.rs"]
mod unsaved_input;

#[path = "reload_completions.rs"]
mod reload_completions;
