//! Purpose: Follow the later gated calls of a turn whose client left while an approval was open.
//! Invariants: They are refused until a client routes the session again or a new turn starts, and a new route voids an older full access check.
use super::*;

/// Drop the turn's connection with its approval open; how often the tool ran
/// by the time the turn made its last model call.
async fn runs_after_the_client_left(turn: Turn, rounds: usize) -> usize {
    let (file, calls) = (turn.file, turn.calls);
    drop((turn.reader, turn.writer));
    tokio::time::timeout(Duration::from_secs(20), async {
        while calls.load(Ordering::SeqCst) <= rounds {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("the turn goes on without its client");
    turn.task.abort();
    std::fs::read_to_string(file).map_or(0, |ran| ran.lines().count())
}

#[tokio::test]
async fn b9r4_b2_a_retry_after_the_client_left_does_not_run_unasked() {
    let _lock = crate::storage::lock_test_env();
    let mut turn = Turn::with_calls(2, 1, true, true, false).await;
    turn.asked().await;
    assert_eq!(runs_after_the_client_left(turn, 2).await, 0);
}

/// The ACP bridge's own setting, with a TUI attached to the same session.
#[tokio::test]
async fn b9r4_b2_a_retry_after_the_bridge_left_while_a_tui_watches_does_not_run_unasked() {
    let _lock = crate::storage::lock_test_env();
    let mut turn = Turn::with_calls(2, 1, true, false, false).await;
    turn.asked().await;
    let session = turn._fixture.sessions.read().await.keys().next().cloned();
    let (task, stream) = turn._fixture.connect();
    let (reader, mut writer) = stream.into_split();
    let mut reader = BufReader::new(reader);
    send(
        &mut writer,
        json!({"type":"subscribe","id":1,"working_dir":turn._home._home.path(),
            "supports_turn_identity":true,"target_session_id":session}),
    )
    .await;
    until(&mut reader, |e| matches!(e, ServerEvent::Done { id: 1 })).await;
    assert_eq!(runs_after_the_client_left(turn, 2).await, 0);
    task.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn b9r4_b2_the_next_call_of_a_daemon_turn_does_not_run_when_the_bridge_goes_away() {
    let _lock = crate::storage::lock_test_env();
    let mut runs = vec![];
    for _ in 0..10 {
        let mut turn = Turn::with_calls(1, 2, true, false, true).await;
        turn.asked().await;
        let file = turn.file.clone();
        drop((turn.reader, turn.writer));
        // The disconnect may stop such a turn before its next model call.
        tokio::time::sleep(Duration::from_secs(1)).await;
        turn.task.abort();
        runs.push(std::fs::read_to_string(file).map_or(0, |ran| ran.lines().count()));
    }
    assert_eq!(runs, [0; 10]);
}

#[tokio::test]
async fn b9r4_b1_a_retry_after_an_unroute() {
    let _lock = crate::storage::lock_test_env();
    let mut turn = Turn::with_calls(2, 1, true, false, false).await;
    turn.asked().await;
    send(&mut turn.writer, route(false)).await;
    turn.end().await;
    assert_eq!(turn.runs(), 0);
    // The refusal ends with its turn: this one has no client routed.
    send(
        &mut turn.writer,
        json!({"type":"message","id":5,"content":"again"}),
    )
    .await;
    let event = until(&mut turn.reader, |e| {
        matches!(e, ServerEvent::ToolApproval { .. })
            || matches!(turn_payload(e.clone()), ServerEvent::Done { id: 5 })
    })
    .await;
    assert!(
        !matches!(event, ServerEvent::ToolApproval { .. }),
        "{event:?}"
    );
    assert_eq!(turn.runs(), 2);
    turn.task.abort();
}

#[tokio::test]
async fn a_new_route_after_the_client_left_asks_again() {
    let _lock = crate::storage::lock_test_env();
    let mut turn = Turn::with_calls(100, 1, true, false, false).await;
    turn.asked().await;
    send(&mut turn.writer, route(false)).await;
    send(&mut turn.writer, route(true)).await;
    let request_id = turn.asked().await;
    assert_eq!(turn.runs(), 0);
    turn.answer(&request_id, true).await;
    turn.asked().await;
    assert_eq!(turn.runs(), 1);
    turn.task.abort();
}

/// Runs its own tools, like Claude Code: asks through the bound approver.
#[derive(Clone, Default)]
struct Native {
    bindings: Arc<std::sync::Mutex<Vec<jcode_provider_core::ToolApprovalBinding>>>,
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
        let bound = self.bindings.lock().unwrap().last().cloned();
        let approver = bound.and_then(|bound| bound.approver);
        Ok(Box::pin(stream::once(async move {
            if let Some(approver) = approver {
                approver("native".into(), "Bash".into(), json!({"command": "x"})).await;
            }
            Ok(StreamEvent::MessageEnd {
                stop_reason: Some("end_turn".into()),
            })
        })))
    }
    fn name(&self) -> &str {
        "native-approval-test"
    }
    fn fork(&self) -> Arc<dyn Provider> {
        Arc::new(self.clone())
    }
    fn handles_tools_internally(&self) -> bool {
        true
    }
    fn bind_tool_approval(&self, binding: jcode_provider_core::ToolApprovalBinding) {
        self.bindings.lock().unwrap().push(binding);
    }
}

/// The host was asked before the new prompt routed without full access.
#[tokio::test]
async fn b9r4_a5_a_stale_full_access_answer_grants_nothing_after_a_new_route() {
    let _lock = crate::storage::lock_test_env();
    let home = IsolatedReloadRecoveryEnv::new();
    let provider = Native::default();
    let fixture =
        SystemPromptSocketFixture::with_provider(Arc::new(provider.clone()), Arc::default());
    let (task, stream) = fixture.connect();
    let (reader, mut writer) = stream.into_split();
    let mut reader = BufReader::new(reader);
    send(
        &mut writer,
        json!({"type":"subscribe","id":1,"working_dir":home._home.path(),"supports_turn_identity":true}),
    )
    .await;
    until(&mut reader, |e| matches!(e, ServerEvent::Done { id: 1 })).await;
    let mut checked = route(true);
    checked["checks_access"] = json!(true);
    send(&mut writer, checked).await;
    let answer = |request_id: String, allow: bool| json!({"type":"tool_approval_response","id":9,"request_id":request_id,"allow":allow});
    for id in [4, 5] {
        send(
            &mut writer,
            json!({"type":"message","id":id,"content":"run it"}),
        )
        .await;
        if id == 4 {
            let event = until(&mut reader, |e| {
                matches!(e, ServerEvent::FullAccessCheck { .. })
            })
            .await;
            let ServerEvent::FullAccessCheck { request_id } = event else {
                unreachable!()
            };
            send(&mut writer, route(true)).await;
            send(&mut writer, answer(request_id, true)).await;
        }
        let event = until(&mut reader, |e| {
            matches!(e, ServerEvent::ToolApproval { .. })
        })
        .await;
        let ServerEvent::ToolApproval { request_id, .. } = event else {
            unreachable!()
        };
        send(&mut writer, answer(request_id, false)).await;
        until(
            &mut reader,
            |e| matches!(turn_payload(e.clone()), ServerEvent::Done { id: done } if done == id),
        )
        .await;
    }
    task.abort();
    let bindings = provider.bindings.lock().unwrap();
    let access: Vec<_> = bindings.iter().map(|bound| bound.full_access).collect();
    assert_eq!(access, [false, false]);
}
