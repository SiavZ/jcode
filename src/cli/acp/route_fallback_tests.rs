//! Purpose: Verify an ACP session never reports the route of a model the daemon has left.
//! Invariants: Accounts are synthetic. Protocol fixtures use private streams and never contact a daemon or provider.
//! Outbound module/file tree:
//! src/cli/acp/route_fallback_tests.rs
//! ├── src/cli/acp/assigned_account_tests.rs
//! ├── src/cli/acp/model_order_tests.rs
//! └── src/cli/acp/route_pin_tests.rs
use super::*;

#[tokio::test]
async fn auth_never_again_a_refusal_after_a_model_fallback_does_not_revive_the_old_route() {
    let catalog: ServerEvent = serde_json::from_value(json!({"type":"available_models_updated",
        "provider_name":"Claude Code","provider_model":OTHER_MODEL,
        "available_models":[MODEL, OTHER_MODEL],"available_model_routes":cli_routes()}))
    .unwrap();
    // The daemon moves to another model while the change waits, and says so either way.
    for fallback in [changed(0, OTHER_MODEL, "Claude Code"), catalog] {
        let (session, _daemon) = on_home();
        let backup = id_of(cli_route(Some(BACKUP), MODEL));
        set_session_model(&session, 7, &backup, true).await.unwrap();
        let mut state = session.ui_state.lock().await;
        assert!(state.apply_model_event(&fallback));
        let refused: ServerEvent = serde_json::from_value(json!({"type":"model_changed","id":7,
            "model":OTHER_MODEL,"error":"account unavailable"}))
        .unwrap();
        assert!(state.apply_model_event(&refused));
        assert_eq!(
            state.current_model_id().unwrap(),
            id_of(cli_route(Some(HOME), OTHER_MODEL)),
            "the session runs on the fallback model"
        );
    }
}

#[cfg(unix)]
#[tokio::test]
async fn auth_never_again_a_restart_after_a_model_fallback_does_not_revive_the_old_route() {
    let (old, _daemon) = on_home();
    {
        let mut state = old.ui_state.lock().await;
        state.model = Some(OTHER_MODEL.into());
        state.select_route(Some(selection(cli_route(Some(HOME), OTHER_MODEL))));
    }
    let backup = id_of(cli_route(Some(BACKUP), OTHER_MODEL));
    set_session_model(&old, 7, &backup, true).await.unwrap();
    // The fallback lands on the model the next daemon restores.
    let fallback = changed(0, MODEL, "Claude Code");
    assert!(old.ui_state.lock().await.apply_model_event(&fallback));
    let (_runtime, _session, routed, mut output) =
        reattached(old, Some("account unavailable")).await;
    assert_eq!(routed.lock().unwrap().len(), 1);
    assert_eq!(
        told(&mut output).await,
        id_of(cli_route(Some(HOME), MODEL)),
        "the client must not be told a route of a model the daemon does not run"
    );
}

#[tokio::test]
async fn auth_never_again_an_effort_reply_keeps_the_route_only_for_its_model() {
    // Same model: the default login's route tells a kept route from the account's own.
    for (replied, account) in [(MODEL, None), (OTHER_MODEL, Some(HOME))] {
        let (session, daemon) = on_home();
        session.ui_state.lock().await.selected_route = Some(selection(cli_route(None, MODEL)));
        let (_read, mut write) = daemon.into_split();
        let reply = json!({"type":"reasoning_effort_changed","id":7,"effort":"high",
            "model":replied});
        emit(&mut write, json!(catalog(MODEL))).await;
        emit(&mut write, reply).await;
        assert!(wait_for_effort_changed(&session, 7).await.unwrap());
        let older = session.read_event().await.unwrap();
        assert!(session.ui_state.lock().await.apply_model_event(&older));
        assert_eq!(current(&session).await, id_of(cli_route(account, replied)));
    }
}

fn catalog(model: &str) -> ServerEvent {
    serde_json::from_value(json!({"type":"available_models_updated",
        "provider_name":"Claude Code","provider_model":model,
        "available_models":["listed-later"],"available_model_routes":cli_routes()}))
    .unwrap()
}

/// Answer change 7 to `OTHER_MODEL` with `before` already on the wire.
async fn change_after(before: ServerEvent) -> (DaemonSession, WriteHalf, String) {
    let (session, daemon) = on_home();
    let (_read, mut write) = daemon.into_split();
    emit(&mut write, json!(before)).await;
    emit(&mut write, json!(changed(7, OTHER_MODEL, "Claude Code"))).await;
    let choice = id_of(cli_route(Some(BACKUP), OTHER_MODEL));
    set_session_model(&session, 7, &choice, true).await.unwrap();
    (session, write, choice)
}

#[tokio::test]
async fn auth_never_again_a_catalog_older_than_the_reply_does_not_undo_the_change() {
    // The old model's catalog keeps its list only; the new model's applies as before.
    for model in [MODEL, OTHER_MODEL] {
        let (session, mut write, choice) = change_after(catalog(model)).await;
        let older = session.read_event().await.unwrap();
        assert!(session.ui_state.lock().await.apply_model_event(&older));
        assert_eq!(current(&session).await, choice, "older catalog for {model}");
        assert_eq!(
            session.ui_state.lock().await.available_models,
            ["listed-later"]
        );
        // One sent after the reply is news: the daemon left, on the same account.
        emit(&mut write, json!(catalog(MODEL))).await;
        let newer = session.read_event().await.unwrap();
        assert!(session.ui_state.lock().await.apply_model_event(&newer));
        assert_eq!(
            current(&session).await,
            id_of(cli_route(Some(BACKUP), MODEL))
        );
    }
}

#[tokio::test]
async fn auth_never_again_a_notice_older_than_the_reply_does_not_undo_the_change() {
    let (session, mut write, choice) = change_after(changed(0, MODEL, "Claude Code")).await;
    // A second change is queued, then refused.
    let second = id_of(cli_route(None, OTHER_MODEL));
    set_session_model(&session, 8, &second, true).await.unwrap();
    emit(
        &mut write,
        json!({"type":"model_changed","id":8,"model":OTHER_MODEL,"error":"account unavailable"}),
    )
    .await;
    while !session.ui_state.lock().await.pending_routes.is_empty() {
        let event = session.read_event().await.unwrap();
        session.ui_state.lock().await.apply_model_event(&event);
    }
    assert_eq!(current(&session).await, choice);
}

#[tokio::test]
async fn auth_never_again_the_host_is_last_told_the_route_it_selected() {
    let (session, daemon) = on_home();
    let session = Arc::new(session);
    let mut runtime = AcpRuntime::new(AcpProfile::Standard, ProviderChoice::Claude, None, None);
    let (output, capture) = tokio::io::duplex(1 << 20);
    runtime.stdout = Arc::new(Mutex::new(Box::new(output)));
    runtime
        .sessions
        .lock()
        .await
        .insert("fixture".into(), Arc::clone(&session));
    let peer = tokio::spawn(async move {
        let (read, mut write) = daemon.into_split();
        let mut lines = BufReader::new(read).lines();
        let request = lines.next_line().await.unwrap().unwrap();
        let id = serde_json::from_str::<Value>(&request).unwrap()["id"].clone();
        // The catalog left the daemon before it read this request.
        emit(&mut write, json!(catalog(MODEL))).await;
        let reply = changed(id.as_u64().unwrap(), OTHER_MODEL, "Claude Code");
        emit(&mut write, json!(reply)).await;
        (lines, write)
    });
    let choice = id_of(cli_route(Some(BACKUP), OTHER_MODEL));
    let change = JsonRpcMessage {
        id: Some(json!(1)),
        method: Some("session/set_config_option".into()),
        params: json!({"sessionId":"fixture","configId":"model","value":choice}),
    };
    runtime.handle_set_config_option(change).await.unwrap();
    runtime.spawn_idle_events(Arc::clone(&session));
    let _daemon = peer.await.unwrap();
    let mut lines = BufReader::new(capture).lines();
    let mut reported = Vec::new();
    // Until the bridge falls silent: the reply, then the replayed catalog.
    while let Ok(Ok(Some(line))) =
        tokio::time::timeout(Duration::from_millis(700), lines.next_line()).await
    {
        let message: Value = serde_json::from_str(&line).unwrap();
        for options in [
            &message["params"]["update"]["configOptions"],
            &message["result"]["configOptions"],
        ] {
            if options.is_array() {
                reported.push(options[0]["currentValue"].clone());
            }
        }
    }
    runtime.sessions.lock().await.clear();
    assert!(
        reported.len() > 1,
        "the replayed catalog was never reported"
    );
    assert_eq!(reported.last(), Some(&json!(choice)));
}

/// A finished daemon turn that reported `model` is held for a wake prompt, the host
/// asks for `OTHER_MODEL` and gets `reply`, then the wake prompt replays the turn.
async fn change_during_wake(
    model: &str,
    reply: Value,
) -> (DaemonSession, Result<()>, Vec<ServerEvent>) {
    let (session, daemon) = on_home();
    let session = Arc::new(session);
    let mut runtime = AcpRuntime::new(AcpProfile::Standard, ProviderChoice::Claude, None, None);
    let (post, mut posted) = tokio::sync::mpsc::unbounded_channel();
    runtime.wake_poster = Some(Arc::new(move |message| {
        post.send(message).unwrap();
        Box::pin(async { Ok(()) })
    }));
    let started = serde_json::from_value(json!({"type":"turn_started",
        "identity":{"runtime_generation":"runtime-test","turn_id":3}}))
    .unwrap();
    for event in [
        started,
        changed(0, model, "Claude Code"),
        catalog(model),
        ServerEvent::Done { id: 0 },
    ] {
        assert!(runtime.hold_for_wake(&session, event).await.is_none());
    }
    let (_read, mut write) = daemon.into_split();
    emit(&mut write, reply).await;
    let choice = id_of(cli_route(Some(BACKUP), OTHER_MODEL));
    let result = set_session_model(&session, 7, &choice, true).await;
    let wake = posted.recv().await.unwrap();
    assert_eq!(runtime.claim_wake(&session, &wake).await, Some(0));
    let mut replayed = Vec::new();
    while !matches!(replayed.last(), Some(ServerEvent::Done { .. })) {
        let event = session.read_event().await.unwrap();
        session.ui_state.lock().await.apply_model_event(&event);
        replayed.push(event);
    }
    assert_eq!(
        session.ui_state.lock().await.available_models,
        ["listed-later"]
    );
    drop(runtime);
    (Arc::into_inner(session).unwrap(), result, replayed)
}

#[tokio::test]
async fn auth_never_again_a_turn_held_for_a_wake_does_not_undo_a_later_change() {
    let reply = json!(changed(7, OTHER_MODEL, "Claude Code"));
    let (session, result, replayed) = change_during_wake(MODEL, reply).await;
    result.unwrap();
    let choice = id_of(cli_route(Some(BACKUP), OTHER_MODEL));
    assert_eq!(current(&session).await, choice);
    assert_eq!(replayed.len(), 2, "only the notice is dropped");
}

#[tokio::test]
async fn auth_never_again_a_refused_change_keeps_the_reports_held_for_a_wake() {
    let reply = json!({"type":"model_changed","id":7,"model":OTHER_MODEL,
        "error":"account unavailable"});
    let (session, result, replayed) = change_during_wake(OTHER_MODEL, reply).await;
    assert!(result.is_err());
    // The held turn fell back to the other model, on the session's own account.
    let fallback = id_of(cli_route(Some(HOME), OTHER_MODEL));
    assert_eq!(current(&session).await, fallback);
    assert_eq!(replayed.len(), 3, "a refusal drops nothing");
}

#[path = "assigned_account_tests.rs"]
mod assigned_account_tests;

#[path = "model_order_tests.rs"]
mod model_order_tests;
