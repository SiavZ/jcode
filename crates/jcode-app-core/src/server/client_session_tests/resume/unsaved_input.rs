// Purpose: Prove input the disk refused at the start of its turn runs once when the disk works again, also after a kill.
// Invariants: Only saves of the one session fail. The queue file keeps working, as nothing else may hide a lost message.
use super::*;
use crate::server::jade_relay::delivery::deliver_to_session;
use std::os::unix::fs::PermissionsExt;

fn disk(id: &str, works: bool) {
    let home = crate::storage::jcode_dir().unwrap();
    let lock = home.join(format!("session_write_locks/{id}.lock"));
    let mode = if works { 0o600 } else { 0o400 };
    std::fs::set_permissions(lock, std::fs::Permissions::from_mode(mode)).unwrap();
}

async fn relay(server: &Server, id: &str, text: &str) -> String {
    let members = server.swarm_state.members.clone();
    let queues = &server.soft_interrupt_queues;
    deliver_to_session(id, text, &server.sessions, queues, members)
        .await
        .unwrap()
}

async fn send(server: &Server, id: &str, from: &str) {
    if from == "phone" {
        use crate::mobile_runner::LocalSessionHost;
        let phone = crate::server::mobile_local::DaemonSessions {
            provider: server.provider.clone(),
            mcp_pool: Default::default(),
            sessions: server.sessions.clone(),
            soft_interrupt_queues: server.soft_interrupt_queues.clone(),
            swarm: context(server),
        };
        phone.deliver(id, DONE).await.unwrap();
        return;
    }
    crate::server::background_tasks::deliver_wake_message(
        id,
        DONE.into(),
        "test",
        SoftInterruptSource::BackgroundTask,
        &server.sessions,
        &server.soft_interrupt_queues,
        context(server),
        |_| true,
    )
    .await;
}

#[test]
fn input_the_disk_refused_runs_once_when_the_disk_works_again() {
    let _sandbox = crate::auth::test_sandbox::AuthTestSandbox::new().unwrap();
    for (from, killed) in [
        ("wake", false),
        ("wake", true),
        ("phone", false),
        ("phone", true),
    ] {
        let cli = Cli::new("");
        let id = idle_session();
        let (session, sent) = (id.clone(), cli.clone());
        daemon(&cli, move |server| async move {
            let mut client = Client::connect(&server, &session, &[]).await;
            client.until(attached).await;
            disk(&session, false);
            send(&server, &session, from).await;
            let failed = lines(&mut client, DAY / 4).await;
            assert_eq!(failed.len(), 1, "{from}: no loop: {failed:?}");
            assert_eq!(sent.sent().len(), 0, "{from}");
            assert!(store_of(&session).exists(), "{from}: only the queue has it");
            if killed {
                return;
            }
            disk(&session, true);
            pass(DAY / 4).await;
            assert_eq!(runs(&sent, DONE), 1, "{from}: {:?}", sent.sent());
        });
        disk(&id, true);
        for _ in 0..2 {
            restart(&cli, &id, DAY / 4);
            assert_eq!(runs(&cli, DONE), 1, "{from} {killed}: {:?}", cli.sent());
        }
        assert_eq!(cli.sent().len(), 1, "{from} {killed}: {:?}", cli.sent());
        assert!(!store_of(&id).exists(), "{from} {killed}");
        let saved = Session::load(&id).unwrap();
        let held = saved.messages.iter().map(|m| m.content_preview());
        assert_eq!(held.filter(|text| text.contains(DONE)).count(), 1);
    }
}

/// Two relay prompts with one text wait behind a turn that fails before it
/// reads them. Each keeps its own identity, also when the disk refuses it.
#[test]
fn two_relay_prompts_with_one_text_each_run_once() {
    let _sandbox = crate::auth::test_sandbox::AuthTestSandbox::new().unwrap();
    for works in [true, false] {
        let cli = Cli::new("E");
        let id = idle_session();
        let (session, asks) = (id.clone(), cli.clone());
        daemon(&cli, move |server| async move {
            let mut client = Client::connect(&server, &session, &[]).await;
            client.until(attached).await;
            let deploy = "deploy the release";
            let swarm = context(&server);
            assert!(run_live_turn_if_idle(&session, deploy, None, &server.sessions, swarm).await);
            asked(&asks, 1).await;
            for _ in 0..2 {
                let reply = relay(&server, &session, "status?").await;
                assert!(reply.contains("queued"), "{reply}");
            }
            assert_eq!(
                crate::soft_interrupt_store::load(&session).unwrap().len(),
                2
            );
            disk(&session, works);
            asks.gate.add_permits(1);
            pass(DAY / 4).await;
            if !works {
                assert_eq!(runs(&asks, "status?"), 0);
                let kept = crate::soft_interrupt_store::load(&session).unwrap();
                assert_eq!(kept.len(), 2, "{kept:?}");
                disk(&session, true);
                pass(DAY / 4).await;
            }
        });
        let saved = Session::load(&id).unwrap();
        let held = saved.messages.iter().map(|m| m.content_preview());
        assert_eq!(held.filter(|text| text.contains("status?")).count(), 2);
        assert!(!store_of(&id).exists());
        let asked = cli.sent().len();
        assert!((2..=3).contains(&asked), "{works}: {:?}", cli.sent());
        restart(&cli, &id, DAY / 4);
        assert_eq!(cli.sent().len(), asked, "nothing runs twice");
    }
}

/// The disk refused input, so its queue copy waits for the retry timer. A close
/// ends that as well: not the timer, a later attach or the next daemon runs it.
/// With another client attached the session goes on, and so does the input.
#[test]
fn a_close_ends_the_input_that_waits_for_the_disk() {
    let mut wrong = Vec::new();
    for from in ["wake", "phone"] {
        for (own_connection, other) in [(true, false), (false, false), (true, true), (false, true)]
        {
            let _sandbox = crate::auth::test_sandbox::AuthTestSandbox::new().unwrap();
            let cli = Cli::new("");
            let id = idle_session();
            let (session, sent) = (id.clone(), cli.clone());
            let left = daemon(&cli, move |server| async move {
                let mut client = Client::connect(&server, &session, &[]).await;
                client.until(attached).await;
                disk(&session, false);
                send(&server, &session, from).await;
                assert_eq!(lines(&mut client, Duration::from_secs(1)).await.len(), 1);
                assert!(store_of(&session).exists());
                let mut watching = None;
                if other {
                    let mut second = Client::connect(&server, &session, &[]).await;
                    second.until(attached).await;
                    watching = Some(second);
                }
                let close = json!({"type":"cancel","id":9,"close":session}).to_string();
                if own_connection {
                    client.send(&close).await;
                } else {
                    client.disconnect().await;
                    client = Client::open(&server, &close).await;
                }
                let refused = std::cell::Cell::new(false);
                client
                    .until(|event| {
                        refused.set(matches!(event, ServerEvent::Error { id: 9, .. }));
                        refused.get() || matches!(event, ServerEvent::SessionRetired { id: 9 })
                    })
                    .await;
                assert!(
                    refused.get() || other,
                    "close cannot succeed while the disk refuses it"
                );
                disk(&session, true);
                if refused.get() {
                    client.disconnect().await;
                    let mut retry = Client::open(&server, &close).await;
                    retry
                        .until(|event| matches!(event, ServerEvent::SessionRetired { id: 9 }))
                        .await;
                }
                pass(DAY / 4).await;
                drop(watching);
                (sent.sent().len(), store_of(&session).exists())
            });
            restart(&cli, &id, DAY / 4);
            let seen = (left, cli.sent().len());
            let runs = usize::from(other);
            if seen != ((runs, false), runs) {
                wrong.push((from, own_connection, other, seen));
            }
        }
    }
    assert_eq!(
        wrong,
        [],
        "(from, own connection, other, ((sent, kept), sent later))"
    );
}

#[path = "unsaved_crossings.rs"]
mod unsaved_crossings;
