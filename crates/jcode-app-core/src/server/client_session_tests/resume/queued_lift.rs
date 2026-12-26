//! Purpose: Prove a message written before its session lost its approving host never lifts the refusal, and a person's prompt written after it does.
//! Invariants: The gated command really runs or not, in the daemon that lost the host and in the next one.
use super::super::parked_wait_attach::real_daemon;
use super::super::parked_wait_hosts::{host, terminal};
use super::*;

#[derive(Clone, Copy, Debug, PartialEq)]
enum Kind {
    Phone,
    Relay,
    Peer,
    /// A client's message that joins the running turn.
    Steer,
}

const EARLIER: &str = "and deploy it too";

fn ran() -> usize {
    let ran = crate::storage::jcode_dir().unwrap().join("ran.txt");
    std::fs::read_to_string(ran).map_or(0, |ran| ran.lines().count())
}

async fn relay(server: &Server, id: &str, text: &str) {
    crate::server::jade_relay::delivery::deliver_to_session(
        id,
        text,
        &server.sessions,
        &server.soft_interrupt_queues,
        server.swarm_state.members.clone(),
    )
    .await
    .unwrap();
}

async fn phone(server: &Server, id: &str, text: &str) {
    use crate::mobile_runner::LocalSessionHost;
    let phone = crate::server::mobile_local::DaemonSessions {
        provider: server.provider.clone(),
        mcp_pool: Default::default(),
        sessions: server.sessions.clone(),
        soft_interrupt_queues: server.soft_interrupt_queues.clone(),
        swarm: context(server),
    };
    phone.deliver(id, text).await.unwrap();
}

async fn send(server: &Server, client: &mut Client, id: &str, kind: Kind) {
    let text = EARLIER.to_string();
    match kind {
        Kind::Phone => phone(server, id, EARLIER).await,
        Kind::Relay => relay(server, id, EARLIER).await,
        Kind::Peer => {
            let (queues, sessions) = (&server.soft_interrupt_queues, &server.sessions);
            let source = SoftInterruptSource::PeerMessage;
            assert!(
                queue_soft_interrupt_for_session(id, text, false, source, queues, sessions).await
            );
        }
        Kind::Steer => {
            let steer = json!({"type":"soft_interrupt","id":3,"content":text});
            client.send(&steer.to_string()).await;
            client
                .until(|event| {
                    matches!(
                        event,
                        ServerEvent::Ack { id: 3 } | ServerEvent::Done { id: 3 }
                    )
                })
                .await;
        }
    }
}

async fn requests(cli: &Cli, count: usize) {
    let sent = async {
        while cli.sent().len() < count {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    };
    let sent = tokio::time::timeout(Duration::from_secs(120), sent).await;
    sent.unwrap_or_else(|_| panic!("request {count} never came: {:?}", cli.sent()));
}

/// Wait until no turn runs and the session takes a prompt at once.
async fn idle(server: &Server, id: &str) {
    let idle = async {
        loop {
            let turn = server.sessions.turn_observer(id);
            let runs = turn.is_some_and(|turn| turn.snapshot().1.is_some());
            let members = server.swarm_state.members.read().await;
            // `failed` after the first turn, which takes a prompt too.
            let busy = members.get(id).is_none_or(|m| m.status == "running");
            drop(members);
            if !busy && !runs && server.sessions.read().await[id].try_lock().is_ok() {
                return;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    };
    let idle = tokio::time::timeout(Duration::from_secs(120), idle).await;
    idle.expect("the session becomes idle");
}

/// Items 6, 15 and 20: how often the gated command ran after the earlier
/// message's turn, and after a prompt a person wrote after the loss.
#[test]
fn only_a_prompt_written_after_the_loss_lifts_the_refusal() {
    let mut wrong = vec![];
    for kind in [Kind::Phone, Kind::Relay, Kind::Peer, Kind::Steer] {
        for restarted in [false, true] {
            let _sandbox = crate::auth::test_sandbox::AuthTestSandbox::new().unwrap();
            // The first turn fails before it reads its queue.
            let cli = Cli::new("EBAB");
            let id = idle_session();
            let (session, sent) = (id.clone(), cli.clone());
            let ran = real_daemon(&cli, move |server| async move {
                let mut last = terminal(&server, &session).await;
                let app = host(&server, &session, false).await;
                let (sessions, swarm) = (&server.sessions, context(&server));
                assert!(run_live_turn_if_idle(&session, "deploy", None, sessions, swarm).await);
                requests(&sent, 1).await;
                send(&server, &mut last, &session, kind).await;
                app.disconnect().await;
                let ran = if restarted {
                    None
                } else {
                    sent.gate.add_permits(1);
                    Some(after_the_loss(&server, &sent, &session, kind).await)
                };
                std::mem::forget(last); // Killed with this client attached.
                ran
            });
            let sent = cli.clone();
            let ran = ran.unwrap_or_else(|| {
                real_daemon(&cli.restarted(), move |server| async move {
                    let last = terminal(&server, &id).await;
                    let ran = after_the_loss(&server, &sent, &id, kind).await;
                    std::mem::forget(last);
                    ran
                })
            });
            if ran != [0, 1] {
                wrong.push((kind, restarted, ran));
            }
        }
    }
    assert!(wrong.is_empty(), "how often it ran: {wrong:?}");
}

/// The earlier message's turn, then one of a prompt written now.
async fn after_the_loss(server: &Server, cli: &Cli, id: &str, kind: Kind) -> [usize; 2] {
    if kind == Kind::Steer {
        // It starts no turn itself: the next automatic one reads it.
        let started = async {
            loop {
                let swarm = context(server);
                if run_live_turn_if_idle(id, DONE, None, &server.sessions, swarm).await {
                    return;
                }
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
        };
        let started = tokio::time::timeout(Duration::from_secs(120), started).await;
        started.expect("the wake starts");
    }
    requests(cli, 3).await;
    let earlier = ran();
    idle(server, id).await;
    if kind == Kind::Phone {
        phone(server, id, "yes, deploy").await;
    } else {
        relay(server, id, "yes, deploy").await;
    }
    requests(cli, 5).await;
    [earlier, ran() - earlier]
}
