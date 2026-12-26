//! Purpose: Follow the later gated calls of a turn whose client left while an approval was open.
//! Invariants: They are refused until a client routes the session again or a user's prompt starts a turn, and a new route voids an older full access check.
use super::*;

type Side = (
    BufReader<crate::transport::ReadHalf>,
    crate::transport::WriteHalf,
    tokio::task::JoinHandle<Result<()>>,
);

async fn session_id(turn: &Turn) -> String {
    let sessions = turn._fixture.sessions.read().await;
    sessions.keys().next().cloned().unwrap()
}

/// A TUI attached to the same session.
async fn tui(turn: &Turn) -> Side {
    let session = session_id(turn).await;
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
    (reader, writer, task)
}

/// Wait until the turn whose last model call is number `calls` is over.
async fn model_calls(turn: &Turn, calls: usize) {
    tokio::time::timeout(Duration::from_secs(120), async {
        while turn.calls.load(Ordering::SeqCst) < calls {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        let agent = turn._fixture.sessions.read().await.values().next().cloned();
        let released = agent.unwrap().lock().await.turn_release_signal();
        released.wait().await;
    })
    .await
    .expect("the session makes its model calls and its turn ends");
}

/// Drop the turn's connection with its approval open; how often the tool ran
/// by the time the turn made its last model call.
async fn runs_after_the_client_left(turn: Turn, rounds: usize) -> usize {
    let (file, calls) = (turn.file, turn.calls);
    drop((turn.reader, turn.writer));
    tokio::time::timeout(Duration::from_secs(120), async {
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
    let (_reader, _writer, task) = tui(&turn).await;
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
    // No turn the daemon or a client starts by itself lifts the refusal.
    let session = session_id(&turn).await;
    let poke = crate::todo::build_auto_poke_message(1);
    let automatic = [
        json!({"type":"notify_session","id":5,"session_id":session,"message":"wake"}),
        json!({"type":"message","id":6,"content":"","system_reminder":"continue"}),
        json!({"type":"message","id":7,"content":poke}),
    ];
    for (n, request) in automatic.into_iter().enumerate() {
        send(&mut turn.writer, request.clone()).await;
        let done = 5 + n as u64;
        until(
            &mut turn.reader,
            |e| matches!(turn_payload(e.clone()), ServerEvent::Done { id } if id == done),
        )
        .await;
        model_calls(&turn, 3 * (n + 2)).await;
        assert_eq!(turn.runs(), 0, "{request}");
    }
    // A user's prompt does; no client is routed, so nobody is asked.
    send(
        &mut turn.writer,
        json!({"type":"message","id":8,"content":"again"}),
    )
    .await;
    let event = until(&mut turn.reader, |e| {
        matches!(e, ServerEvent::ToolApproval { .. })
            || matches!(turn_payload(e.clone()), ServerEvent::Done { id: 8 })
    })
    .await;
    assert!(
        !matches!(event, ServerEvent::ToolApproval { .. }),
        "{event:?}"
    );
    assert_eq!(turn.runs(), 2);
    turn.task.abort();
}

/// The user moves a call to the background with its card open and the turn
/// ends. The refusal of that call then wakes the session. How often it ran.
async fn runs_in_its_own_wake(unroute: bool) -> usize {
    let mut bus = crate::bus::Bus::global().subscribe();
    let mut turn = Turn::start(true, false).await;
    turn.asked().await;
    send(&mut turn.writer, json!({"type":"background_tool","id":3})).await;
    turn.end().await;
    let session = session_id(&turn).await;
    let (_reader, _writer, task) = tui(&turn).await;
    if unroute {
        send(&mut turn.writer, route(false)).await;
    } else {
        // Ends the connection as a lost client does, but keeps `turn` whole.
        tokio::io::AsyncWriteExt::shutdown(&mut turn.writer)
            .await
            .unwrap();
    }
    let completed = tokio::time::timeout(Duration::from_secs(120), async {
        loop {
            if let Ok(crate::bus::BusEvent::BackgroundTaskCompleted(done)) = bus.recv().await
                && done.session_id == session
            {
                return done;
            }
        }
    })
    .await
    .expect("the refused call completes");
    // What the daemon's bus monitor does with that completion.
    let now = Instant::now();
    let (event_tx, _attached) = mpsc::unbounded_channel();
    let member = SwarmMember {
        session_id: session.clone(),
        event_tx,
        event_txs: HashMap::new(),
        working_dir: None,
        swarm_id: None,
        swarm_enabled: false,
        status: "ready".into(),
        detail: None,
        task_label: None,
        friendly_name: None,
        report_back_to_session_id: None,
        latest_completion_report: None,
        role: "agent".into(),
        joined_at: now,
        last_status_change: now,
        is_headless: false,
        output_tail: None,
        todo_progress: None,
        todo_items: vec![],
        runtime: Default::default(),
    };
    crate::server::background_tasks::dispatch_background_task_completion(
        &completed,
        &turn._fixture.sessions,
        &Arc::default(),
        &Arc::new(RwLock::new(HashMap::from([(session, member)]))),
        &Arc::default(),
        &Arc::default(),
        &Arc::default(),
        &tokio::sync::broadcast::channel(16).0,
    )
    .await;
    model_calls(&turn, 4).await;
    task.abort();
    turn.task.abort();
    turn.runs()
}

#[tokio::test]
async fn b9r5_1_a_backgrounded_question_refused_by_the_loss_does_not_run_in_its_own_wake() {
    let _lock = crate::storage::lock_test_env();
    assert_eq!(runs_in_its_own_wake(false).await, 0);
}

#[tokio::test]
async fn b9r5_1_a_backgrounded_question_refused_by_an_unroute_does_not_run_in_its_own_wake() {
    let _lock = crate::storage::lock_test_env();
    assert_eq!(runs_in_its_own_wake(true).await, 0);
}

#[tokio::test]
async fn a_wake_after_a_loss_with_nothing_open_runs_as_the_host_left_it() {
    let _lock = crate::storage::lock_test_env();
    let mut runs = vec![];
    for full in [true, false] {
        let mut turn = Turn::start(true, false).await;
        let request_id = turn.asked().await;
        turn.answer(&request_id, true).await;
        turn.end().await;
        assert_eq!(turn.runs(), 1);
        let mut access = route(true);
        access["full_access"] = json!(full);
        access["id"] = json!(70);
        send(&mut turn.writer, access).await;
        until(&mut turn.reader, |e| {
            matches!(e, ServerEvent::ToolApprovalState { id: 70, .. })
        })
        .await;
        let session = session_id(&turn).await;
        let (_reader, mut writer, task) = tui(&turn).await;
        tokio::io::AsyncWriteExt::shutdown(&mut turn.writer)
            .await
            .unwrap();
        // The route goes with the connection.
        tokio::time::sleep(Duration::from_millis(500)).await;
        send(
            &mut writer,
            json!({"type":"notify_session","id":5,"session_id":session,"message":"wake"}),
        )
        .await;
        model_calls(&turn, 4).await;
        runs.push((full, turn.runs()));
        task.abort();
        turn.task.abort();
    }
    assert_eq!(runs, [(true, 2), (false, 1)]);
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

/// A client lost with its approval open and a terminal attached; the turn is over.
async fn marked() -> (Turn, Side) {
    let mut turn = Turn::start(true, false).await;
    turn.asked().await;
    let side = tui(&turn).await;
    tokio::io::AsyncWriteExt::shutdown(&mut turn.writer)
        .await
        .unwrap();
    model_calls(&turn, 2).await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(turn.runs(), 0);
    (turn, side)
}

/// How often the gated call ran in the turn that `request` starts.
async fn runs_after(request: serde_json::Value) -> usize {
    let (turn, mut side) = marked().await;
    send(&mut side.1, request).await;
    model_calls(&turn, 4).await;
    side.2.abort();
    turn.task.abort();
    turn.runs()
}

#[tokio::test]
async fn b9r6_3_only_a_prompt_a_person_typed_lifts_the_refusal() {
    let _lock = crate::storage::lock_test_env();
    let looped = "[Timed loop: 3000s remaining] Continue the task.";
    let overnight = "Overnight auto-poke for run `r1`. Continue the overnight run.";
    let notice = "**Background task** `ab12` · `bash` failed\n\nWhy did this fail? Run it again.";
    let mut runs = vec![];
    for (content, typed) in [
        (looped, None),
        (overnight, None),
        ("resent by the terminal", Some(false)),
        (notice, None),
        (notice, Some(true)),
        (looped, Some(true)),
        ("go on", None),
    ] {
        let mut request = json!({"type":"message","id":8,"content":content});
        if let Some(typed) = typed {
            request["typed"] = json!(typed);
        }
        runs.push(runs_after(request).await);
    }
    assert_eq!(runs, [0, 0, 0, 0, 1, 1, 1]);
}

#[tokio::test]
async fn b9r6_1_a_refused_prompt_does_not_lift_the_refusal() {
    let _lock = crate::storage::lock_test_env();
    let (turn, mut side) = marked().await;
    send(
        &mut side.1,
        json!({"type":"message","id":8,"content":"use it","active_skill":"not-installed"}),
    )
    .await;
    until(&mut side.0, |e| {
        matches!(e, ServerEvent::Error { id: 8, .. })
    })
    .await;
    let session = session_id(&turn).await;
    send(
        &mut side.1,
        json!({"type":"notify_session","id":9,"session_id":session,"message":"wake"}),
    )
    .await;
    model_calls(&turn, 4).await;
    side.2.abort();
    turn.task.abort();
    assert_eq!(turn.runs(), 0);
}

/// F-B9-5: the card was open longer than the 3 s foreground budget.
#[tokio::test]
async fn the_time_a_person_takes_to_answer_does_not_move_the_call_to_the_background() {
    let _lock = crate::storage::lock_test_env();
    let mut turn = Turn::start(true, false).await;
    let request_id = turn.asked().await;
    tokio::time::sleep(Duration::from_millis(3500)).await;
    assert_eq!(turn.calls.load(Ordering::SeqCst), 1, "the turn went on");
    turn.answer(&request_id, true).await;
    turn.end().await;
    assert_eq!(turn.runs(), 1);
    turn.task.abort();
}

/// F-B9-7: a prompt from the phone lifts the refusal like a typed one.
#[tokio::test]
async fn a_phone_prompt_lifts_the_refusal() {
    let _lock = crate::storage::lock_test_env();
    let (turn, side) = marked().await;
    let session = session_id(&turn).await;
    crate::server::jade_relay::deliver_to_launched_session(
        &session,
        "go on",
        &turn._fixture.sessions,
        Arc::default(),
    )
    .await
    .unwrap();
    assert_eq!(turn.runs(), 1);
    side.2.abort();
    turn.task.abort();
}

#[path = "tool_approvals_setup.rs"]
mod setup;
