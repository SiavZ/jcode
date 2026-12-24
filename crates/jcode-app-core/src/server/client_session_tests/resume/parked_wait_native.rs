// Purpose: Prove work a provider ran without a tool start is never repeated after a restart, and a short second wait stays short.
// Invariants: The bash tool, the server driver and the restart are real; only the provider is a fake.
use super::parked_wait_attach::real_daemon;
use super::*;
use crate::provider::{NativeToolResult, NativeToolResultSender};

/// Reports work the way Cursor and hosted tools do, with no `ToolUseStart`.
/// Script per request: 'C' a jcode tool then the limit, 'O' the same then an
/// overload, 'G' a generated image, 'P' hosted code execution or 'W' a hosted
/// web search and then the limit, 'L' the limit, 'V' an overload, else an answer.
#[derive(Clone)]
struct Native {
    name: &'static str,
    script: &'static str,
    /// The command appends one line here each time it runs.
    effect: std::path::PathBuf,
    calls: Arc<StdMutex<usize>>,
    results: Arc<StdMutex<Option<mpsc::Receiver<NativeToolResult>>>>,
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
            results: Arc::new(StdMutex::new(Some(results))),
            results_tx,
        })
    }

    fn restarted(&self) -> Arc<Self> {
        let (results_tx, results) = mpsc::channel(8);
        Arc::new(Self {
            results: Arc::new(StdMutex::new(Some(results))),
            results_tx,
            ..self.clone()
        })
    }

    fn calls(&self) -> usize {
        *self.calls.lock().unwrap()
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
        let hosted = |name: &str| StreamEvent::ProviderNative {
            provider: "anthropic".into(),
            item: json!({"type":"server_tool_use","id":"s1","name":name,"input":{}}),
        };
        let work = match kind {
            'C' | 'O' => Some(StreamEvent::NativeToolCall {
                request_id: format!("n{call}"),
                tool_name: "bash".into(),
                input: json!({
                    "command": format!("echo deployed >> '{}'", self.effect.display()),
                    "intent": "deploy",
                }),
            }),
            'G' => Some(StreamEvent::GeneratedImage {
                id: "i1".into(),
                path: "image.png".into(),
                metadata_path: None,
                output_format: "png".into(),
                revised_prompt: None,
            }),
            'P' => Some(hosted("code_execution")),
            'W' => Some(hosted("web_search")),
            _ => None,
        };
        let results = self.results.clone();
        Ok(Box::pin(async_stream::stream! {
            if let Some(work) = work {
                yield Ok(work);
            }
            if matches!(kind, 'C' | 'O') {
                let mut results = results.lock().unwrap().take().unwrap();
                results.recv().await.unwrap();
            }
            match kind {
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

    fn native_result_sender(&self) -> Option<NativeToolResultSender> {
        Some(self.results_tx.clone())
    }

    fn fork(&self) -> Arc<dyn Provider> {
        Arc::new(self.clone())
    }
}

/// Park a server turn in real time, because a real tool runs, then die.
fn park_native(provider: &Arc<Native>) -> String {
    let id = idle_session();
    real_daemon(provider, move |server| async move {
        let mut client = Client::connect(&server, &id, &[]).await;
        client.until(attached).await;
        tokio::time::sleep(Duration::from_millis(500)).await;
        let swarm = context(&server);
        assert!(run_live_turn_if_idle(&id, "deploy", None, &server.sessions, swarm).await);
        let wait = tokio::time::timeout(Duration::from_secs(60), client.until(parked));
        wait.await.expect("the turn parks");
        std::mem::forget(client); // A client that leaves before the daemon dies ends the wait.
        id
    })
}

/// F1a: committed work marks the turn whichever event reports it. A hosted
/// web search only reads, so its turn is still retried.
#[test]
fn b8d3_1_committed_work_then_limit() {
    let mut wrong = Vec::new();
    for (case, name, script, asked) in [
        ("b8d3_1a", "cursor", "C", 1),
        ("b8d3_1d", "openai", "G", 1),
        ("b8d3_1e", "claude", "P", 1),
        ("search", "claude", "W", 2),
    ] {
        let _sandbox = crate::auth::test_sandbox::AuthTestSandbox::new().unwrap();
        let provider = Native::new(name, script);
        let id = park_native(&provider);
        assert_eq!(provider.effects(), usize::from(script == "C"), "{case}");
        let told: Vec<String> = daemon(&provider.restarted(), move |server| async move {
            let mut client = Client::connect(&server, &id, &[]).await;
            let lines = lines(&mut client, DAY / 2).await;
            let ended = lines.into_iter().filter(|(_, resumes)| !resumes);
            ended.map(|(message, _)| message).collect()
        });
        eprintln!("{case}: {} requests, told {told:?}", provider.calls());
        let refused = told == [NOT_CONTINUED];
        if provider.calls() != asked || refused != (asked == 1) {
            wrong.push(case);
        }
    }
    assert_eq!(wrong, Vec::<&str>::new());
}

/// F1a: the command a Cursor turn ran does not run again after the restart.
#[test]
fn b8d3_1g_cursor_effect_twice() {
    let _sandbox = crate::auth::test_sandbox::AuthTestSandbox::new().unwrap();
    let provider = Native::new("cursor", "OO");
    let id = park_native(&provider);
    assert_eq!(provider.effects(), 1);
    let seen = provider.clone();
    daemon(&provider.restarted(), move |server| async move {
        let mut client = Client::connect(&server, &id, &[]).await;
        client.until(attached).await;
        let start = tokio::time::Instant::now();
        while seen.calls() < 2 && start.elapsed() < Duration::from_secs(600) {
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        // A resent prompt runs its command in real time: keep the paused clock
        // still until the command had its chance.
        let real = Instant::now();
        while seen.calls() > 1 && seen.effects() < 2 && real.elapsed() < Duration::from_secs(10) {
            std::thread::sleep(Duration::from_millis(1));
            tokio::task::yield_now().await;
        }
    });
    assert_eq!(provider.effects(), 1, "the command ran again");
    assert_eq!(provider.calls(), 1);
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
