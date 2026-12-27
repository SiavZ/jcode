//! Purpose: Verify an ACP session keeps reporting the account route it was assigned.
//! Invariants: Accounts are synthetic. Protocol fixtures use private streams and never contact a daemon or provider.
//! Outbound module/file tree:
//! src/cli/acp/route_pin_tests.rs
//! ├── src/cli/acp/control_tests.rs
//! ├── src/cli/acp/daemon_recovery_tests.rs
//! └── src/cli/acp/route_fallback_tests.rs
//! Inbound consuming file tree:
//! src/cli/acp/route_pin_tests.rs
//! ├── src/cli/acp/control_tests.rs
//! └── src/cli/acp/route_fallback_tests.rs
use super::*;

const MODEL: &str = "claude-synthetic-1";
const OTHER_MODEL: &str = "claude-synthetic-2";
const HOME: &str = "synthetic-home";
const BACKUP: &str = "synthetic-backup";

/// A Claude Code route: the default login for `None`, else that instance.
fn cli_route(account: Option<&str>, model: &str) -> Value {
    let (provider, method) = match account {
        Some(account) => (
            format!("Claude Code ({account})"),
            format!("claude-code:{account}"),
        ),
        None => ("Claude Code".into(), "claude-code".into()),
    };
    json!({"model":model,"provider":provider,"api_method":method,"available":true,"detail":""})
}

fn cli_routes() -> Vec<Value> {
    [MODEL, OTHER_MODEL]
        .into_iter()
        .flat_map(|model| [None, Some(HOME), Some(BACKUP)].map(|account| cli_route(account, model)))
        .collect()
}

/// The `jcode-route:` id a host stores for `route`.
fn id_of(route: Value) -> String {
    SessionUiState {
        available_model_routes: vec![serde_json::from_value(route).unwrap()],
        ..Default::default()
    }
    .model_choices()[0]
        .0
        .clone()
}

fn selection(route: Value) -> crate::provider::RouteSelection {
    crate::provider::RouteSelection::from_model_route(&serde_json::from_value(route).unwrap())
}

/// A session on `MODEL` through Claude Code that holds the whole catalog.
fn cli_state() -> SessionUiState {
    SessionUiState::from_history_fields(
        Some("Claude Code".into()),
        Some(MODEL.into()),
        vec![MODEL.into(), OTHER_MODEL.into()],
        cli_routes()
            .into_iter()
            .map(|route| serde_json::from_value(route).unwrap())
            .collect(),
        None,
    )
}

/// A session the host put on the home account's route, and its daemon's end.
fn on_home() -> (DaemonSession, crate::transport::Stream) {
    let (client, daemon) = crate::transport::stream_pair().unwrap();
    let (reader, writer) = client.into_split();
    let mut state = cli_state();
    state.select_route(Some(selection(cli_route(Some(HOME), MODEL))));
    let session = DaemonSession::new("fixture".into(), reader, writer, 1).with_ui_state(state);
    (session, daemon)
}

/// A successful daemon `model_changed`, as its senders build it: no route.
fn changed(id: u64, model: &str, provider: &str) -> ServerEvent {
    serde_json::from_value(json!({"type":"model_changed","id":id,"model":model,
        "provider_name":provider,"reasoning_effort":null}))
    .unwrap()
}

/// A catalog broadcast that lists every route.
fn listed() -> ServerEvent {
    ServerEvent::AvailableModelsUpdated {
        provider_name: None,
        provider_model: None,
        available_models: vec![MODEL.into()],
        available_model_routes: cli_state().available_model_routes,
    }
}

/// A daemon that holds the session on `account` and applies route switches. Its
/// attach History lists no routes, like the snapshot of a busy agent.
fn account_daemon(
    daemon: crate::transport::Stream,
    provider: &'static str,
    model: &'static str,
    routes: Vec<Value>,
    account: Value,
) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        let (read, mut write) = daemon.into_split();
        let mut read = BufReader::new(read);
        let mut line = String::new();
        while read.read_line(&mut line).await.unwrap() > 0 {
            let request: Request = serde_json::from_str(&line).unwrap();
            line.clear();
            let history = |id: u64, routes: &[Value]| {
                json!({"type":"history","id":id,"session_id":"fixture","messages":[],
                    "provider_name":provider,"provider_model":model,"available_models":[model],
                    "available_model_routes":routes,"account_labels":[account]})
            };
            match request {
                Request::Subscribe { id, .. } => {
                    emit(&mut write, history(id, &[])).await;
                    emit(&mut write, json!({"type":"done","id":id})).await;
                }
                Request::GetModelCatalog { id, .. } => emit(&mut write, history(id, &routes)).await,
                Request::SetSessionEnv { id, .. } => {
                    emit(&mut write, json!({"type":"done","id":id})).await
                }
                Request::SetRoute { id, selection, .. } => {
                    emit(
                        &mut write,
                        json!({"type":"model_changed","id":id,"model":selection.model,
                        "provider_name":"Claude Code","error":null}),
                    )
                    .await
                }
                other => panic!("unexpected request {other:?}"),
            }
        }
    })
}

async fn attached(
    provider: &'static str,
    model: &'static str,
    routes: Vec<Value>,
    account: Value,
) -> DaemonSession {
    let (client, daemon) = crate::transport::stream_pair().unwrap();
    let (reader, writer) = client.into_split();
    let runtime = AcpRuntime::new(AcpProfile::Standard, ProviderChoice::Claude, None, None);
    drop(account_daemon(daemon, provider, model, routes, account));
    runtime
        .attach_existing_session_connected(
            "fixture".into(),
            PathBuf::from("/acp-test"),
            false,
            Default::default(),
            reader,
            writer,
        )
        .await
        .unwrap()
}

async fn current(session: &DaemonSession) -> String {
    session.ui_state.lock().await.current_model_id().unwrap()
}

#[test]
fn auth_never_again_same_model_update_keeps_the_assigned_account_route() {
    let mut state = cli_state();
    state.selected_route = Some(selection(cli_route(Some(HOME), MODEL)));
    let home = id_of(cli_route(Some(HOME), MODEL));
    // What a turn sends with id 0: the same model and provider, another serving label.
    let from_turn = |label: &str| -> ServerEvent {
        serde_json::from_value(json!({"type":"model_changed","id":0,
            "model":MODEL,"provider_name":"Claude Code","reasoning_effort":null,
            "provider_oauth_account_label":label}))
        .unwrap()
    };
    // A serving-identity refresh, and a failover onto the backup account: the
    // model and provider stay, and so does the route the host assigned.
    for label in [HOME, BACKUP] {
        assert!(state.apply_model_event(&from_turn(label)));
        assert_eq!(state.current_model_id().unwrap(), home);
    }
    // A session with no assigned route stays on the default route through the same failover.
    let mut unpinned = cli_state();
    assert!(unpinned.apply_model_event(&from_turn(BACKUP)));
    assert_eq!(
        unpinned.current_model_id().unwrap(),
        id_of(cli_route(None, MODEL))
    );
    // A reply to a request this client did not make is a change it cannot explain: no guess.
    let mut foreign = state.clone();
    assert!(foreign.apply_model_event(&changed(99, MODEL, "Claude Code")));
    assert!(foreign.selected_route.is_none());
    // An oversized catalog broadcast arrives without its routes.
    let names_only = ServerEvent::AvailableModelsUpdated {
        provider_name: Some("Claude Code".into()),
        provider_model: Some(MODEL.into()),
        available_models: vec![MODEL.into()],
        available_model_routes: Vec::new(),
    };
    assert!(state.apply_model_event(&names_only));
    assert_eq!(state.current_model_id().unwrap(), home);
    assert_eq!(
        session_config_options(&state)[0]["currentValue"],
        Value::String(home)
    );
    // Another provider took over: the pin must not outlive it.
    assert!(state.apply_model_event(&changed(0, "shared", "OpenAI")));
    assert!(state.selected_route.is_none());
    assert_eq!(state.current_model_id().as_deref(), Some("shared"));
}

#[tokio::test]
async fn auth_never_again_attach_reports_the_account_the_daemon_holds() {
    let pinned = json!({"provider":"claude-code","label":HOME,"pinned":true});
    let session = attached("Claude Code", MODEL, cli_routes(), pinned.clone()).await;
    assert_eq!(
        current(&session).await,
        id_of(cli_route(Some(HOME), MODEL)),
        "a reattached session must not report the default login for a pinned account"
    );
    // The daemon changes the model itself (a fallback): the account stays.
    let fallback = changed(0, OTHER_MODEL, "Claude Code");
    assert!(session.ui_state.lock().await.apply_model_event(&fallback));
    assert_eq!(
        current(&session).await,
        id_of(cli_route(Some(HOME), OTHER_MODEL))
    );
    // The host deliberately picks the default login: no account pin survives it.
    set_session_model(&session, 40, &id_of(cli_route(None, OTHER_MODEL)), true)
        .await
        .unwrap();
    assert_eq!(current(&session).await, id_of(cli_route(None, OTHER_MODEL)));
    let back = changed(0, MODEL, "Claude Code");
    assert!(session.ui_state.lock().await.apply_model_event(&back));
    assert_eq!(current(&session).await, id_of(cli_route(None, MODEL)));

    // A session that follows the default login reports the default route.
    let default = json!({"provider":"claude-code","label":"synthetic-default","is_default":true});
    let session = attached("Claude Code", MODEL, cli_routes(), default).await;
    assert_eq!(current(&session).await, id_of(cli_route(None, MODEL)));

    // The account's route is not listed: report no route instead of another account's.
    let unlisted = json!({"provider":"claude-code","label":"synthetic-gone","pinned":true});
    let session = attached("Claude Code", MODEL, cli_routes(), unlisted).await;
    assert_eq!(current(&session).await, MODEL);

    // No routes are listed yet: the bare model, then the account's own route once they arrive.
    let session = attached("Claude Code", MODEL, Vec::new(), pinned.clone()).await;
    assert_eq!(current(&session).await, MODEL);
    assert!(session.ui_state.lock().await.apply_model_event(&listed()));
    assert_eq!(current(&session).await, id_of(cli_route(Some(HOME), MODEL)));

    // Two routes of another provider share the model and nothing tells them apart: no guess.
    let twins = ["openai-oauth", "openai-api"]
        .map(|method| json!({"model":"shared","provider":"OpenAI","api_method":method,"available":true,"detail":""}))
        .to_vec();
    let session = attached("OpenAI", "shared", twins, pinned.clone()).await;
    assert_eq!(current(&session).await, "shared");

    // Another provider's session ignores the stored Claude Code account.
    let session = attached("OpenAI", "shared", vec![route("OpenAI")], pinned).await;
    assert_eq!(current(&session).await, id_of(route("OpenAI")));
}

#[tokio::test]
async fn auth_never_again_deferred_route_change_keeps_its_pin_and_a_refused_one_restores_it() {
    // The production control timeout: only the deferral wait may end the request.
    let (session, daemon) = on_home();
    let backup = id_of(cli_route(Some(BACKUP), OTHER_MODEL));
    // The daemon is in a turn: it queues both changes and answers them later.
    let (daemon_read, _daemon_write) = daemon.into_split();
    let peer = tokio::spawn(requests_until_closed(daemon_read));
    set_session_model(&session, 7, &backup, true).await.unwrap();
    assert_eq!(current(&session).await, backup);
    // The running turn refreshes its serving identity before the queued change lands.
    let running = changed(0, MODEL, "Claude Code");
    assert!(session.ui_state.lock().await.apply_model_event(&running));
    let applied = changed(7, OTHER_MODEL, "Claude Code");
    assert!(session.ui_state.lock().await.apply_model_event(&applied));
    assert_eq!(
        current(&session).await,
        backup,
        "the late reply to a deferred route change must not drop its account"
    );

    set_session_model(&session, 8, &id_of(cli_route(Some(HOME), MODEL)), true)
        .await
        .unwrap();
    let refused: ServerEvent = serde_json::from_value(json!({"type":"model_changed","id":8,
        "model":OTHER_MODEL,"error":"account unavailable"}))
    .unwrap();
    assert!(session.ui_state.lock().await.apply_model_event(&refused));
    assert_eq!(
        current(&session).await,
        backup,
        "a refused change leaves the session on the route it had"
    );
    // A refusal of someone else's request changes nothing.
    let foreign: ServerEvent = serde_json::from_value(json!({"type":"model_changed","id":99,
        "model":MODEL,"error":"rejected"}))
    .unwrap();
    assert!(!session.ui_state.lock().await.apply_model_event(&foreign));
    assert_eq!(current(&session).await, backup);
    drop(session);
    assert_eq!(peer.await.unwrap().len(), 2);
}

#[test]
fn auth_never_again_explicit_route_event_replaces_the_pin() {
    let mut state = cli_state();
    state.selected_route = Some(selection(cli_route(Some(HOME), MODEL)));
    // External control names the exact route it applied, on the same model.
    let event: ServerEvent = serde_json::from_value(json!({"type":"model_changed","id":0,
        "model":MODEL,"provider_name":"Claude Code","reasoning_effort":null,
        "route_selection":selection(cli_route(Some(BACKUP), MODEL))}))
    .unwrap();
    assert!(state.apply_model_event(&event));
    assert_eq!(
        state.current_model_id().unwrap(),
        id_of(cli_route(Some(BACKUP), MODEL))
    );
    // A model change without a route drops that pin but stays on its account.
    assert!(state.apply_model_event(&changed(0, OTHER_MODEL, "Claude Code")));
    assert!(state.selected_route.is_none());
    assert_eq!(
        state.current_model_id().unwrap(),
        id_of(cli_route(Some(BACKUP), OTHER_MODEL))
    );
}

/// Both replies reach the wait for the second change: it sets the first aside and replays it.
#[tokio::test]
async fn auth_never_again_a_late_reply_to_an_earlier_choice_does_not_undo_the_last_one() {
    let (session, daemon) = on_home();
    let peer = tokio::spawn(async move {
        let (read, mut write) = daemon.into_split();
        let mut requests = BufReader::new(read).lines();
        // A turn holds the agent, and ends once the second change is in.
        for _ in 0..2 {
            requests.next_line().await.unwrap().unwrap();
        }
        for (id, model) in [(7, OTHER_MODEL), (8, MODEL)] {
            emit(&mut write, json!(changed(id, model, "Claude Code"))).await;
        }
        (requests, write)
    });
    let first = id_of(cli_route(Some(BACKUP), OTHER_MODEL));
    let second = id_of(cli_route(None, MODEL));
    set_session_model(&session, 7, &first, true).await.unwrap();
    set_session_model(&session, 8, &second, true).await.unwrap();
    let replayed = session.read_event().await.unwrap();
    assert!(matches!(replayed, ServerEvent::ModelChanged { id: 7, .. }));
    let mut state = session.ui_state.lock().await;
    state.apply_model_event(&replayed);
    assert_eq!(state.current_model_id().unwrap(), second);
    assert_eq!(state.model.as_deref(), Some(MODEL));
    // Settled, so a reattach has nothing to send again.
    assert!(state.pending_routes.is_empty());
    drop(state);
    drop(session);
    drop(peer.await.unwrap());
}

#[test]
fn auth_never_again_an_unpinned_session_keeps_offering_the_bare_model() {
    let mut labelled = cli_route(None, MODEL);
    labelled["provider"] = json!("Claude Code (synthetic-default)");
    let mut state = SessionUiState::from_history_fields(
        Some("Claude Code".into()),
        Some(MODEL.into()),
        vec![MODEL.into()],
        vec![serde_json::from_value(labelled).unwrap()],
        None,
    );
    let account = json!({"provider":"claude-code","label":"synthetic-default","is_default":true});
    state.adopt_accounts(&[serde_json::from_value(account).unwrap()]);
    assert_eq!(state.current_model_id().as_deref(), Some(MODEL));
    assert!(state.model_choices().iter().any(|(id, _)| id == MODEL));
}

/// Reattach `old` to a daemon that stored the backup account.
/// Returns it, the route changes that daemon got and the client's output.
#[cfg(unix)]
async fn reattached(
    old: DaemonSession,
    refusal: Option<&'static str>,
) -> (
    AcpRuntime,
    Arc<DaemonSession>,
    Arc<std::sync::Mutex<Vec<Value>>>,
    BufReader<tokio::io::DuplexStream>,
) {
    let _env = crate::storage::lock_test_env();
    let _restore = daemon_recovery_tests::RestoreSocket(jcode_env::var_os("JCODE_SOCKET"));
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("pin.sock");
    let listener = tokio::net::UnixListener::bind(&path).unwrap();
    crate::env::set_var("JCODE_SOCKET", &path);
    let routed = Arc::new(std::sync::Mutex::new(Vec::new()));
    let seen = Arc::clone(&routed);
    tokio::spawn(async move {
        loop {
            let (stream, _) = listener.accept().await.unwrap();
            let (read, mut write) = stream.into_split();
            let mut read = BufReader::new(read);
            let mut line = String::new();
            while read.read_line(&mut line).await.unwrap() > 0 {
                let request: Value = serde_json::from_str(&line).unwrap();
                line.clear();
                let id = request["id"].clone();
                let history = json!({"type":"history","id":id,"session_id":"fixture","messages":[],
                    "provider_name":"Claude Code","provider_model":MODEL,
                    "available_models":[MODEL, OTHER_MODEL],"available_model_routes":cli_routes(),
                    "account_labels":[{"provider":"claude-code","label":BACKUP,"pinned":true}]});
                let reply = match request["type"].as_str().unwrap() {
                    "subscribe" => {
                        emit(&mut write, history).await;
                        json!({"type":"done","id":id})
                    }
                    "get_model_catalog" => history,
                    "set_tool_approval" => json!({"type":"error","id":0,"message":"unsupported"}),
                    "set_route" => {
                        let selection = request["selection"].clone();
                        let model = selection["model"].clone();
                        seen.lock().unwrap().push(selection);
                        json!({"type":"model_changed","id":id,"model":model,
                            "provider_name":"Claude Code","error":refusal})
                    }
                    _ => json!({"type":"done","id":id}),
                };
                emit(&mut write, reply).await;
            }
        }
    });
    let old = Arc::new(old.with_working_dir(dir.path().to_path_buf()));
    let mut runtime = AcpRuntime::new(AcpProfile::Standard, ProviderChoice::Claude, None, None);
    let (output, capture) = tokio::io::duplex(1 << 20);
    runtime.stdout = Arc::new(Mutex::new(Box::new(output)));
    let sessions = [("fixture".into(), Arc::clone(&old))];
    runtime.sessions.lock().await.extend(sessions);
    let next = tokio::time::timeout(
        Duration::from_secs(10),
        runtime.reattach_after_daemon_loss(&old, false),
    )
    .await
    .expect("reattach timed out")
    .expect("reattach failed");
    (runtime, next, routed, BufReader::new(capture))
}

/// The model the next line of client output reports.
#[cfg(unix)]
async fn told(output: &mut BufReader<tokio::io::DuplexStream>) -> Value {
    let mut line = String::new();
    tokio::time::timeout(Duration::from_secs(5), output.read_line(&mut line))
        .await
        .expect("the client was told nothing")
        .unwrap();
    let message: Value = serde_json::from_str(&line).unwrap();
    message["params"]["update"]["configOptions"][0]["currentValue"].clone()
}

#[cfg(unix)]
#[tokio::test]
async fn auth_never_again_a_daemon_restart_after_a_failover_keeps_the_assigned_route() {
    let (old, _daemon) = on_home();
    let (runtime, session, routed, mut output) = reattached(old, None).await;
    let mut mapper = EventMapper::new("fixture".into(), AcpProfile::Standard);
    runtime
        .forward_daemon_event(&session, &mut mapper, listed())
        .await
        .unwrap();
    // A daemon restart is not a choice: the assigned route must stay.
    let home = id_of(cli_route(Some(HOME), MODEL));
    assert_eq!(told(&mut output).await, home);
    assert!(routed.lock().unwrap().is_empty());
}

#[cfg(unix)]
#[tokio::test]
async fn auth_never_again_a_route_change_queued_at_a_daemon_restart_is_sent_once_more() {
    let home = cli_route(Some(HOME), MODEL);
    let choice = cli_route(Some(BACKUP), OTHER_MODEL);
    for (refusal, reported) in [(None, &choice), (Some("account unavailable"), &home)] {
        let (old, _daemon) = on_home();
        // A turn holds the agent; the daemon dies before the change is applied.
        set_session_model(&old, 7, &id_of(choice.clone()), true)
            .await
            .unwrap();
        let (_runtime, session, routed, mut output) = reattached(old, refusal).await;
        assert_eq!(*routed.lock().unwrap(), [json!(selection(choice.clone()))]);
        assert_eq!(current(&session).await, id_of(reported.clone()));
        assert_eq!(told(&mut output).await, id_of(reported.clone()));
        assert!(session.ui_state.lock().await.pending_routes.is_empty());
    }
}

#[path = "route_fallback_tests.rs"]
mod route_fallback_tests;
