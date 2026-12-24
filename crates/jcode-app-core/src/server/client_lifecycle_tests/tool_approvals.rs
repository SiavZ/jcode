//! Purpose: Lose, replace and answer the route of an approval that a real tool call waits for.
//! Invariants: An asked call runs only after an explicit allow; a call in a session no client routed runs unasked.
use super::super::system_prompt::SystemPromptSocketFixture;
use super::*;

/// In each turn the first `rounds` replies hold `each` gated `bash` calls, and
/// every call appends one line to a file.
#[derive(Clone)]
struct GatedCall {
    rounds: usize,
    each: usize,
    calls: Arc<std::sync::atomic::AtomicUsize>,
    file: std::path::PathBuf,
}

#[async_trait]
impl Provider for GatedCall {
    async fn complete(
        &self,
        _: &[Message],
        _: &[ToolDefinition],
        _: &str,
        _: Option<&str>,
    ) -> Result<EventStream> {
        let round = self.calls.fetch_add(1, Ordering::SeqCst);
        let events = if round % (self.rounds + 1) < self.rounds {
            let command = format!("echo ran >> '{}'", self.file.display());
            let mut events = vec![];
            for call in 0..self.each {
                events.extend([
                    StreamEvent::ToolUseStart {
                        id: format!("gated-{round}-{call}"),
                        name: "bash".into(),
                    },
                    StreamEvent::ToolInputDelta(json!({"command": command}).to_string()),
                    StreamEvent::ToolUseEnd,
                ]);
            }
            events.push(StreamEvent::MessageEnd {
                stop_reason: Some("tool_use".into()),
            });
            events
        } else {
            vec![
                StreamEvent::TextDelta("done".into()),
                StreamEvent::MessageEnd {
                    stop_reason: Some("end_turn".into()),
                },
            ]
        };
        Ok(Box::pin(stream::iter(events.into_iter().map(Ok))))
    }
    fn name(&self) -> &str {
        "gated-call-test"
    }
    fn fork(&self) -> Arc<dyn Provider> {
        Arc::new(self.clone())
    }
}

/// What the ACP bridge sends at the start and the end of each prompt.
fn route(enabled: bool) -> serde_json::Value {
    json!({"type":"set_tool_approval","id":0,"enabled":enabled,"full_access":false,"checks_access":false})
}

struct Turn {
    file: std::path::PathBuf,
    calls: Arc<std::sync::atomic::AtomicUsize>,
    reader: BufReader<crate::transport::ReadHalf>,
    writer: crate::transport::WriteHalf,
    task: tokio::task::JoinHandle<Result<()>>,
    _fixture: SystemPromptSocketFixture,
    _home: IsolatedReloadRecoveryEnv,
}

impl Turn {
    /// A turn that calls the gated tool, in a session this client routes or not.
    async fn start(routed: bool, continue_on_disconnect: bool) -> Self {
        Self::with_calls(1, 1, routed, continue_on_disconnect, false).await
    }

    /// `daemon`: the daemon owns the turn, as after a wake.
    async fn with_calls(
        rounds: usize,
        each: usize,
        routed: bool,
        continue_on_disconnect: bool,
        daemon: bool,
    ) -> Self {
        let home = IsolatedReloadRecoveryEnv::new();
        let file = home._home.path().join("gated.txt");
        let calls = Arc::default();
        let fixture = SystemPromptSocketFixture::with_provider(
            Arc::new(GatedCall {
                rounds,
                each,
                calls: Arc::clone(&calls),
                file: file.clone(),
            }),
            Arc::default(),
        );
        let (task, stream) = fixture.connect();
        let (reader, mut writer) = stream.into_split();
        let mut reader = BufReader::new(reader);
        send(
            &mut writer,
            json!({"type":"subscribe","id":1,"working_dir":home._home.path(),
                "supports_turn_identity":true,"continue_on_disconnect":continue_on_disconnect}),
        )
        .await;
        until(&mut reader, |e| matches!(e, ServerEvent::Done { id: 1 })).await;
        if routed {
            send(&mut writer, route(true)).await;
        }
        let request = if daemon {
            let session = fixture.sessions.read().await.keys().next().cloned();
            json!({"type":"notify_session","id":3,"session_id":session,"message":"wake"})
        } else {
            json!({"type":"message","id":4,"content":"run it"})
        };
        send(&mut writer, request).await;
        Self {
            file,
            calls,
            reader,
            writer,
            task,
            _fixture: fixture,
            _home: home,
        }
    }

    /// The id of the approval the tool waits for.
    async fn asked(&mut self) -> String {
        let event = until(&mut self.reader, |e| {
            matches!(e, ServerEvent::ToolApproval { .. }) || ended(e)
        })
        .await;
        let ServerEvent::ToolApproval { request_id, .. } = event else {
            panic!("not asked: {event:?}")
        };
        request_id
    }

    async fn answer(&mut self, request_id: &str, allow: bool) {
        send(
            &mut self.writer,
            json!({"type":"tool_approval_response","id":9,"request_id":request_id,"allow":allow}),
        )
        .await;
    }

    async fn end(&mut self) {
        until(&mut self.reader, ended).await;
    }

    /// How often the tool ran.
    fn runs(&self) -> usize {
        std::fs::read_to_string(&self.file).map_or(0, |ran| ran.lines().count())
    }
}

fn ended(event: &ServerEvent) -> bool {
    matches!(turn_payload(event.clone()), ServerEvent::Done { id: 4 })
}

#[tokio::test]
async fn b9r3_control_an_open_approval_holds_the_tool() {
    let _lock = crate::storage::lock_test_env();
    let mut turn = Turn::start(true, false).await;
    turn.asked().await;
    tokio::time::sleep(Duration::from_millis(700)).await;
    assert_eq!(turn.runs(), 0, "ran before any answer");
    turn.task.abort();
}

#[tokio::test]
async fn b9r3_a_new_prompt_does_not_run_the_tool_the_user_is_asked_about() {
    let _lock = crate::storage::lock_test_env();
    for allow in [false, true] {
        let mut turn = Turn::start(true, false).await;
        let request_id = turn.asked().await;
        send(&mut turn.writer, route(true)).await;
        send(&mut turn.writer, route(true)).await;
        tokio::time::sleep(Duration::from_millis(700)).await;
        assert_eq!(turn.runs(), 0, "ran before any answer");
        turn.answer(&request_id, allow).await;
        turn.end().await;
        assert_eq!(turn.runs(), usize::from(allow));
        turn.task.abort();
    }
}

#[tokio::test]
async fn b9r3_the_tool_does_not_run_when_the_bridge_goes_away() {
    let _lock = crate::storage::lock_test_env();
    for continue_on_disconnect in [false, true] {
        let mut turn = Turn::start(true, continue_on_disconnect).await;
        turn.asked().await;
        let file = turn.file.clone();
        let calls = Arc::clone(&turn.calls);
        drop((turn.reader, turn.writer));
        tokio::time::sleep(Duration::from_secs(2)).await;
        assert!(!file.exists(), "ran, continue: {continue_on_disconnect}");
        if continue_on_disconnect {
            // Refused, not stuck: the retained turn went on to its next model call.
            assert_eq!(calls.load(Ordering::SeqCst), 2);
        }
        turn.task.abort();
    }
}

#[tokio::test]
async fn an_approval_whose_client_stops_routing_is_refused() {
    let _lock = crate::storage::lock_test_env();
    let mut turn = Turn::start(true, false).await;
    turn.asked().await;
    send(&mut turn.writer, route(false)).await;
    turn.end().await;
    assert_eq!(turn.runs(), 0);
    turn.task.abort();
}

#[tokio::test]
async fn a_tool_call_with_no_client_routed_still_runs_unasked() {
    let _lock = crate::storage::lock_test_env();
    let mut turn = Turn::start(false, false).await;
    let event = until(&mut turn.reader, |e| {
        matches!(e, ServerEvent::ToolApproval { .. }) || ended(e)
    })
    .await;
    assert!(ended(&event), "asked: {event:?}");
    assert_eq!(turn.runs(), 1);
    turn.task.abort();
}

#[path = "tool_approvals_lost.rs"]
mod lost;
