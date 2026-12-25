//! Purpose: Verify an ACP session ends on the newest model, effort and route the daemon reported.
//! Invariants: Accounts are synthetic. Protocol fixtures use private streams and never contact a daemon or provider.
use super::*;

fn effort(id: u64, model: Value) -> ServerEvent {
    serde_json::from_value(
        json!({"type":"reasoning_effort_changed","id":id,"effort":"high","model":model}),
    )
    .unwrap()
}

fn gemini(model: &str) -> Value {
    json!({"model":model,"provider":"Antigravity","api_method":"antigravity","available":true,"detail":""})
}

async fn with_gemini(session: &DaemonSession) {
    let mut state = session.ui_state.lock().await;
    for model in ["gemini-low", "gemini-medium"] {
        let route = serde_json::from_value(gemini(model)).unwrap();
        state.available_model_routes.push(route);
    }
}

/// What the session is on once everything set aside is read again.
async fn settled(session: &DaemonSession) -> String {
    while !session.deferred.lock().unwrap().is_empty() {
        let event = session.read_event().await.unwrap();
        session.ui_state.lock().await.apply_model_event(&event);
    }
    current(session).await
}

/// The client does not read, so the idle reader is stuck writing an older catalog.
#[tokio::test]
async fn an_older_report_in_the_idle_readers_hands_does_not_undo_a_change() {
    let (session, daemon) = on_home();
    let session = Arc::new(session);
    let mut runtime = AcpRuntime::new(AcpProfile::Extended, ProviderChoice::Claude, None, None);
    let (output, mut capture) = tokio::io::duplex(16);
    runtime.stdout = Arc::new(Mutex::new(Box::new(output)));
    let sessions = &runtime.sessions;
    sessions
        .lock()
        .await
        .insert("fixture".into(), Arc::clone(&session));
    let (_read, mut write) = daemon.into_split();
    let older = json!({"type":"available_models_updated","provider_name":"Claude Code",
        "provider_model":MODEL,"available_models":[MODEL, OTHER_MODEL],
        "available_model_routes":cli_routes()});
    emit(&mut write, older).await;
    runtime.spawn_idle_events(Arc::clone(&session));
    // It took the catalog: its raw copy started to go out.
    let mut first = [0; 1];
    tokio::io::AsyncReadExt::read_exact(&mut capture, &mut first)
        .await
        .unwrap();
    let choice = id_of(cli_route(Some(BACKUP), OTHER_MODEL));
    session.prompt_running.store(true, Ordering::SeqCst);
    emit(&mut write, json!(changed(7, OTHER_MODEL, "Claude Code"))).await;
    set_session_model(&session, 7, &choice, true).await.unwrap();
    // The client reads again, until the reader is done with the catalog.
    let mut output = BufReader::new(capture);
    let mut catalog = String::new();
    output.read_line(&mut catalog).await.unwrap();
    assert_eq!(told(&mut output).await, json!(choice));
    assert_eq!(current(&session).await, choice);
    sessions.lock().await.clear();
}

#[tokio::test]
async fn a_late_effort_reply_that_switches_the_model_is_shown() {
    let (session, _daemon) = on_home();
    let session = Arc::new(session);
    let mut runtime = AcpRuntime::new(AcpProfile::Standard, ProviderChoice::Claude, None, None);
    let (output, _capture) = tokio::io::duplex(1 << 20);
    runtime.stdout = Arc::new(Mutex::new(Box::new(output)));
    let mut mapper = EventMapper::new("fixture".into(), AcpProfile::Standard);
    let late = effort(8, json!(OTHER_MODEL));
    runtime
        .forward_daemon_event(&session, &mut mapper, late)
        .await
        .unwrap();
    let state = session.ui_state.lock().await;
    assert_eq!(state.reasoning_effort.as_deref(), Some("high"));
    assert_eq!(
        state.current_model_id().unwrap(),
        id_of(cli_route(Some(HOME), OTHER_MODEL))
    );
}

#[tokio::test]
async fn an_effort_the_daemon_refuses_late_is_taken_back() {
    let mut state = cli_state();
    state.reasoning_effort = Some("max".into());
    state.deferred_effort = Some((8, Some("low".into())));
    let refused = |id| {
        serde_json::from_value(json!({"type":"reasoning_effort_changed","id":id,"error":"no"}))
            .unwrap()
    };
    assert!(!state.apply_model_event(&refused(7)));
    assert!(state.apply_model_event(&refused(8)));
    assert_eq!(state.reasoning_effort.as_deref(), Some("low"));
}

#[tokio::test]
async fn an_effort_reply_keeps_the_provider_an_older_report_named() {
    let (session, daemon) = on_home();
    with_gemini(&session).await;
    let (_read, mut write) = daemon.into_split();
    emit(&mut write, json!(changed(0, "gemini-low", "Antigravity"))).await;
    emit(&mut write, json!(effort(8, json!("gemini-medium")))).await;
    assert!(wait_for_effort_changed(&session, 8).await.unwrap());
    assert_eq!(settled(&session).await, id_of(gemini("gemini-medium")));
}

#[tokio::test]
async fn a_late_model_reply_does_not_undo_a_newer_effort_change() {
    let (session, daemon) = on_home();
    with_gemini(&session).await;
    let (_read, mut write) = daemon.into_split();
    // A turn holds the agent; at its end the daemon answers both in order.
    set_session_model(&session, 7, &id_of(gemini("gemini-low")), true)
        .await
        .unwrap();
    emit(&mut write, json!(changed(7, "gemini-low", "Antigravity"))).await;
    emit(&mut write, json!(effort(8, json!("gemini-medium")))).await;
    assert!(wait_for_effort_changed(&session, 8).await.unwrap());
    assert_eq!(settled(&session).await, id_of(gemini("gemini-medium")));
    let state = session.ui_state.lock().await;
    assert_eq!(state.reasoning_effort.as_deref(), Some("high"));
}

#[tokio::test]
async fn an_effort_reply_back_to_the_shown_model_stands() {
    let (session, daemon) = on_home();
    let (_read, mut write) = daemon.into_split();
    emit(&mut write, json!(changed(0, OTHER_MODEL, "Claude Code"))).await;
    emit(&mut write, json!(effort(8, json!(MODEL)))).await;
    assert!(wait_for_effort_changed(&session, 8).await.unwrap());
    let home = id_of(cli_route(Some(HOME), MODEL));
    assert_eq!(settled(&session).await, home);
}

/// Every report spells out the upstream a route pins, so one without it says
/// that another client took the pin away.
#[test]
fn a_report_of_the_same_model_without_the_pin_ends_the_pinned_route() {
    let pinned = json!({"model":"vendor/m","provider":"Fireworks","api_method":"openrouter","available":true,"detail":""});
    for selected in [Some(selection(pinned.clone())), None] {
        let mut state = SessionUiState::from_history_fields(
            Some("OpenRouter".into()),
            Some("vendor/m@Fireworks".into()),
            vec!["vendor/m".into()],
            vec![serde_json::from_value(pinned.clone()).unwrap()],
            None,
        );
        state.select_route(selected);
        assert!(state.apply_model_event(&changed(0, "vendor/m@Fireworks", "OpenRouter")));
        assert_eq!(state.current_model_id().unwrap(), id_of(pinned.clone()));
        // Another model, another upstream or none is a change.
        for other in ["vendor/n", "vendor/m@Groq", "vendor/m"] {
            let mut state = state.clone();
            assert!(state.apply_model_event(&changed(0, other, "OpenRouter")));
            assert_eq!(state.current_model_id().unwrap(), other);
        }
    }
}
