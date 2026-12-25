// Purpose: Exercise gated effects, routed decisions and provider approver lifetimes.
// Invariants: Verify a pending call waits for a decision and unroute removes the matching client.
// Outbound module/file tree:
// crates/jcode-app-core/src/tool/client_approval_tests.rs
// ├── crates/jcode-app-core/src/tool/client_approval.rs
// ├── crates/jcode-app-core/src/tool/mod.rs
// ├── crates/jcode-app-core/src/tool/policy/execution_guard.rs
// ├── external: serde_json [test]
// └── external: tokio [test]
//! Verify that gated tool calls wait for the routed client and that unrouted sessions run unasked.
//! Routes are per test session id; no daemon or provider runs.

use super::*;
use serde_json::json;
use tokio::sync::mpsc::unbounded_channel;

fn ctx(session: &str) -> ToolContext {
    ToolContext {
        session_id: session.into(),
        message_id: session.into(),
        tool_call_id: "call-1".into(),
        working_dir: None,
        // Another attached client's channel must not receive approvals.
        stdin_request_tx: Some(unbounded_channel().0),
        graceful_shutdown_signal: None,
        execution_mode: ToolExecutionMode::AgentTurn,
    }
}

#[test]
fn gates_effects_but_not_reads_or_bookkeeping() {
    use super::super::policy::requires_client_approval as gated;
    for name in [
        "bash",
        "write",
        "edit",
        "apply_patch",
        "webfetch",
        "swarm",
        "mcp__x__y",
    ] {
        assert!(gated(name, &json!({}), false), "{name} must ask");
    }
    assert!(gated("read", &json!({}), true), "custom tools must ask");
    for name in ["read", "agentgrep", "batch", "todo", "ask_user"] {
        assert!(!gated(name, &json!({}), false), "{name} must not ask");
    }
    assert!(!gated("memory", &json!({"action": "recall"}), false));
    assert!(gated("memory", &json!({"action": "remember"}), false));
}

#[tokio::test]
async fn admit_waits_for_the_routed_client_and_honours_reject() {
    let _home = crate::auth::test_sandbox::AuthTestSandbox::new().unwrap();
    let session = "client-approval-roundtrip";
    let (client, mut requests) = unbounded_channel();
    let ctx = ctx(session);
    let call = |ctx: ToolContext| async move {
        admit("bash", &json!({"command": "touch x"}), &ctx, false).await
    };
    // Unrouted: nothing is asked.
    call(ctx.clone()).await.unwrap();

    route(session, client.clone(), Some(false));
    for allow in [false, true] {
        let gate = tokio::spawn(call(ctx.clone()));
        let Some(ClientInputRequest::ToolApproval(request)) = requests.recv().await else {
            panic!("expected a tool approval request");
        };
        assert_eq!(request.tool_name, "bash");
        assert_eq!(request.tool_call_id, "call-1");
        assert_eq!(request.input["command"], "touch x");
        request.response_tx.send(Some(allow)).unwrap();
        let result = gate.await.unwrap();
        assert_eq!(result.is_ok(), allow, "{result:?}");
    }
    // Reads never ask.
    admit("read", &json!({}), &ctx, false).await.unwrap();
    assert!(requests.try_recv().is_err());

    // A newer connection keeps its route when the old one leaves.
    let (newer, _newer_requests) = unbounded_channel();
    route(session, newer.clone(), Some(true));
    unroute(session, &client);
    assert!(binding(session, false, true).await.full_access);
    assert!(binding(session, false, true).await.approver.is_some());
    unroute(session, &newer);
    assert!(!binding(session, false, true).await.full_access);
    assert!(binding(session, false, true).await.approver.is_none());

    // A client that cannot answer leaves the call to the session's own
    // policy, which for an unrouted session is to run it.
    route(session, client.clone(), Some(false));
    let gate = tokio::spawn(call(ctx.clone()));
    let Some(ClientInputRequest::ToolApproval(request)) = requests.recv().await else {
        panic!("expected a tool approval request");
    };
    request.response_tx.send(None).unwrap();
    gate.await.unwrap().unwrap();
    // One that was asked and then went away without an answer refuses it.
    let gate = tokio::spawn(call(ctx.clone()));
    let approver = binding(session, false, true).await.approver.unwrap();
    let native = tokio::spawn(approver("call-2".into(), "Bash".into(), json!({})));
    for _ in 0..2 {
        drop(requests.recv().await.expect("two approval requests"));
    }
    gate.await.unwrap().unwrap_err();
    assert_eq!(native.await.unwrap(), Some(false));
    // Its channel closes only on a question it could not get, before its route
    // goes. Neither step lets a call of that turn run unasked.
    drop(requests);
    call(ctx.clone()).await.unwrap_err();
    unroute(session, &client);
    call(ctx.clone()).await.unwrap_err();
    turn_starts(session);
    call(ctx).await.unwrap();
}

/// The refusal is for a client that left with an approval open, and for no other.
#[tokio::test]
async fn a_client_lost_with_an_approval_open_refuses_until_a_route_or_a_turn() {
    let _home = crate::auth::test_sandbox::AuthTestSandbox::new().unwrap();
    let session = "client-approval-lost";
    let (client, mut requests) = unbounded_channel();
    let ctx = ctx(session);
    let call = |ctx: ToolContext| async move { admit("bash", &json!({}), &ctx, false).await };
    let mut open = async |answer: Option<Option<bool>>| {
        let gate = tokio::spawn(call(ctx.clone()));
        let Some(ClientInputRequest::ToolApproval(request)) = requests.recv().await else {
            panic!("expected a tool approval request");
        };
        if let Some(answer) = answer {
            request.response_tx.send(answer).unwrap();
            gate.await.unwrap().unwrap();
            return None;
        }
        Some((gate, request))
    };

    // Nothing is open once the call was allowed or deferred.
    for answer in [Some(true), None] {
        route(session, client.clone(), Some(false));
        open(Some(answer)).await;
        unroute(session, &client);
        call(ctx.clone()).await.unwrap();
        assert!(binding(session, false, true).await.approver.is_none());
    }

    for new_turn in [false, true] {
        route(session, client.clone(), Some(true));
        let approver = binding(session, false, true).await.approver.unwrap();
        let (gate, request) = open(None).await.unwrap();
        // A repeated route does not forget the open approval.
        route(session, client.clone(), Some(true));
        unroute(session, &client);
        drop(request);
        gate.await.unwrap().unwrap_err();
        call(ctx.clone()).await.unwrap_err();
        let native = approver("call-2".into(), "Bash".into(), json!({}));
        assert_eq!(native.await, Some(false));
        // The next model round of the same turn is bound afresh.
        let bound = binding(session, false, true).await;
        assert!(!bound.full_access);
        let native = bound.approver.unwrap()("call-3".into(), "Bash".into(), json!({}));
        assert_eq!(native.await, Some(false));
        if new_turn {
            turn_starts(session);
            call(ctx.clone()).await.unwrap();
        } else {
            route(session, client.clone(), Some(false));
            // A turn start leaves a live route alone.
            turn_starts(session);
            open(Some(Some(true))).await;
        }
    }
}

#[tokio::test]
async fn provider_approver_exists_only_while_routed() {
    let _home = crate::auth::test_sandbox::AuthTestSandbox::new().unwrap();
    let session = "client-approval-approver";
    let (client, mut requests) = unbounded_channel();
    assert!(binding(session, false, true).await.approver.is_none());
    route(session, client.clone(), Some(false));
    let approve = binding(session, false, true).await.approver.unwrap();
    let answer = tokio::spawn(async move {
        let Some(ClientInputRequest::ToolApproval(request)) = requests.recv().await else {
            panic!("expected a tool approval request");
        };
        assert_eq!(request.tool_name, "Bash");
        assert_eq!(request.tool_call_id, "toolu_1");
        request.response_tx.send(Some(false)).unwrap();
    });
    assert_eq!(
        approve("toolu_1".into(), "Bash".into(), json!({"command": "rm x"})).await,
        Some(false)
    );
    answer.await.unwrap();
    unroute(session, &client);
}

#[tokio::test]
async fn a_route_without_known_access_asks_the_host_at_every_turn_start() {
    let _home = crate::auth::test_sandbox::AuthTestSandbox::new().unwrap();
    let session = "client-approval-access-check";
    let (client, mut requests) = unbounded_channel();
    route(session, client.clone(), None);
    // The host may change the mode between turns, so no answer is remembered.
    for (answer, full_access) in [
        (Some(Some(true)), true),
        (Some(Some(false)), false),
        (Some(None), false),
        (None, false),
        (Some(Some(true)), true),
    ] {
        let turn = tokio::spawn(binding(session, false, true));
        let Some(ClientInputRequest::FullAccessCheck { response_tx, .. }) = requests.recv().await
        else {
            panic!("expected a full access check");
        };
        match answer {
            Some(answer) => response_tx.send(answer).unwrap(),
            None => drop(response_tx),
        }
        let binding = turn.await.unwrap();
        assert_eq!(binding.full_access, full_access, "{answer:?}");
        assert!(binding.approver.is_some());
    }
    // Planning wins over full access, and other providers do not use it.
    for (planning, native_tools) in [(true, true), (false, false)] {
        assert!(!binding(session, planning, native_tools).await.full_access);
    }
    assert!(requests.try_recv().is_err());
    drop(requests);
    assert!(!binding(session, false, true).await.full_access);
    unroute(session, &client);
}

/// Only a lost approval refuses later calls; a lost access check does not.
#[tokio::test]
async fn an_undelivered_access_check_leaves_no_refusal() {
    let _home = crate::auth::test_sandbox::AuthTestSandbox::new().unwrap();
    let session = "client-approval-undelivered-check";
    let (client, requests) = unbounded_channel();
    route(session, client.clone(), None);
    drop(requests);
    assert!(!binding(session, false, true).await.full_access);
    unroute(session, &client);
    admit("bash", &json!({}), &ctx(session), false)
        .await
        .unwrap();
}

/// F-B9-4: a second host that came and went once left the first one unasked.
#[tokio::test]
async fn the_older_host_is_asked_again_when_the_newer_one_leaves() {
    let _home = crate::auth::test_sandbox::AuthTestSandbox::new().unwrap();
    let session = "client-approval-older-host";
    let asked = async |requests: &mut tokio::sync::mpsc::UnboundedReceiver<_>| {
        let ctx = ctx(session);
        let gate = tokio::spawn(async move { admit("bash", &json!({}), &ctx, false).await });
        let Some(ClientInputRequest::ToolApproval(request)) = requests.recv().await else {
            panic!("expected a tool approval request");
        };
        (gate, request)
    };
    let (older, mut older_requests) = unbounded_channel();
    let (newer, mut newer_requests) = unbounded_channel();
    route(session, older.clone(), Some(true));
    route(session, newer.clone(), Some(false));
    unroute(session, &newer);
    // The older prompt's full access does not come back with it.
    assert!(!binding(session, false, true).await.full_access);
    let (gate, request) = asked(&mut older_requests).await;
    request.response_tx.send(Some(true)).unwrap();
    gate.await.unwrap().unwrap();

    // An approval lost with the newer host refuses; a prompt asks the older one.
    route(session, newer.clone(), Some(false));
    let (gate, request) = asked(&mut newer_requests).await;
    unroute(session, &newer);
    drop(request);
    gate.await.unwrap().unwrap_err();
    let refused = admit("bash", &json!({}), &ctx(session), false).await;
    let refused = refused.unwrap_err().to_string();
    assert!(refused.contains("sends a new message"), "{refused}");
    turn_starts(session);
    let (gate, request) = asked(&mut older_requests).await;
    request.response_tx.send(Some(true)).unwrap();
    gate.await.unwrap().unwrap();

    // One that left while the newer one held the route is not asked.
    route(session, newer.clone(), Some(false));
    unroute(session, &older);
    unroute(session, &newer);
    admit("bash", &json!({}), &ctx(session), false)
        .await
        .unwrap();
}

/// F-B9-6: only the refusal of a session that is gone may be forgotten.
#[test]
fn refusals_of_gone_sessions_are_dropped_past_the_limit() {
    let refusal = || {
        let mut route = (unbounded_channel().0, None, Arc::default(), vec![]);
        refuse(&mut route);
        route
    };
    let (live, _requests) = unbounded_channel();
    let mut routes: HashMap<String, Route> = ["kept", "gone-1", "gone-2"]
        .map(|id| (id.to_string(), refusal()))
        .into();
    routes.insert("gone-live".into(), (live, None, Arc::default(), vec![]));
    prune(&mut routes, 3, |id| id.starts_with("gone"));
    assert_eq!(routes.len(), 4);
    prune(&mut routes, 2, |id| id.starts_with("gone"));
    let mut left: Vec<_> = routes.keys().map(String::as_str).collect();
    left.sort_unstable();
    assert_eq!(left, ["gone-live", "kept"]);
}

/// A2-3: only a question nobody answered outlives the process.
#[tokio::test]
async fn a_note_on_disk_refuses_what_the_map_no_longer_has() {
    let home = crate::auth::test_sandbox::AuthTestSandbox::new().unwrap();
    let session = "client-approval-note";
    let noted = || note(LOST, session).unwrap().exists();
    // What a restart does to the map.
    let restart = || ROUTES.write().unwrap().remove(session);
    let ctx = ctx(session);
    let call = |ctx: ToolContext| async move { admit("bash", &json!({}), &ctx, false).await };
    let (client, mut requests) = unbounded_channel();
    route(session, client.clone(), Some(true));
    let mut asked = vec![];
    for _ in 0..2 {
        let gate = tokio::spawn(call(ctx.clone()));
        let Some(ClientInputRequest::ToolApproval(request)) = requests.recv().await else {
            panic!("expected a tool approval request");
        };
        asked.push((gate, request.response_tx));
    }
    for (left, (gate, response)) in [1, 0].into_iter().zip(asked) {
        assert!(noted(), "{left} more open");
        response.send(Some(false)).unwrap();
        gate.await.unwrap().unwrap_err();
    }
    assert!(!noted(), "every question was answered");

    for typed in [true, false] {
        remember(LOST, session);
        restart();
        let refused = call(ctx.clone()).await.unwrap_err().to_string();
        assert!(refused.contains("sends a new message"), "{refused}");
        let bound = binding(session, false, true).await;
        assert!(!bound.full_access);
        let native = bound.approver.unwrap()("call-2".into(), "Bash".into(), json!({}));
        assert_eq!(native.await, Some(false));
        // Attaching is not routing yet.
        let setup = route_during_setup(session, client.clone());
        assert!(noted());
        unroute(session, &client);
        drop(setup);
        call(ctx.clone()).await.unwrap_err();
        if typed {
            turn_starts(session);
        } else {
            route(session, client.clone(), Some(false));
            assert!(!noted());
            unroute(session, &client);
        }
        assert!(!noted());
        call(ctx.clone()).await.unwrap();
    }
    // A note that cannot be read is no permission.
    std::fs::remove_dir(home.root().join("lost-approvals")).unwrap();
    std::fs::write(home.root().join("lost-approvals"), "").unwrap();
    call(ctx).await.unwrap_err();
}

/// A2-2: the host that answers now may leave while the next one sets up.
#[tokio::test]
async fn a_host_setting_up_takes_over_from_the_one_that_answers() {
    let _home = crate::auth::test_sandbox::AuthTestSandbox::new().unwrap();
    let session = "client-approval-setup";
    let (older, mut older_requests) = unbounded_channel();
    let (newer, mut newer_requests) = unbounded_channel();
    route(session, older.clone(), Some(false));
    let setup = route_during_setup(session, newer.clone());
    let ask = || {
        let ctx = ctx(session);
        tokio::spawn(async move { admit("bash", &json!({}), &ctx, false).await })
    };
    let gate = ask();
    let Some(ClientInputRequest::ToolApproval(request)) = older_requests.recv().await else {
        panic!("the live host answers");
    };
    request.response_tx.send(Some(true)).unwrap();
    gate.await.unwrap().unwrap();
    unroute(session, &older);
    ask().await.unwrap().unwrap_err();
    drop(setup);
    route(session, newer.clone(), Some(false));
    let gate = ask();
    let Some(ClientInputRequest::ToolApproval(request)) = newer_requests.recv().await else {
        panic!("the new host answers once it routed");
    };
    request.response_tx.send(Some(true)).unwrap();
    gate.await.unwrap().unwrap();
    unroute(session, &newer);
    ask().await.unwrap().unwrap();
}
