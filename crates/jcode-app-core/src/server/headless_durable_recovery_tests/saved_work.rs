// Purpose: Prove a restart continues a parked headless worker whose work is saved, and never one with a call left open.
// Invariants: The turn, its wait record and the restart are real; only the provider is a fake.
use super::*;
use jcode_agent_runtime::SoftInterruptSource;

/// Script per request: 'T' a tool Jcode runs, 'A' a reply once the gate opens,
/// 'R' the limit while a tool of the provider still runs, 'D' the limit after a
/// drafted call was taken back, 'L' the limit, else a reply.
#[derive(Clone)]
struct Script {
    steps: &'static str,
    /// It runs its own tools, as Claude Code does.
    runs_tools: bool,
    /// It relays the tools of a remote worker, as the gateway does.
    relays: bool,
    calls: Arc<StdMutex<usize>>,
    gate: Arc<tokio::sync::Semaphore>,
}

impl Script {
    fn calls(&self) -> usize {
        *self.calls.lock().unwrap()
    }
}

#[async_trait]
impl Provider for Script {
    async fn complete(
        &self,
        _: &[Message],
        _: &[ToolDefinition],
        _: &str,
        _: Option<&str>,
    ) -> Result<EventStream> {
        let call = {
            let mut calls = self.calls.lock().unwrap();
            *calls += 1;
            *calls
        };
        let step = self.steps.chars().nth(call - 1);
        if step == Some('A') {
            self.gate.acquire().await?.forget();
        }
        let tool = [
            StreamEvent::ToolUseStart {
                id: "t1".into(),
                name: "todo".into(),
            },
            StreamEvent::ToolInputDelta("{}".into()),
            StreamEvent::ToolUseEnd,
        ];
        let mut events: Vec<Result<StreamEvent>> = match step {
            Some('T' | 'R' | 'D') => tool.map(Ok).into(),
            Some('L') => vec![],
            _ => vec![Ok(StreamEvent::TextDelta("done so far".into()))],
        };
        if step == Some('B') {
            let ran = crate::storage::jcode_dir()?.join("ran.txt");
            let command = format!("echo ran >> '{}'", ran.display());
            let input = serde_json::json!({"command": command, "intent": "deploy"});
            events = vec![
                Ok(StreamEvent::ToolUseStart {
                    id: "b1".into(),
                    name: "bash".into(),
                }),
                Ok(StreamEvent::ToolInputDelta(input.to_string())),
                Ok(StreamEvent::ToolUseEnd),
            ];
        }
        if step == Some('D') {
            events.push(Ok(StreamEvent::RetryRollback { attempt: 2, max: 3 }));
        }
        events.push(if matches!(step, Some('R' | 'D' | 'L')) {
            Err(
                jcode_provider_core::usage_limit_resume::with_usage_limit_reset(
                    anyhow::anyhow!("Usage limit reached for this account"),
                    Some(Duration::from_secs(7200)),
                ),
            )
        } else {
            let stop_reason = matches!(step, Some('T' | 'B')).then(|| "tool_use".into());
            Ok(StreamEvent::MessageEnd { stop_reason })
        });
        Ok(Box::pin(tokio_stream::iter(events)))
    }
    fn name(&self) -> &str {
        "test"
    }
    fn handles_tools_internally(&self) -> bool {
        self.runs_tools
    }
    fn owns_agent_loop(&self) -> bool {
        self.relays
    }
    fn relays_remote_agent_activity(&self) -> bool {
        self.relays
    }
    fn fork(&self) -> Arc<dyn Provider> {
        Arc::new(self.clone())
    }
}

/// Run `body` in one daemon that starts up with what is on disk, then kill it.
fn daemon<F: std::future::Future<Output = ()>>(
    provider: &Arc<Script>,
    body: impl FnOnce(Server) -> F + Send + 'static,
) {
    let provider = provider.clone();
    std::thread::spawn(move || {
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .start_paused(true)
            .build()
            .unwrap()
            .block_on(async move {
                let server = Server::new(provider);
                server.recover_headless_sessions_on_startup().await;
                body(server).await;
            })
    })
    .join()
    .expect("daemon panicked");
}

async fn until(what: &str, ready: impl Fn() -> bool) {
    for _ in 0..60_000 {
        if ready() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(1)).await;
    }
    panic!("never: {what}");
}

fn parked(id: &str) -> Option<ResumeState> {
    usage_limit_resume::pending_state(id).unwrap()
}

fn record(id: &str) -> std::path::PathBuf {
    let name: String = id.bytes().map(|byte| format!("{byte:02x}")).collect();
    let waits = crate::storage::jcode_dir().unwrap().join("provider-waits");
    waits.join(format!("{name}.json"))
}

/// Park the worker in one daemon. Returns the requests that the next one adds.
fn after_restart(steps: &'static str, runs_tools: bool, relays: bool, old: bool) -> usize {
    let root = tempfile::tempdir().unwrap();
    let _env = IsolatedEnv::new(root.path());
    let id = seed("running", false, false).unwrap();
    let provider = Arc::new(Script {
        steps,
        runs_tools,
        relays,
        calls: Arc::default(),
        gate: Arc::new(tokio::sync::Semaphore::new(0)),
    });
    let (script, session) = (provider.clone(), id.clone());
    daemon(&provider, move |server| async move {
        if let Some(reply) = steps.find('A') {
            until("the reply is asked for", || script.calls() == reply + 1).await;
            let queued = queue_soft_interrupt_for_session(
                &session,
                "peer: the schema changed".into(),
                false,
                SoftInterruptSource::PeerMessage,
                &server.soft_interrupt_queues,
                &server.sessions,
            );
            assert!(queued.await);
            script.gate.add_permits(1);
        }
        until("the turn parks", || parked(&session).is_some()).await;
    });
    let before = provider.calls();
    assert_eq!(before, steps.len(), "{steps}");
    if old {
        let bytes = std::fs::read(record(&id)).unwrap();
        let mut state: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        state.as_object_mut().unwrap().remove("open_calls");
        crate::storage::write_json(&record(&id), &state).unwrap();
    }
    // Two daemons: what the first one finished stays finished.
    for _ in 0..2 {
        daemon(&provider, move |_server| async move {
            for _ in 0..100 {
                tokio::time::sleep(Duration::from_secs(120)).await;
            }
        });
    }
    assert!(parked(&id).is_none(), "{steps}: the wait is over");
    provider.calls() - before
}

/// R3B-3: the tool's result and a reply are saved, then a peer's message joined
/// the turn and its request was limited. Nothing is left open, so the worker
/// goes on, once. A record of an earlier version does not say so and is refused
/// as before, and so is a tool the provider started and never answered.
#[test]
fn a_restart_continues_a_parked_worker_unless_a_call_is_open() {
    let _lock = crate::storage::lock_test_env();
    let mut wrong = Vec::new();
    for (case, steps, runs_tools, relays, old, sent) in [
        ("saved reply", "TAL", false, false, false, 1),
        ("saved reply, old record", "TAL", false, false, true, 0),
        ("open call", "R", true, false, false, 0),
        ("open remote call", "R", false, true, false, 0),
        ("call taken back", "D", false, true, false, 1),
    ] {
        let seen = after_restart(steps, runs_tools, relays, old);
        if seen != sent {
            wrong.push(case);
        }
    }
    assert_eq!(wrong, Vec::<&str>::new());
}

/// A restart continues a parked worker, but does not answer for the app that
/// approves its calls: the command runs only if that app left full access or
/// there never was one.
#[test]
fn a_continued_worker_runs_no_gated_call_its_absent_app_should_approve() {
    let _lock = crate::storage::lock_test_env();
    let mut seen = Vec::new();
    for note in ["none", "full", "asks", "lost"] {
        let root = tempfile::tempdir().unwrap();
        let _env = IsolatedEnv::new(root.path());
        let id = seed("running", false, false).unwrap();
        let provider = Arc::new(Script {
            steps: "LB",
            runs_tools: false,
            relays: false,
            calls: Arc::default(),
            gate: Arc::new(tokio::sync::Semaphore::new(0)),
        });
        let session = id.clone();
        daemon(&provider, move |_server| async move {
            until("the turn parks", || parked(&session).is_some()).await;
        });
        let home = crate::storage::jcode_dir().unwrap();
        let (kind, text) = match note {
            "lost" => ("lost-approvals", ""),
            text => ("approval-hosts", text),
        };
        if note != "none" {
            crate::storage::write_bytes(&home.join(kind).join(&id), text.as_bytes()).unwrap();
        }
        for _ in 0..2 {
            daemon(&provider, move |_server| async move {
                for _ in 0..100 {
                    tokio::time::sleep(Duration::from_secs(120)).await;
                }
            });
        }
        let ran = std::fs::read_to_string(home.join("ran.txt"));
        seen.push((note, ran.map_or(0, |ran| ran.lines().count())));
    }
    assert_eq!(seen, [("none", 1), ("full", 1), ("asks", 0), ("lost", 0)]);
}
