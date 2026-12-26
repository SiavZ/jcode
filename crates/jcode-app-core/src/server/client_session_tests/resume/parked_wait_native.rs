// Purpose: Prove work a provider ran without a tool start is never repeated, by the retry timer or after a restart, and a short second wait stays short.
// Invariants: The bash tool, the server driver and the restart are real; only the provider is a fake.
use super::parked_wait_attach::real_daemon;
use super::*;
use crate::provider::{NativeToolResult, NativeToolResultSender};

/// Reports work the way Cursor and hosted tools do, with no `ToolUseStart`.
/// Script per request: 'C' a jcode tool then the limit, 'O' the same then an
/// overload, 'G' a generated image, 'P' hosted code execution or 'W' a hosted
/// web search and then the limit, 'L' the limit, 'V' an overload, 'I' a response
/// that is only an image, else an answer. As Claude Code shows them, each then
/// limited: 'M' a jcode tool with its result, 'U' one whose result never came,
/// 'S' one its subagent ran, of which only the subagent's own result is shown.
/// 'R' refuses the request with the limit, so no stream opens.
#[derive(Clone)]
struct Native {
    name: &'static str,
    script: &'static str,
    /// The command appends one line here each time it runs.
    effect: std::path::PathBuf,
    calls: Arc<StdMutex<usize>>,
    results: Arc<Mutex<mpsc::Receiver<NativeToolResult>>>,
    results_tx: mpsc::Sender<NativeToolResult>,
}

impl Native {
    fn new(name: &'static str, script: &'static str) -> Arc<Self> {
        let (results_tx, results) = mpsc::channel(8);
        Arc::new(Self {
            name,
            script,
            effect: crate::storage::jcode_dir().unwrap().join("effect.txt"),
            calls: Arc::default(),
            results: Arc::new(Mutex::new(results)),
            results_tx,
        })
    }

    fn restarted(&self) -> Arc<Self> {
        let (results_tx, results) = mpsc::channel(8);
        Arc::new(Self {
            results: Arc::new(Mutex::new(results)),
            results_tx,
            ..self.clone()
        })
    }

    fn calls(&self) -> usize {
        *self.calls.lock().unwrap()
    }

    fn image(&self) -> std::path::PathBuf {
        self.effect.with_extension("png")
    }

    fn effects(&self) -> usize {
        std::fs::read_to_string(&self.effect).map_or(0, |text| text.lines().count())
    }
}

#[async_trait]
impl Provider for Native {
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
        let kind = self.script.chars().nth(call - 1).unwrap_or('A');
        if kind == 'R' {
            return Err(
                jcode_provider_core::usage_limit_resume::with_usage_limit_reset(
                    anyhow!("Usage limit reached for this account"),
                    Some(RESET),
                ),
            );
        }
        let hosted = |name: &str| StreamEvent::ProviderNative {
            provider: "anthropic".into(),
            item: json!({"type":"server_tool_use","id":"s1","name":name,"input":{}}),
        };
        let native = |request_id: String| StreamEvent::NativeToolCall {
            request_id,
            tool_name: "bash".into(),
            input: json!({
                "command": format!("echo deployed >> '{}'", self.effect.display()),
                "intent": "deploy",
            }),
        };
        let image = |path: String| StreamEvent::GeneratedImage {
            id: "i1".into(),
            path,
            metadata_path: None,
            output_format: "png".into(),
            revised_prompt: None,
        };
        let shown = |id: &str, name: &str, ran: &str| {
            let (id, name) = (id.into(), name.into());
            vec![
                StreamEvent::ToolUseStart { id, name },
                StreamEvent::ToolInputDelta("{}".into()),
                StreamEvent::ToolUseEnd,
                native(format!(
                    "{}{ran}",
                    jcode_provider_core::CLAUDE_MCP_REQUEST_PREFIX
                )),
            ]
        };
        let work = match kind {
            'C' | 'O' => vec![native(format!("n{call}"))],
            'M' | 'U' => shown("toolu_own", "bash", "toolu_own"),
            'S' => shown("toolu_agent", "subagent", "toolu_nested"),
            'G' => vec![image("image.png".into())],
            'I' => vec![image(self.image().display().to_string())],
            'P' => vec![hosted("code_execution")],
            'W' => vec![hosted("web_search")],
            _ => vec![],
        };
        let result = match kind {
            'M' => Some("toolu_own"),
            'S' => Some("toolu_agent"),
            _ => None,
        };
        let results = self.results.clone();
        Ok(Box::pin(async_stream::stream! {
            for event in work {
                yield Ok(event);
            }
            if matches!(kind, 'C' | 'O' | 'M' | 'U' | 'S') {
                results.lock().await.recv().await.unwrap();
            }
            if let Some(id) = result {
                yield Ok(StreamEvent::ToolResult {
                    tool_use_id: id.into(),
                    content: "deployed".into(),
                    is_error: false,
                });
            }
            match kind {
                'I' => yield Ok(StreamEvent::MessageEnd { stop_reason: None }),
                'A' => {
                    yield Ok(StreamEvent::TextDelta("answered".into()));
                    yield Ok(StreamEvent::MessageEnd { stop_reason: None });
                }
                'O' | 'V' => yield Err(anyhow!(
                    "Cursor agent stream error: {{\"code\":\"unavailable\",\"message\":\"temporarily unavailable\"}}"
                )),
                _ => yield Err(jcode_provider_core::usage_limit_resume::with_usage_limit_reset(
                    anyhow!("Usage limit reached for this account"),
                    Some(RESET),
                )),
            }
        }))
    }

    fn name(&self) -> &str {
        self.name
    }

    fn handles_tools_internally(&self) -> bool {
        matches!(self.name, "cursor" | "claude-code")
    }

    fn supports_image_input(&self) -> bool {
        self.name == "openai"
    }

    fn native_result_sender(&self) -> Option<NativeToolResultSender> {
        Some(self.results_tx.clone())
    }

    fn fork(&self) -> Arc<dyn Provider> {
        Arc::new(self.clone())
    }
}

/// Start a server turn in real time, because a real tool runs, and return the
/// message and retry time of its first error once nothing waits any more.
fn fail_native(provider: &Arc<Native>) -> (String, String, Option<u64>) {
    let id = idle_session();
    real_daemon(provider, move |server| async move {
        let mut client = start_native(&server, &id).await;
        let told = StdMutex::new(None);
        let failed = client.until(|event| match event {
            ServerEvent::Error {
                message,
                retry_after_secs,
                ..
            } => {
                *told.lock().unwrap() = Some((message.clone(), *retry_after_secs));
                true
            }
            _ => false,
        });
        let failed = tokio::time::timeout(Duration::from_secs(60), failed);
        failed.await.expect("the turn fails");
        // A short wait gets the time to send its request.
        for _ in 0..300 {
            if !usage_limit_resume::has_pending_resume(&id) {
                break;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        std::mem::forget(client);
        let (message, retry_after) = told.into_inner().unwrap().unwrap();
        (id, message, retry_after)
    })
}

async fn start_native(server: &Server, id: &str) -> Client {
    let mut client = Client::connect(server, id, &[]).await;
    client.until(attached).await;
    tokio::time::sleep(Duration::from_millis(500)).await;
    let swarm = context(server);
    assert!(run_live_turn_if_idle(id, "deploy", None, &server.sessions, swarm).await);
    client
}

/// Park a server turn in real time, then die.
fn park_native(provider: &Arc<Native>) -> String {
    let id = idle_session();
    real_daemon(provider, move |server| async move {
        let mut client = start_native(&server, &id).await;
        let wait = tokio::time::timeout(Duration::from_secs(60), client.until(parked));
        wait.await.expect("the turn parks");
        std::mem::forget(client); // A client that leaves before the daemon dies ends the wait.
        id
    })
}

/// Attach to a restarted daemon: every line that ends a turn, over half a day.
fn after_native_restart(provider: &Arc<Native>, id: String) -> Vec<String> {
    daemon(&provider.restarted(), move |server| async move {
        let mut client = Client::connect(&server, &id, &[]).await;
        let lines = lines(&mut client, DAY / 2).await;
        let ended = lines.into_iter().filter(|(_, resumes)| !resumes);
        ended.map(|(message, _)| message).collect()
    })
}

/// Work that only the failed request knows of is never sent again: not by the
/// retry timer (`O` has a 15 s one) and not after a restart. The turn ends with
/// its error and no retry time.
#[test]
fn work_the_transcript_does_not_hold_is_never_sent_again() {
    let mut wrong = Vec::new();
    for (case, name, script) in [
        ("command, overload", "cursor", "OO"),
        ("command, limit", "cursor", "C"),
        ("tool without a result", "claude-code", "U"),
        ("generated image", "openai", "G"),
        ("hosted code execution", "claude", "P"),
    ] {
        let _sandbox = crate::auth::test_sandbox::AuthTestSandbox::new().unwrap();
        let provider = Native::new(name, script);
        let (id, message, retry_after) = fail_native(&provider);
        let live = (provider.calls(), provider.effects());
        let told = after_native_restart(&provider, id);
        let calls = provider.calls();
        eprintln!(
            "{case}: (requests, effects) {live:?}, {calls} requests after the restart, {message:?} {retry_after:?} {told:?}"
        );
        let effects = usize::from(matches!(name, "cursor" | "claude-code"));
        let terminal = message.contains(crate::network_retry::INFERENCE_NO_REPLAY);
        if (live, calls, retry_after, terminal) != ((1, effects), 1, None, true) || !told.is_empty()
        {
            wrong.push(case);
        }
    }
    assert_eq!(wrong, Vec::<&str>::new());
}

/// R3B-2: the saved result tells of the command, so the turn waits for the
/// reset like any other and goes on from that result.
#[test]
fn a_claude_code_turn_waits_after_a_jcode_tool_with_a_saved_result() {
    let mut wrong = Vec::new();
    for (case, script) in [("own call", "M"), ("call of a subagent", "S")] {
        let _sandbox = crate::auth::test_sandbox::AuthTestSandbox::new().unwrap();
        let provider = Native::new("claude-code", script);
        let id = idle_session();
        let told = real_daemon(&provider, move |server| async move {
            let mut client = start_native(&server, &id).await;
            let told = StdMutex::new(None);
            let limited = client.until(|event| match event {
                ServerEvent::Error {
                    message,
                    server_resumes,
                    ..
                } => {
                    *told.lock().unwrap() = Some((message.clone(), *server_resumes));
                    true
                }
                _ => false,
            });
            let limited = tokio::time::timeout(Duration::from_secs(60), limited).await;
            limited.expect("the limit is told");
            let told = told.into_inner().unwrap().unwrap();
            if told.1 {
                // Stands in for the reset, two hours of real time away.
                let agent = server.sessions.read().await[&id].clone();
                let agent = agent.lock().await;
                usage_limit_resume::resume_after_account_change(&agent, "claude-code", None);
                drop(agent);
                let answer = client.until(|event| matches!(event, ServerEvent::TextDelta { .. }));
                let answer = tokio::time::timeout(Duration::from_secs(60), answer).await;
                answer.expect("the turn goes on");
            }
            std::mem::forget(client);
            told
        });
        let seen = (provider.calls(), provider.effects());
        if (told.1, seen) != (true, (2, 1)) {
            wrong.push(case);
        }
    }
    assert_eq!(wrong, Vec::<&str>::new());
}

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

/// R3B-5: a response that is only an image is saved as the picture the model
/// reads next. An overload of that next request is waited out like any other.
#[test]
fn an_overload_after_a_saved_image_is_retried() {
    use base64::Engine as _;
    const PNG: &str = "iVBORw0KGgoAAAANSUhEUgAAAAIAAADICAIAAABNp6ehAAAAGUlEQVR4nGMQUDAAIoZRapQapUapUYo+FAATfpYBTI1UPgAAAABJRU5ErkJggg==";
    let _sandbox = crate::auth::test_sandbox::AuthTestSandbox::new().unwrap();
    let provider = Native::new("openai", "IV");
    let png = base64::engine::general_purpose::STANDARD.decode(PNG);
    std::fs::write(provider.image(), png.unwrap()).unwrap();
    let id = idle_session();
    let session = id.clone();
    let told = daemon(&provider, move |server| async move {
        let mut client = start_native(&server, &session).await;
        lines(&mut client, DAY / 2).await
    });
    let saved = Session::load(&id).unwrap().messages;
    let image = |b: &ContentBlock| matches!(b, ContentBlock::Image { .. });
    assert!(saved.iter().any(|m| m.content.iter().any(image)));
    assert_eq!(provider.calls(), 3, "{told:?}");
    assert!(told.iter().all(|(_, resumes)| *resumes), "{told:?}");
}

/// A hosted web search only reads, so its turn is still retried.
#[test]
fn a_hosted_search_is_retried_after_a_restart() {
    let _sandbox = crate::auth::test_sandbox::AuthTestSandbox::new().unwrap();
    let provider = Native::new("claude", "W");
    let id = park_native(&provider);
    assert_eq!(after_native_restart(&provider, id), [""; 0]);
    assert_eq!(provider.calls(), 2);
}

/// Jcode words every failure of an agent that runs its own tools as if work was
/// done. A Claude Code or Cursor request that only failed did none, so it is
/// sent again.
#[test]
fn a_native_request_that_did_nothing_goes_on_after_a_restart() {
    let mut wrong = Vec::new();
    for name in ["claude-code", "cursor"] {
        for (case, script) in [("limit", "L"), ("overload", "V")] {
            let _sandbox = crate::auth::test_sandbox::AuthTestSandbox::new().unwrap();
            let provider = Native::new(name, script);
            let id = park_native(&provider);
            let told = after_native_restart(&provider, id);
            if (told.len(), provider.calls()) != (0, 2) {
                wrong.push((name, case, told));
            }
        }
    }
    assert_eq!(wrong, []);
}

/// The same with an app that approves its calls. The request waits for the app,
/// not for any client, and what it then runs is asked about.
#[test]
fn a_continued_claude_code_request_asks_the_app_that_approves() {
    use super::parked_wait_hosts::{host, terminal};
    let mut seen = Vec::new();
    for allow in [false, true] {
        let _sandbox = crate::auth::test_sandbox::AuthTestSandbox::new().unwrap();
        let provider = Native::new("claude-code", "LC");
        let id = idle_session();
        let session = id.clone();
        daemon(&provider, move |server| async move {
            let mut app = host(&server, &session, false).await;
            let swarm = context(&server);
            let turn = run_live_turn_if_idle(&session, "deploy", None, &server.sessions, swarm);
            assert!(turn.await);
            app.until(parked).await;
            std::mem::forget(app);
        });
        let calls = provider.clone();
        daemon(&provider.restarted(), move |server| async move {
            let _terminal = terminal(&server, &id).await;
            pass(DAY / 4).await;
            assert_eq!(calls.calls(), 1, "its app is away");
            // Read from the first line on: the request may come with the attach.
            let mut app = Client::open(
                &server,
                &format!(
                    "{}\n{}",
                    json!({"type":"subscribe","id":1,"target_session_id":id,
                        "supports_turn_identity":true,"routes_tool_approvals":true}),
                    json!({"type":"set_tool_approval","id":7,"enabled":true})
                ),
            )
            .await;
            let request = StdMutex::new(String::new());
            app.until(|event| match event {
                ServerEvent::ToolApproval { request_id, .. } => {
                    request.lock().unwrap().clone_from(request_id);
                    true
                }
                _ => false,
            })
            .await;
            assert_eq!(calls.effects(), 0, "nobody answered yet");
            let request = request.into_inner().unwrap();
            let answer = json!({"type":"tool_approval_response","id":8,
                "request_id":request,"allow":allow});
            app.send(&answer.to_string()).await;
            pass(DAY / 4).await;
        });
        seen.push((allow, provider.calls(), provider.effects()));
    }
    assert_eq!(seen, [(false, 2, 0), (true, 2, 1)]);
}

/// The harmless control: an overload before any command is retried by the timer.
#[test]
fn a_cursor_overload_before_any_command_is_retried() {
    let _sandbox = crate::auth::test_sandbox::AuthTestSandbox::new().unwrap();
    let provider = Native::new("cursor", "V");
    let id = idle_session();
    daemon(&provider, move |server| async move {
        let mut client = start_native(&server, &id).await;
        client.until(parked).await;
        client
            .until(|event| matches!(event, ServerEvent::TextDelta { .. }))
            .await;
        pass(Duration::from_secs(60)).await;
        assert!(!usage_limit_resume::has_pending_resume(&id));
    });
    assert_eq!(provider.calls(), 2);
}

/// F3a: the margin belongs to the attach, so a later short wait keeps its time.
#[test]
fn b8d3_3e_second_short_wait() {
    let _sandbox = crate::auth::test_sandbox::AuthTestSandbox::new().unwrap();
    let provider = Native::new("claude-code", "LV");
    let id = park_native(&provider);
    let seen = provider.clone();
    let (told, took) = daemon(&provider.restarted(), move |server| async move {
        let mut client = Client::connect(&server, &id, &[]).await;
        client.until(parked).await;
        let told = StdMutex::new(None);
        client
            .until(|event| {
                if let ServerEvent::Error {
                    server_resumes: true,
                    retry_after_secs,
                    ..
                } = event
                {
                    *told.lock().unwrap() = *retry_after_secs;
                }
                parked(event)
            })
            .await;
        let start = tokio::time::Instant::now();
        assert_eq!(seen.calls(), 2);
        while seen.calls() < 3 {
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        (told.into_inner().unwrap().unwrap(), start.elapsed())
    });
    eprintln!("second wait: told {told} s, took {took:?}");
    assert!(told < 60, "not a short wait: {told}");
    assert!(took >= Duration::from_secs(told - 1) && took <= Duration::from_secs(told + 2));
}
