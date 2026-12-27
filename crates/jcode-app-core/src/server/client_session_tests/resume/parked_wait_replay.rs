// Purpose: Prove a restored wait only resends a request that did nothing, and says so when it is not continued.
// Invariants: `Cli` keeps its follow-ups in memory like Claude Code, and every line is read from the client's socket.
use super::*;
use std::sync::atomic::Ordering::SeqCst;

const NOT_CONTINUED: &str = "This turn was waiting to retry when Jcode restarted and was not continued. Send a message to continue.";

/// One Claude Code process per daemon. As the real provider does, it answers
/// nothing for a follow-up it does not hold, and otherwise sends the last user
/// text. Script per request: 'L' limited, 'T' a jcode tool, 'N' a Claude Code
/// tool and then the limit, 'R' the limit while that tool still runs, 'G' a
/// jcode tool, 'H' the limit and 'E' a failure once the gate opens, 'B' a command that
/// needs approval and adds a line to `ran.txt`, else an answer.
#[derive(Clone)]
struct Cli {
    script: &'static str,
    /// The follow-ups it holds or, once told, goes on with.
    holds_wakes: Arc<std::sync::atomic::AtomicBool>,
    /// Whether it can go on with a follow-up of an earlier process.
    takes_back: bool,
    /// What jcode asked it to take back.
    taken: Arc<StdMutex<Vec<String>>>,
    sent: Arc<StdMutex<Vec<String>>>,
    gate: Arc<tokio::sync::Semaphore>,
    /// The pictures of the last request.
    pictures: Arc<StdMutex<Vec<String>>>,
}

impl Cli {
    fn new(script: &'static str) -> Arc<Self> {
        Arc::new(Self {
            script,
            holds_wakes: Arc::new(true.into()),
            takes_back: false,
            taken: Arc::default(),
            sent: Arc::default(),
            gate: Arc::new(tokio::sync::Semaphore::new(0)),
            pictures: Arc::default(),
        })
    }

    fn restarted(&self) -> Arc<Self> {
        Arc::new(Self {
            holds_wakes: Arc::default(),
            ..self.clone()
        })
    }

    fn sent(&self) -> Vec<String> {
        self.sent.lock().unwrap().clone()
    }
}

#[async_trait]
impl Provider for Cli {
    async fn complete(
        &self,
        messages: &[Message],
        _: &[ToolDefinition],
        _: &str,
        _: Option<&str>,
    ) -> Result<EventStream> {
        let input = user_texts(messages).pop().unwrap();
        if self.is_stale_wake(&input) {
            let stop_reason = Some(jcode_message_types::NO_REPLY_STOP_REASON.into());
            let end = StreamEvent::MessageEnd { stop_reason };
            return Ok(Box::pin(tokio_stream::iter([Ok(end)])));
        }
        let blocks = messages.iter().flat_map(|message| &message.content);
        let pictures = blocks.filter_map(|block| match block {
            ContentBlock::Image { data, .. } => Some(data.clone()),
            _ => None,
        });
        *self.pictures.lock().unwrap() = pictures.collect();
        let call = {
            let mut sent = self.sent.lock().unwrap();
            sent.push(input);
            sent.len()
        };
        let step = self.script.chars().nth(call - 1);
        if matches!(step, Some('G' | 'E' | 'H')) {
            self.gate.acquire().await.unwrap().forget();
        }
        let limit = || {
            Err(
                jcode_provider_core::usage_limit_resume::with_usage_limit_reset(
                    anyhow!("Usage limit reached for this account"),
                    Some(RESET),
                ),
            )
        };
        let tool = |name: &str| {
            vec![
                Ok(StreamEvent::ToolUseStart {
                    id: "t1".into(),
                    name: name.into(),
                }),
                Ok(StreamEvent::ToolInputDelta("{}".into())),
                Ok(StreamEvent::ToolUseEnd),
            ]
        };
        let events = match step {
            Some('L' | 'H') => vec![limit()],
            Some('E') => vec![Err(anyhow!("HTTP 400 Bad Request: invalid input"))],
            Some('T' | 'G') => {
                let mut events = tool("todo");
                events.push(Ok(StreamEvent::MessageEnd {
                    stop_reason: Some("tool_use".into()),
                }));
                events
            }
            Some('B') => {
                let ran = crate::storage::jcode_dir()?.join("ran.txt");
                let command = format!("echo ran >> '{}'", ran.display());
                let mut events = tool("bash");
                events[1] = Ok(StreamEvent::ToolInputDelta(
                    json!({"command":command,"intent":"deploy"}).to_string(),
                ));
                events.push(Ok(StreamEvent::MessageEnd {
                    stop_reason: Some("tool_use".into()),
                }));
                events
            }
            Some('R') => {
                let mut events = tool("subagent");
                events.push(limit());
                events
            }
            Some('N') => {
                let mut events = tool("bash");
                events.push(Ok(StreamEvent::ToolResult {
                    tool_use_id: "t1".into(),
                    content: "deployed".into(),
                    is_error: false,
                }));
                events.push(limit());
                events
            }
            _ => vec![
                Ok(StreamEvent::TextDelta("answered".into())),
                Ok(StreamEvent::MessageEnd { stop_reason: None }),
            ],
        };
        Ok(Box::pin(tokio_stream::iter(events)))
    }

    fn name(&self) -> &str {
        "claude-code"
    }

    fn handles_tools_internally(&self) -> bool {
        self.script.contains(['N', 'R'])
    }

    fn fork(&self) -> Arc<dyn Provider> {
        Arc::new(self.clone())
    }

    fn is_stale_wake(&self, text: &str) -> bool {
        !self.holds_wakes.load(SeqCst) && jcode_message_types::is_provider_wake(text)
    }

    fn take_back_wake(&self, text: &str) {
        self.taken.lock().unwrap().push(text.into());
        let known = self.takes_back && jcode_message_types::is_provider_wake(text);
        self.holds_wakes.store(known, SeqCst);
    }
}

/// Park a server turn on `text` with its client attached, then die.
fn park(cli: &Arc<Cli>, text: &str) -> String {
    let (id, text) = (idle_session(), text.to_string());
    daemon(cli, move |server| async move {
        let mut client = Client::connect(&server, &id, &[]).await;
        client.until(attached).await;
        assert!(run_live_turn_if_idle(&id, &text, None, &server.sessions, context(&server)).await);
        client.until(parked).await;
        id
    })
}

fn wake() -> String {
    format!("{} (wake t1)", jcode_message_types::PROVIDER_WAKE_MESSAGE)
}

fn attached(event: &ServerEvent) -> bool {
    matches!(event, ServerEvent::Done { id: 1 })
}

/// Every error line the client receives in the next `time`, with its resume mark.
async fn lines(client: &mut Client, time: Duration) -> Vec<(String, bool)> {
    let lines = StdMutex::new(Vec::new());
    let read = client.until(|event| {
        if let ServerEvent::Error {
            message,
            server_resumes,
            ..
        } = event
        {
            lines
                .lock()
                .unwrap()
                .push((message.clone(), *server_resumes));
        }
        false
    });
    assert!(tokio::time::timeout(time, read).await.is_err());
    lines.into_inner().unwrap()
}

fn record(id: &str) -> std::path::PathBuf {
    let name: String = id.bytes().map(|b| format!("{b:02x}")).collect();
    let waits = crate::storage::jcode_dir().unwrap().join("provider-waits");
    waits.join(format!("{name}.json"))
}

fn overdue(id: &str, hours: i64) -> chrono::DateTime<chrono::Utc> {
    let mut state = usage_limit_resume::pending_state(id).unwrap().unwrap();
    state.resume_at = chrono::Utc::now() - chrono::Duration::hours(hours);
    crate::storage::write_json(&record(id), &state).unwrap();
    state.resume_at
}

/// Attach to a restarted daemon and return the lines that are not limits.
fn reattach(cli: &Arc<Cli>, id: &str) -> Vec<String> {
    let id = id.to_string();
    daemon(&cli.restarted(), move |server| async move {
        let mut client = Client::connect(&server, &id, &[]).await;
        let lines = lines(&mut client, DAY / 2).await;
        let ended = lines.into_iter().filter(|(_, resumes)| !resumes);
        ended.map(|(message, _)| message).collect()
    })
}

/// A: the fresh process does not know the follow-up, so its retry sends nothing.
#[test]
fn b8d_a_wake_retry_after_restart() {
    let _sandbox = crate::auth::test_sandbox::AuthTestSandbox::new().unwrap();
    let cli = Cli::new("L");
    let id = park(&cli, &wake());
    assert_eq!(reattach(&cli, &id), [NOT_CONTINUED]);
    let state = usage_limit_resume::pending_state(&id).unwrap().unwrap();
    assert!(state.in_flight, "kept as the retry charged it");
    // The next daemon refuses the spent record and says so again.
    assert_eq!(reattach(&cli, &id), [NOT_CONTINUED]);
    assert_eq!(cli.sent().len(), 1, "Claude Code was asked nothing");

    // What the line asks for works, and ends the record.
    let session = id.clone();
    daemon(&cli.restarted(), move |server| async move {
        let mut client = Client::connect(&server, &session, &[]).await;
        client.until(attached).await;
        client
            .send(&json!({"type":"message","id":2,"content":CONTINUE}).to_string())
            .await;
        client
            .until(|event| matches!(event, ServerEvent::Done { id: 2 }))
            .await;
    });
    assert!(cli.sent()[1].contains(CONTINUE));
    assert!(usage_limit_resume::pending_state(&id).unwrap().is_none());
}

/// A: a follow-up that did nothing before the limit goes on, once, although the
/// process that held it died with the daemon. One that ran a tool does not.
#[test]
fn a_limited_follow_up_goes_on_after_a_restart() {
    for (script, told, asked) in [("L", vec![], 2), ("N", vec![NOT_CONTINUED], 1)] {
        let _sandbox = crate::auth::test_sandbox::AuthTestSandbox::new().unwrap();
        let mut cli = (*Cli::new(script)).clone();
        cli.takes_back = true;
        let cli = Arc::new(cli);
        let id = park(&cli, &wake());
        assert_eq!(reattach(&cli, &id), told, "{script}");
        assert_eq!(cli.sent().len(), asked, "{script}");
        assert_eq!(reattach(&cli, &id), told, "{script}");
        assert_eq!(cli.sent().len(), asked, "{script} went on twice");
    }
}

/// A: the same for a follow-up that was queued behind a held agent, whose turn
/// gets a reminder after the wake. The very wake is taken back, not the reminder.
#[test]
fn a_queued_limited_follow_up_goes_on_after_a_restart() {
    let _sandbox = crate::auth::test_sandbox::AuthTestSandbox::new().unwrap();
    let mut cli = (*Cli::new("L")).clone();
    cli.takes_back = true;
    let (cli, id) = (Arc::new(cli), idle_session());
    let session = id.clone();
    daemon(&cli, move |server| async move {
        let mut client = Client::connect(&server, &session, &[]).await;
        client.until(attached).await;
        let agent = server.sessions.read().await[&session].clone();
        let held = agent.lock().await;
        crate::server::background_tasks::dispatch_provider_turn_started(
            &crate::bus::ProviderTurnStarted {
                session_id: session.clone(),
                message: wake(),
            },
            &server.sessions,
            &server.soft_interrupt_queues,
            context(&server),
        )
        .await;
        drop(held);
        client.until(parked).await;
        let agent = agent.lock().await;
        let last = format!("{:?}", agent.messages().last().unwrap().content);
        assert!(last.contains("Queued context arrived"), "{last}");
    });
    assert_eq!(reattach(&cli, &id), [""; 0]);
    assert_eq!(*cli.taken.lock().unwrap(), [wake()]);
    assert_eq!(cli.sent().len(), 2);
    assert_eq!(reattach(&cli, &id), [""; 0]);
    assert_eq!(cli.sent().len(), 2, "went on twice");
}

/// The daemon is killed while it unloads a parked session whose last client
/// left. Nobody pressed Stop, so the next attach finds the wait as it was.
#[test]
fn a_kill_while_the_last_client_leaves_keeps_the_wait() {
    let _sandbox = crate::auth::test_sandbox::AuthTestSandbox::new().unwrap();
    let (cli, id) = (Cli::new("L"), idle_session());
    let session = id.clone();
    let (before, at_kill) = daemon(&cli, move |server| async move {
        let mut client = Client::connect(&server, &session, &[]).await;
        client.until(attached).await;
        // As T3 does. Its waits stay for the next attach.
        let gate = json!({"type":"set_tool_approval","id":7,"enabled":true});
        client.send(&gate.to_string()).await;
        client
            .until(|event| matches!(event, ServerEvent::ToolApprovalState { id: 7, .. }))
            .await;
        let swarm = context(&server);
        assert!(run_live_turn_if_idle(&session, "deploy", None, &server.sessions, swarm).await);
        client.until(parked).await;
        pass(Duration::from_secs(1)).await;
        let before = usage_limit_resume::pending_state(&session)
            .unwrap()
            .unwrap();
        let agent = server.sessions.read().await[&session].clone();
        let _held = agent.lock().await; // The unload waits for it.
        drop((client.reader, client.writer));
        while server.sessions.read().await.contains_key(&session) {
            pass(Duration::from_millis(1)).await;
        }
        assert!(!client.served.is_finished(), "the unload still runs");
        (before, std::fs::read(record(&session)).ok())
    });
    // A kill runs no destructor, so the disk is as it was at that moment.
    match at_kill {
        Some(bytes) => std::fs::write(record(&id), bytes).unwrap(),
        None => std::fs::remove_file(record(&id)).unwrap_or_default(),
    }
    let kept = usage_limit_resume::pending_state(&id).unwrap();
    let kept = kept.expect("the wait is lost");
    assert_eq!(kept.resume_at, before.resume_at);
    assert_eq!(kept.quota_resumes_used, before.quota_resumes_used);
    for sent in [2, 2] {
        let id = id.clone();
        daemon(&cli.restarted(), move |server| async move {
            let _host = parked_wait_hosts::host(&server, &id, false).await;
            pass(DAY / 2).await;
        });
        assert_eq!(cli.sent().len(), sent);
    }
}

/// B: a turn that ran a tool, jcode's or Claude Code's own, is never asked again.
#[test]
fn b8d_b_tools_ran_before_the_limit() {
    for (script, asked) in [("TL", 2), ("N", 1)] {
        let _sandbox = crate::auth::test_sandbox::AuthTestSandbox::new().unwrap();
        let cli = Cli::new(script);
        let id = park(&cli, "scheduled: deploy the release");
        assert_eq!(cli.sent().len(), asked);
        let before = std::fs::read(record(&id)).unwrap();
        let told = reattach(&cli, &id);
        assert_eq!(cli.sent().len(), asked, "{script} asked again");
        assert_eq!(told, [NOT_CONTINUED], "{script}");
        let after = std::fs::read(record(&id)).unwrap();
        assert_eq!(after, before, "the refused record is untouched");
    }
}

/// B: a prompt that did nothing is resent once; one whose tool ran is not.
#[test]
fn b8d_b_prompt_retry_after_restart() {
    for (script, told, asked) in [("L", vec![], 2), ("N", vec![NOT_CONTINUED], 1)] {
        let _sandbox = crate::auth::test_sandbox::AuthTestSandbox::new().unwrap();
        let cli = Cli::new(script);
        let id = park(&cli, "deploy the release");
        let read = reattach(&cli, &id);
        let sent = cli.sent();
        assert!(sent[0].ends_with("deploy the release"));
        assert_eq!(sent, vec![sent[0].clone(); asked], "{script}");
        assert_eq!(read, told, "{script}");
        let kept = usage_limit_resume::pending_state(&id).unwrap().is_some();
        assert_eq!(kept, !told.is_empty(), "{script}");
    }
}

/// C: headroom resumes a restored wait early, but never inside its margin.
#[test]
fn b8d_c_headroom_skips_the_margin() {
    let _sandbox = crate::auth::test_sandbox::AuthTestSandbox::new().unwrap();
    // Its own account: probes of one label are at least five minutes apart.
    std::fs::write(
        crate::storage::jcode_dir().unwrap().join("config.toml"),
        "[provider.claude_code]\ndefault_instance = 'b8d'\n[[provider.claude_code.instances]]\nid = 'b8d'\n",
    )
    .unwrap();
    crate::config::invalidate_config_cache();
    let cli = Cli::new("L");
    let id = park(&cli, "deploy the release");
    crate::usage::register_claude_code_usage_probe(|_| async {
        Ok(crate::usage::ClaudeCodeUsageProbe {
            windows: vec![crate::usage::ClaudeCodeUsageWindow {
                name: "5h".into(),
                percent: 1.0,
                resets_at: None,
            }],
            ..Default::default()
        })
    });
    let calls = cli.clone();
    let after = daemon(&cli.restarted(), move |server| async move {
        let mut client = Client::connect(&server, &id, &[]).await;
        client.until(parked).await;
        let start = tokio::time::Instant::now();
        while calls.sent().len() < 2 && start.elapsed() < RESET {
            tokio::time::sleep(Duration::from_millis(500)).await;
            // Probes are ordered by the wall clock, which is not paused.
            std::thread::sleep(Duration::from_millis(1));
        }
        start.elapsed()
    });
    crate::usage::register_claude_code_usage_probe(|_| async { anyhow::bail!("no test probe") });
    crate::config::invalidate_config_cache();
    assert!(after >= Duration::from_secs(59), "retried after {after:?}");
    assert!(after < RESET / 2, "headroom was ignored: {after:?}");
}

/// F: a restart keeps the original reset, so the 24 hours are not extended.
#[test]
fn b8d_f_overdue_limit_slides() {
    let _sandbox = crate::auth::test_sandbox::AuthTestSandbox::new().unwrap();
    let cli = Cli::new("L");
    let id = park(&cli, "deploy the release");
    let reset = overdue(&id, 23);
    let (session, calls) = (id.clone(), cli.clone());
    daemon(&cli.restarted(), move |server| async move {
        let mut client = Client::connect(&server, &session, &[]).await;
        client.until(parked).await;
        pass(Duration::from_secs(50)).await;
        assert_eq!(calls.sent().len(), 1, "the margin still holds");
    });
    let state = usage_limit_resume::pending_state(&id).unwrap().unwrap();
    assert_eq!(state.resume_at, reset);
}

/// G: a prompt clears a record nobody can read, so automatic turns run again.
#[test]
fn b8d_damaged_record() {
    for bytes in ["{\"session_id\":\"x", "", "{\"a\":1}"] {
        let _sandbox = crate::auth::test_sandbox::AuthTestSandbox::new().unwrap();
        let cli = Cli::new("L");
        let id = park(&cli, "deploy the release");
        std::fs::write(record(&id), bytes).unwrap();
        let calls = cli.clone();
        daemon(&cli.restarted(), move |server| async move {
            let mut client = Client::connect(&server, &id, &[]).await;
            assert_eq!(lines(&mut client, DAY / 2).await, [], "{bytes}");
            assert_eq!(calls.sent().len(), 1, "{bytes} fired");
            client
                .send(&json!({"type":"message","id":2,"content":CONTINUE}).to_string())
                .await;
            client
                .until(|event| matches!(event, ServerEvent::Done { id: 2 }))
                .await;
            assert!(!record(&id).exists(), "{bytes} still blocks");
            let swarm = context(&server);
            assert!(run_live_turn_if_idle(&id, "later", None, &server.sessions, swarm).await);
        });
    }
}

#[cfg(unix)]
#[path = "late_initialize.rs"]
mod late_initialize;
#[path = "parked_wait_agent.rs"]
mod parked_wait_agent;
#[path = "parked_wait_attach.rs"]
mod parked_wait_attach;
#[path = "parked_wait_hosts.rs"]
mod parked_wait_hosts;
#[path = "parked_wait_native.rs"]
mod parked_wait_native;
#[path = "queued_after_kill.rs"]
mod queued_after_kill;
