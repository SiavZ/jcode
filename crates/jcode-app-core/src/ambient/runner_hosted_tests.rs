//! Purpose: Prove the scheduled task of a session whose approving host is away stays queued until somebody is back, and runs when nobody has to be asked.
//! Invariants: The daemon, its clients, the queue file and the command are real; only the model is a fake.
use super::*;
use crate::protocol::ServerEvent;
use crate::server::Server;
use serde_json::json;
use std::path::Path;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};

struct Host {
    reader: BufReader<crate::transport::ReadHalf>,
    writer: crate::transport::WriteHalf,
    /// Asked while the host still waited for something else.
    asked: Option<String>,
}

impl Host {
    /// Attach as an app that answers `session`'s approvals.
    async fn attach(socket: &Path, session: &str, full: bool) -> Self {
        let stream = crate::transport::Stream::connect(socket).await.unwrap();
        let (reader, writer) = stream.into_split();
        let reader = BufReader::new(reader);
        let mut host = Self {
            reader,
            writer,
            asked: None,
        };
        host.send(
            json!({"type":"subscribe","id":1,"target_session_id":session,
            "routes_tool_approvals":true}),
        )
        .await;
        host.until(|event| matches!(event, ServerEvent::Done { id: 1 }))
            .await;
        host.send(json!({"type":"set_tool_approval","id":2,"enabled":true,"full_access":full}))
            .await;
        // Leaving before the daemon read this would leave no access behind.
        host.until(|event| matches!(event, ServerEvent::ToolApprovalState { id: 2, .. }))
            .await;
        host
    }

    async fn send(&mut self, request: serde_json::Value) {
        let line = format!("{request}\n");
        self.writer.write_all(line.as_bytes()).await.unwrap();
    }

    async fn until(&mut self, wanted: impl Fn(&ServerEvent) -> bool) -> ServerEvent {
        let seen = async {
            loop {
                let mut line = String::new();
                assert!(self.reader.read_line(&mut line).await.unwrap() > 0);
                let event = serde_json::from_str(&line).unwrap();
                if wanted(&event) {
                    return event;
                }
                if let ServerEvent::ToolApproval { request_id, .. } = &event {
                    self.asked = Some(request_id.clone());
                }
                // A refused attach is closed only after the reconnect grace.
                assert!(!matches!(event, ServerEvent::Error { .. }), "{event:?}");
            }
        };
        let seen = tokio::time::timeout(Duration::from_secs(120), seen).await;
        seen.expect("daemon event")
    }

    async fn allow_the_next_call(&mut self) {
        let request_id = match self.asked.take() {
            Some(request_id) => request_id,
            None => {
                let asked = |event: &ServerEvent| matches!(event, ServerEvent::ToolApproval { .. });
                let ServerEvent::ToolApproval { request_id, .. } = self.until(asked).await else {
                    unreachable!()
                };
                request_id
            }
        };
        self.send(
            json!({"type":"tool_approval_response","id":3,"request_id":request_id,
            "allow":true}),
        )
        .await;
    }

    /// Leave, and wait until the daemon let the session go.
    async fn leave(self, session: &str) {
        let marker = crate::storage::active_pids_dir().unwrap().join(session);
        assert!(marker.exists());
        drop((self.reader, self.writer));
        wait_until("the session is unloaded", || !marker.exists()).await;
    }
}

async fn wait_until(what: &str, done: impl Fn() -> bool) {
    let wait = async {
        while !done() {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    };
    let wait = tokio::time::timeout(Duration::from_secs(120), wait).await;
    wait.unwrap_or_else(|_| panic!("timeout: {what}"));
}

fn state(id: &str) -> DeliveryState {
    let mut manager = AmbientManager::new().unwrap();
    let states = manager.queue_mut().delivery_states().unwrap();
    let state = states.into_iter().find(|(item, _)| item.id == id);
    state.unwrap().1
}

fn settled(id: &str) -> bool {
    !matches!(
        state(id),
        DeliveryState::Claimed { .. } | DeliveryState::Delivering { .. }
    )
}

/// Items 13 and 14. `noted` cases have only the disk of an earlier daemon.
#[test]
fn a_scheduled_task_waits_for_the_host_unless_that_left_full_access() {
    let _guard = crate::storage::lock_test_env();
    let temp = tempfile::tempdir().unwrap();
    let _home = EnvVarGuard::set_path("JCODE_HOME", temp.path());
    let _test = EnvVarGuard::set_path("JCODE_TEST_SESSION", Path::new("1"));
    let _runtime_dir = EnvVarGuard::set_path("JCODE_RUNTIME_DIR", temp.path());
    let socket = temp.path().join("schedule.sock");
    let _socket = EnvVarGuard::set_path("JCODE_SOCKET", &socket);
    // The memory extraction at a close would take a reply meant for a turn.
    let _reset = ResetConfigCache;
    let _memory = EnvVarGuard::set_path("JCODE_MEMORY_ENABLED", Path::new("false"));
    Config::invalidate_cache();
    let ran = temp.path().join("ran.txt");
    let runs = || std::fs::read_to_string(&ran).map_or(0, |ran| ran.lines().count());
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(4)
        .enable_all()
        .build()
        .unwrap();
    let mut wrong = vec![];
    runtime.block_on(async {
        let model = StreamingTestProvider::default();
        let provider: Arc<dyn Provider> = Arc::new(model.clone());
        let debug = temp.path().join("schedule-debug.sock");
        let server = Server::new_with_paths(provider.clone(), socket.clone(), debug);
        let server = tokio::spawn(async move { server.run().await });
        let up = async {
            while crate::transport::Stream::connect(&socket).await.is_err() {
                assert!(!server.is_finished(), "the daemon ended");
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        };
        tokio::time::timeout(Duration::from_secs(120), up)
            .await
            .expect("the daemon starts");
        let runner = AmbientRunnerHandle::new(Arc::new(crate::safety::SafetySystem::new()));
        for (case, access, noted, spawn) in [
            ("asks", Some(false), false, false),
            ("asks, spawned", Some(false), false, true),
            ("full", Some(true), false, false),
            ("asks, restarted", Some(false), true, false),
            ("lost, restarted", None, true, false),
            ("full, restarted", Some(true), true, false),
        ] {
            let left = model.responses.lock().unwrap().len();
            assert_eq!(left, 0, "{case}: the earlier turn left replies");
            let mut session = Session::create(None, None);
            session.working_dir = Some(temp.path().display().to_string());
            session.save().unwrap();
            let id = session.id.clone();
            if noted {
                let (kind, text) = match access {
                    Some(true) => ("approval-hosts", "full"),
                    Some(false) => ("approval-hosts", "asks"),
                    None => ("lost-approvals", ""),
                };
                let note = temp.path().join(kind).join(&id);
                crate::storage::write_bytes(&note, text.as_bytes()).unwrap();
            } else {
                let host = Host::attach(&socket, &id, access == Some(true)).await;
                host.leave(&id).await;
            }
            let command = format!("echo ran >> '{}'", ran.display());
            model.queue_response(vec![
                StreamEvent::ToolUseStart {
                    id: format!("call-{id}"),
                    name: "bash".into(),
                },
                StreamEvent::ToolInputDelta(
                    json!({"command":command,"intent":"deploy"}).to_string(),
                ),
                StreamEvent::ToolUseEnd,
                StreamEvent::MessageEnd {
                    stop_reason: Some("tool_use".into()),
                },
            ]);
            model.queue_response(vec![
                StreamEvent::TextDelta("done".into()),
                StreamEvent::MessageEnd { stop_reason: None },
            ]);
            let before = runs();
            let target = if spawn {
                ScheduleTarget::Spawn {
                    parent_session_id: id.clone(),
                }
            } else {
                ScheduleTarget::Session {
                    session_id: id.clone(),
                }
            };
            let mut manager = AmbientManager::new().unwrap();
            let task = manager.schedule(request(case, target)).unwrap();
            runner.deliver_ready_direct_items(&provider).await.unwrap();
            wait_until("the task settles", || settled(&task)).await;
            let first = (state(&task), runs() - before);
            if access == Some(true) {
                if !matches!(first, (DeliveryState::Delivered { .. }, 1)) {
                    wrong.push(format!("{case}: {first:?}"));
                }
                model.responses.lock().unwrap().clear();
                continue;
            }
            if !matches!(first, (DeliveryState::Pending, 0)) {
                wrong.push(format!("{case}: {first:?}"));
                model.responses.lock().unwrap().clear();
                continue;
            }
            // It does not make the loop spin.
            let manager = AmbientManager::new().unwrap();
            let (_, sleep) = super::super::next_poll(&manager, chrono::Utc::now(), true);
            assert_eq!(sleep, super::super::MAX_IDLE_POLL, "{case}");
            // The daemon's own loop runs it as soon as the host is back.
            let mut host = Host::attach(&socket, &id, false).await;
            if !spawn {
                host.allow_the_next_call().await;
            }
            // A live session takes the task before its turn runs the command,
            // and a host that leaves then would cut the turn off.
            let now = || {
                let left = model.responses.lock().unwrap().len();
                (state(&task), runs() - before, left)
            };
            let ended = || matches!(now(), (DeliveryState::Delivered { .. }, 1.., 0));
            let wait = tokio::time::timeout(Duration::from_secs(120), async {
                while !ended() {
                    tokio::time::sleep(Duration::from_millis(20)).await;
                }
            });
            assert!(wait.await.is_ok(), "{case}: {:?}", now());
            host.leave(&id).await;
            assert_eq!(runs() - before, 1, "{case}: ran twice");
        }
        server.abort();
    });
    assert!(wrong.is_empty(), "{wrong:#?}");
}
