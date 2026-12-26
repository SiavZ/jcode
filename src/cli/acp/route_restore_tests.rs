//! Purpose: Verify a host's saved model route never blocks opening an ACP session.
//! Invariants: Protocol fixtures use private streams and never contact a daemon or provider.
//! Outbound module/file tree:
//! src/cli/acp/route_restore_tests.rs
//! └── src/cli/acp/control_tests.rs
//! Inbound consuming file tree:
//! src/cli/acp/route_restore_tests.rs
//! └── src/cli/acp/control_tests.rs
use super::*;

/// The `jcode-route:` id the host saved for `route`.
fn saved_route_id(route: Value) -> String {
    SessionUiState {
        available_model_routes: vec![serde_json::from_value(route).unwrap()],
        ..Default::default()
    }
    .model_choices()[0]
        .0
        .clone()
}

fn claude_routes() -> (Value, Value) {
    let default = json!({"model":"shared","provider":"Claude Code",
        "api_method":"claude-code","available":true,"detail":""});
    let work = json!({"model":"shared","provider":"Claude Code (work)",
        "api_method":"claude-code:work","available":true,"detail":""});
    (default, work)
}

#[tokio::test]
async fn auth_never_again_late_claude_ack_keeps_the_selected_instance() {
    let (client, daemon) = crate::transport::stream_pair().unwrap();
    let (reader, writer) = client.into_split();
    let session = DaemonSession::new("fixture".into(), reader, writer, 1);
    let (default, work) = claude_routes();
    let target = saved_route_id(work.clone());
    opened_on_openai(&session, vec![default.clone(), work.clone()]).await;

    // The host gets its config reply before the busy daemon confirms the route.
    set_session_model(&session, 7, &target, true).await.unwrap();
    let mut state = session.ui_state.lock().await;
    assert_eq!(session_config_options(&state)[0]["currentValue"], target);
    let ack = |id, error: Option<&str>| {
        serde_json::from_value(json!({
            "type":"model_changed","id":id,"model":"shared","provider_name":"Claude Code",
            "error":error
        }))
        .unwrap()
    };
    assert!(state.apply_model_event(&ack(7, None)));
    assert_eq!(session_config_options(&state)[0]["currentValue"], target);
    drop(state);

    let default_id = saved_route_id(default.clone());
    for (id, error) in [(8, Some("unavailable")), (9, None)] {
        set_session_model(&session, id, &default_id, true)
            .await
            .unwrap();
        let mut state = session.ui_state.lock().await;
        assert!(!state.apply_model_event(&ack(99, Some("unrelated"))));
        assert_eq!(state.current_model_id().unwrap(), default_id);
        assert!(state.apply_model_event(&ack(id, error)));
        let expected = if error.is_some() {
            &target
        } else {
            &default_id
        };
        assert_eq!(state.current_model_id().as_ref(), Some(expected));
    }

    // T3 repeats its pick. Waiting for the second reply buffers the first one for replay.
    set_session_model(&session, 10, &target, true)
        .await
        .unwrap();
    let (_read, mut writer) = daemon.into_split();
    for id in [10, 11] {
        emit(
            &mut writer,
            json!({"type":"model_changed","id":id,
            "model":"shared","provider_name":"Claude Code"}),
        )
        .await;
    }
    set_session_model(&session, 11, &target, true)
        .await
        .unwrap();
    let older = session.read_event().await.unwrap();
    let mut state = session.ui_state.lock().await;
    assert!(!state.apply_model_event(&older));
    assert_eq!(state.current_model_id().unwrap(), target);
    assert!(state.apply_model_event(&ack(0, None)));
    assert_eq!(state.current_model_id().unwrap(), target);
    state.available_model_routes.truncate(1);
    let pinned = serde_json::from_value(json!({"type":"session_account_changed",
        "provider":"claude-code","label":"work","pinned":true}))
    .unwrap();
    assert!(state.apply_model_event(&pinned));
    assert_eq!(state.current_model_id().unwrap(), target);
    // A real account change, unlike a provider-only identity refresh, can unpin the session.
    let reset = serde_json::from_value(json!({"type":"session_account_changed",
        "provider":"claude-code","label":"default","is_default":true}))
    .unwrap();
    assert!(state.apply_model_event(&reset));
    assert_eq!(state.current_model_id().unwrap(), default_id);
}

#[tokio::test]
async fn auth_never_again_cold_resume_snapshot_cannot_reset_the_claude_account() {
    // On a cold restore older daemons send the subscription's ModelChanged after Done.
    // T3 sees its saved choice at load and skips SetRoute, then listens to idle updates.
    let (default, work) = claude_routes();
    let target = saved_route_id(work.clone());
    let (client, daemon) = crate::transport::stream_pair().unwrap();
    let (reader, writer) = client.into_split();
    let (read, mut write) = daemon.into_split();
    let mut lines = BufReader::new(read).lines();
    let peer = async {
        while let Some(line) = lines.next_line().await.unwrap() {
            match serde_json::from_str::<Request>(&line).unwrap() {
                Request::Subscribe { id, .. } => {
                    emit(
                        &mut write,
                        json!({"type":"history","id":id,"session_id":"fixture","messages":[]}),
                    )
                    .await;
                    emit(&mut write, json!({"type":"done","id":id})).await;
                    emit(
                        &mut write,
                        json!({"type":"model_changed","id":id,
                        "model":"shared","provider_name":"Claude Code"}),
                    )
                    .await;
                }
                Request::SetSessionEnv { id, .. } => {
                    emit(&mut write, json!({"type":"done","id":id})).await
                }
                Request::GetModelCatalog { id, .. } => {
                    emit(&mut write, json!({
                        "type":"history","id":id,"session_id":"fixture","messages":[],
                        "provider_name":"Claude Code","provider_model":"shared",
                        "available_model_routes":[default, work],
                        "account_labels":[{"provider":"claude-code","label":"work","pinned":true}]
                    })).await;
                    break;
                }
                other => panic!("unexpected restore request {other:?}"),
            }
        }
    };
    let runtime = AcpRuntime::new(AcpProfile::Standard, ProviderChoice::Auto, None, None);
    let load = runtime.attach_existing_session_connected(
        "fixture".into(),
        "/acp-test".into(),
        false,
        Default::default(),
        reader,
        writer,
    );
    let (reopened, ()) = tokio::join!(load, peer);
    let reopened = reopened.unwrap();
    drop(write);
    let snapshot = reopened.read_event().await.unwrap();
    assert!(matches!(snapshot, ServerEvent::ModelChanged { id: 1, .. }));
    let mut state = reopened.ui_state.lock().await;
    assert_eq!(session_models(&state).unwrap()["currentModelId"], target);
    state.apply_model_event(&snapshot);
    assert_eq!(session_config_options(&state)[0]["currentValue"], target);
}

/// A daemon that serves `routes` on catalog fetches and applies route switches.
/// Returns every request it saw once the session closes.
fn catalog_daemon(
    daemon: crate::transport::Stream,
    routes: Vec<Value>,
) -> tokio::task::JoinHandle<Vec<Request>> {
    tokio::spawn(async move {
        let (read, mut write) = daemon.into_split();
        let mut read = BufReader::new(read);
        let mut requests = Vec::new();
        let mut line = String::new();
        while read.read_line(&mut line).await.unwrap() > 0 {
            let request: Request = serde_json::from_str(&line).unwrap();
            line.clear();
            match &request {
                Request::GetModelCatalog { id, .. } => emit(&mut write, json!({"type":"history","id":id,
                    "session_id":"fixture","messages":[],"provider_name":"OpenAI","provider_model":"shared",
                    "available_models":["shared"],"available_model_routes":routes})).await,
                Request::SetRoute { id, selection, .. } => emit(&mut write, json!({"type":"model_changed",
                    "id":id,"model":selection.model,"provider_name":selection.provider_label,"error":null})).await,
                other => panic!("unexpected request {other:?}"),
            }
            requests.push(request);
        }
        requests
    })
}

/// A session opened on `shared` through OpenAI, holding `routes`.
async fn opened_on_openai(session: &DaemonSession, routes: Vec<Value>) {
    *session.ui_state.lock().await = SessionUiState::from_history_fields(
        Some("OpenAI".into()),
        Some("shared".into()),
        vec!["shared".into()],
        routes
            .into_iter()
            .map(|r| serde_json::from_value(r).unwrap())
            .collect(),
        None,
    );
}

#[tokio::test]
async fn auth_never_again_saved_route_resolves_after_catalog_loads_at_open() {
    let (_runtime, session, daemon, _capture) = fixture();
    // The open-time catalog did not list the host's saved route yet.
    opened_on_openai(&session, vec![]).await;
    let peer = catalog_daemon(daemon, vec![route("OpenAI"), route("NewGateway")]);
    set_session_model(&session, 7, &saved_route_id(route("NewGateway")), true)
        .await
        .unwrap();
    let selected = session
        .ui_state
        .lock()
        .await
        .selected_route
        .clone()
        .unwrap();
    assert_eq!(selected.provider_label, "NewGateway");
    drop(session);
    let requests = peer.await.unwrap();
    assert!(matches!(requests[0], Request::GetModelCatalog { .. }));
    assert!(
        matches!(&requests[1], Request::SetRoute { selection, .. } if selection.provider_label == "NewGateway")
    );
}

#[tokio::test]
async fn auth_never_again_vanished_account_route_keeps_current_model_and_reports_it() {
    let (runtime, session, daemon, capture) = fixture();
    runtime
        .sessions
        .lock()
        .await
        .insert("fixture".into(), session.clone());
    let mut capture = BufReader::new(capture);
    opened_on_openai(&session, vec![route("OpenAI")]).await;
    // The saved route's account was renamed or removed; the daemon no longer lists it.
    let renamed = json!({"model":"shared","provider":"claude-code:old-account",
        "api_method":"claude-code:old-account","available":true,"detail":""});
    let saved = saved_route_id(renamed);
    let peer = catalog_daemon(daemon, vec![route("OpenAI")]);
    let message = JsonRpcMessage::parse(
        &json!({"jsonrpc":"2.0","id":3,
        "method":"session/set_config_option",
        "params":{"sessionId":"fixture","configId":"model","value":saved}})
        .to_string(),
    )
    .unwrap();
    runtime.handle_set_config_option(message).await.unwrap();
    let mut line = String::new();
    capture.read_line(&mut line).await.unwrap();
    let reply: Value = serde_json::from_str(&line).unwrap();
    assert!(reply.get("error").is_none(), "{reply}");
    let current = reply["result"]["configOptions"][0]["currentValue"]
        .as_str()
        .unwrap();
    assert_eq!(current, saved_route_id(route("OpenAI")));
    let options = next_model_options(&mut capture).await;
    assert!(options.iter().any(|(value, _)| value == current));
    // An interactive `/model` pick of the same id still says it is unknown.
    assert!(set_session_model(&session, 8, &saved, false).await.is_err());
    runtime.sessions.lock().await.clear();
    drop(session);
    let requests = peer.await.unwrap();
    assert!(
        requests
            .iter()
            .all(|r| !matches!(r, Request::SetRoute { .. } | Request::SetModel { .. }))
    );
}

#[tokio::test]
async fn auth_never_again_same_route_keeps_its_id_after_restart() {
    let (_runtime, session, daemon, _capture) = fixture();
    opened_on_openai(&session, vec![route("OpenAI")]).await;
    let before = session.ui_state.lock().await.current_model_id().unwrap();
    // Pin the wire format so hosts' stored ids for unchanged routes stay valid.
    assert_eq!(before, saved_route_id(route("OpenAI")));
    assert!(before.starts_with("jcode-route:") && before.len() == "jcode-route:".len() + 64);
    // After a daemon restart the same route is listed again, still warming up.
    let mut warming = route("OpenAI");
    warming["available"] = json!(false);
    let (_runtime, restarted, daemon2, _capture2) = fixture();
    opened_on_openai(&restarted, vec![warming.clone()]).await;
    assert_eq!(
        restarted.ui_state.lock().await.current_model_id().unwrap(),
        before
    );
    let peer = catalog_daemon(daemon2, vec![warming]);
    set_session_model(&restarted, 9, &before, true)
        .await
        .unwrap();
    assert_eq!(
        restarted.ui_state.lock().await.current_model_id().unwrap(),
        before
    );
    drop(restarted);
    let requests = peer.await.unwrap();
    assert!(
        requests
            .iter()
            .all(|r| !matches!(r, Request::SetRoute { .. })),
        "{requests:?}"
    );
    drop((session, daemon));
}
