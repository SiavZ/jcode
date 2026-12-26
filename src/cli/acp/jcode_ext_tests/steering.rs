// Purpose: Check where a steer ends up in each phase of a prompt.
// Invariants: Every steer gets one update.
// Outbound module/file tree:
// src/cli/acp/jcode_ext_tests/steering.rs
// ├── crates/jcode-base/src/transport/mod.rs
// ├── external: tokio [test]
// └── src/cli/acp/jcode_ext_tests.rs
use super::*;

const BUSY: &str = "Already processing a message";

#[tokio::test]
async fn steer_without_a_running_prompt_asks_for_a_normal_prompt() {
    let mut fx = Fixture::new(&["steer"]).await;
    fx.steer(3).await;
    let reply = fx.out().await;
    assert_eq!(reply["error"]["code"], JSONRPC_SERVER_ERROR);
    assert_eq!(reply["error"]["data"]["jcode"]["kind"], "no_active_turn");
    fx.rpc(json!({"jsonrpc":"2.0","id":4,"method":"_jcode/steer",
        "params":{"sessionId":"nope","prompt":[{"type":"text","text":"x"}]}}))
        .await;
    assert_eq!(fx.out().await["error"]["code"], JSONRPC_INVALID_PARAMS);
    fx.rpc(json!({"jsonrpc":"2.0","id":6,"method":"_jcode/steer","params":{"sessionId":"parent"}}))
        .await;
    assert_eq!(fx.out().await["error"]["code"], JSONRPC_INVALID_PARAMS);
}

#[tokio::test]
async fn steer_while_the_prompt_waits_behind_another_turn_is_declined() {
    let mut fx = Fixture::new(&["steer"]).await;
    fx.prompt().await;
    assert!(matches!(fx.request().await, Request::Message { id: 1, .. }));
    fx.session.prompt_queued.store(true, Ordering::SeqCst);
    fx.steer(11).await;
    assert_eq!(
        fx.out().await["error"]["data"]["jcode"]["kind"],
        "no_active_turn"
    );
}

#[tokio::test]
async fn steer_joins_the_daemon_turn_its_prompt_waits_behind() {
    // This client answers the approvals of daemon-started turns.
    let mut fx = Fixture::new(&["steer", "background_tasks"]).await;
    fx.prompt().await;
    assert!(matches!(fx.request().await, Request::Message { id: 1, .. }));
    fx.event(json!({"type":"error","id":1,"message":BUSY}))
        .await;
    fx.wait_queued().await;
    fx.steer(11).await;
    // The prompt is sent again on a timer meanwhile: refuse it while the turn runs.
    loop {
        match fx.request().await {
            Request::SoftInterrupt { .. } => break,
            Request::Message { id, .. } => {
                fx.event(json!({"type":"error","id":id,"message":BUSY}))
                    .await
            }
            _ => panic!("expected the steer"),
        }
    }
    assert_eq!(fx.out().await["result"]["queued"], true);
    fx.event(json!({"type":"soft_interrupt_injected","content":"also X","point":"C","client_ids":["s1"]}))
        .await;
    assert_eq!(steer_update(&fx.out().await), ("injected", Some("C")));
    fx.event(json!({"type":"done","id":900})).await;
    let Request::Message { id, content, .. } = fx.request().await else {
        panic!("the prompt runs after the turn it waited behind");
    };
    assert_eq!(content, "hello");
    fx.event(json!({"type":"done","id":id})).await;
    assert_eq!(fx.out().await["result"]["stopReason"], "end_turn");
}

#[tokio::test]
async fn steer_injected_mid_turn_is_reported_before_the_prompt_ends() {
    let mut fx = Fixture::new(&["steer"]).await;
    fx.prompt_and_steer().await;
    fx.event(json!({"type":"soft_interrupt_injected","content":"also X","point":"C","client_ids":["s1"]}))
        .await;
    assert_eq!(steer_update(&fx.out().await), ("injected", Some("C")));
    fx.event(json!({"type":"done","id":1})).await;
    let result = fx.out().await;
    assert_eq!(
        (result["id"].clone(), result["result"]["stopReason"].clone()),
        (json!(10), json!("end_turn"))
    );
    // The prompt is over: a new steer must become a prompt instead.
    fx.steer(12).await;
    assert_eq!(
        fx.out().await["error"]["data"]["jcode"]["kind"],
        "no_active_turn"
    );
}

#[tokio::test]
async fn steer_that_missed_the_turn_runs_as_a_followup_turn_in_the_same_prompt() {
    let mut fx = Fixture::new(&["steer"]).await;
    fx.prompt_and_steer().await;
    fx.event(json!({"type":"done","id":1})).await;
    let Request::CancelSoftInterrupts { id, client_ids } = fx.request().await else {
        panic!("undelivered steer must be withdrawn first");
    };
    assert_eq!(client_ids, Some(vec!["s1".to_string()]));
    fx.event(
        json!({"type":"soft_interrupts_cancelled","id":id,"cancelled":["s1"],"not_queued":[]}),
    )
    .await;
    let Request::Message {
        id: followup,
        content,
        ..
    } = fx.request().await
    else {
        panic!("expected the follow-up turn");
    };
    assert_eq!(content, "also X");
    assert_eq!(steer_update(&fx.out().await), ("followup_turn", None));
    fx.event(json!({"type":"text_delta","text":"done X"})).await;
    let chunk = fx.out().await;
    assert_eq!(chunk["params"]["update"]["content"]["text"], "done X");
    fx.event(json!({"type":"done","id":followup})).await;
    assert_eq!(fx.out().await["result"]["stopReason"], "end_turn");
}

#[tokio::test]
async fn steer_that_started_an_idle_turn_keeps_the_prompt_open_until_that_turn_ends() {
    let mut fx = Fixture::new(&["steer"]).await;
    let steer_request = fx.prompt_and_steer().await;
    fx.event(json!({"type":"done","id":1})).await;
    let Request::CancelSoftInterrupts { id, .. } = fx.request().await else {
        panic!("expected cancel probe");
    };
    fx.event(json!({"type":"soft_interrupt_injected","content":"also X","point":"turn_start","client_ids":["s1"]}))
        .await;
    assert_eq!(
        steer_update(&fx.out().await),
        ("injected", Some("turn_start"))
    );
    fx.event(
        json!({"type":"soft_interrupts_cancelled","id":id,"cancelled":[],"not_queued":["s1"]}),
    )
    .await;
    fx.event(json!({"type":"text_delta","text":"steered"}))
        .await;
    assert_eq!(
        fx.out().await["params"]["update"]["content"]["text"],
        "steered"
    );
    fx.event(json!({"type":"done","id":steer_request})).await;
    assert_eq!(fx.out().await["result"]["stopReason"], "end_turn");
}

#[tokio::test]
async fn steer_the_daemon_never_queued_is_reported_cancelled() {
    let mut fx = Fixture::new(&["steer"]).await;
    fx.prompt_and_steer().await;
    fx.event(json!({"type":"done","id":1})).await;
    let Request::CancelSoftInterrupts { id, .. } = fx.request().await else {
        panic!("expected cancel probe");
    };
    fx.event(
        json!({"type":"soft_interrupts_cancelled","id":id,"cancelled":[],"not_queued":["s1"]}),
    )
    .await;
    assert_eq!(steer_update(&fx.out().await), ("cancelled", None));
    assert_eq!(fx.out().await["result"]["stopReason"], "end_turn");
}

#[tokio::test]
async fn every_steer_is_reported_when_the_followup_cannot_be_sent() {
    let mut fx = Fixture::new(&["steer"]).await;
    fx.prompt_and_steer().await;
    fx.rpc(json!({"jsonrpc":"2.0","id":12,"method":"_jcode/steer",
        "params":{"sessionId":"parent","clientId":"s2","prompt":[{"type":"text","text":"and Y"}]}}))
        .await;
    assert!(matches!(fx.request().await, Request::SoftInterrupt { .. }));
    assert_eq!(fx.out().await["id"], 12);
    fx.event(json!({"type":"done","id":1})).await;
    let Request::CancelSoftInterrupts { id, .. } = fx.request().await else {
        panic!("expected cancel probe");
    };
    fx.event(json!({"type":"soft_interrupts_cancelled","id":id,
        "cancelled":["s1","s2"],"not_queued":[]}))
        .await;
    // The daemon goes away before the follow-up turn is written.
    let (_, gone) = crate::transport::stream_pair().unwrap();
    let (requests, events) = gone.into_split();
    fx.requests = BufReader::new(requests);
    fx.events = events;
    for client in ["s1", "s2"] {
        let frame = fx.out().await;
        assert_eq!(frame["params"]["clientId"], client, "{frame}");
        assert_eq!(frame["params"]["status"], "cancelled", "{frame}");
    }
    assert_eq!(fx.out().await["error"]["code"], JSONRPC_INTERNAL_ERROR);
}

/// Two steers miss the turn and run as one follow-up, which a turn the daemon
/// started in between refuses. Returns the refused follow-up's id.
async fn refused_followup(fx: &mut Fixture) -> u64 {
    fx.prompt_and_steer().await;
    fx.event(json!({"type":"ack","id":1})).await;
    fx.event(json!({"type":"tokens","input":10,"output":2}))
        .await;
    assert_eq!(fx.out().await["params"]["update"]["used"], 10);
    fx.rpc(json!({"jsonrpc":"2.0","id":12,"method":"_jcode/steer",
        "params":{"sessionId":"parent","clientId":"s2","prompt":[
            {"type":"text","text":"and Y"},
            {"type":"image","mimeType":"image/png","data":"aGk="}]}}))
        .await;
    assert!(matches!(fx.request().await, Request::SoftInterrupt { .. }));
    assert_eq!(fx.out().await["id"], 12);
    fx.event(json!({"type":"done","id":1})).await;
    let Request::CancelSoftInterrupts { id, .. } = fx.request().await else {
        panic!("expected cancel probe");
    };
    fx.event(json!({"type":"soft_interrupts_cancelled","id":id,
        "cancelled":["s1","s2"],"not_queued":[]}))
        .await;
    let Request::Message {
        id,
        content,
        images,
        ..
    } = fx.request().await
    else {
        panic!("expected the follow-up turn");
    };
    assert_eq!((content.as_str(), images.len()), ("also X\n\nand Y", 1));
    for client in ["s1", "s2"] {
        let frame = fx.out().await;
        assert_eq!(frame["params"]["clientId"], client, "{frame}");
        assert_eq!(frame["params"]["status"], "followup_turn", "{frame}");
    }
    fx.event(json!({"type":"error","id":id,"message":BUSY}))
        .await;
    fx.wait_queued().await;
    id
}

#[tokio::test]
async fn steers_that_missed_the_turn_run_as_one_followup_that_waits_out_a_busy_daemon() {
    let mut fx = Fixture::new(&["steer"]).await;
    let refused = refused_followup(&mut fx).await;
    // Another client stops the daemon's turn. That does not stop this prompt,
    // and the tokens of that turn are not this prompt's.
    fx.event(json!({"type":"tokens","input":999,"output":99}))
        .await;
    assert_eq!(fx.out().await["params"]["update"]["used"], 999);
    fx.event(json!({"type":"interrupted"})).await;
    let Request::Message { id, content, .. } = fx.request().await else {
        panic!("the follow-up is sent again");
    };
    assert_ne!(id, refused);
    assert_eq!(content, "also X\n\nand Y");
    // The daemon's turn still runs: what arrives before the next refusal is not ours.
    fx.event(json!({"type":"tokens","input":500,"output":50}))
        .await;
    assert_eq!(fx.out().await["params"]["update"]["used"], 500);
    fx.event(json!({"type":"error","id":id,"message":BUSY}))
        .await;
    fx.wait_queued().await;
    fx.event(json!({"type":"interrupted"})).await;
    let Request::Message { id, .. } = fx.request().await else {
        panic!("the follow-up is sent a third time");
    };
    fx.event(json!({"type":"done","id":id})).await;
    let result = fx.out().await;
    assert_eq!(result["result"]["stopReason"], "end_turn", "{result}");
    assert_eq!(result["result"]["usage"]["inputTokens"], 10, "{result}");
}

#[tokio::test]
async fn cancel_while_the_followup_waits_leaves_the_daemon_turn_alone() {
    let mut fx = Fixture::new(&["steer"]).await;
    refused_followup(&mut fx).await;
    fx.rpc(json!({"jsonrpc":"2.0","method":"session/cancel","params":{"sessionId":"parent"}}))
        .await;
    let result = fx.out().await;
    assert_eq!(result["result"]["stopReason"], "cancelled", "{result}");
    assert_eq!(result["result"]["usage"]["inputTokens"], 10, "{result}");
    let mut line = String::new();
    while let Ok(read) = tokio::time::timeout(
        std::time::Duration::from_millis(400),
        fx.requests.read_line(&mut line),
    )
    .await
    {
        read.unwrap();
        assert!(line.contains("set_tool_approval"), "{line}");
        line.clear();
    }
}

#[tokio::test]
async fn steer_left_by_a_prompt_that_broke_off_is_reported_in_the_next_prompt() {
    let mut fx = Fixture::new(&["steer"]).await;
    fx.prompt_and_steer().await;
    // A frame the bridge cannot read ends the prompt; the daemon keeps its queue.
    fx.events.write_all(b"not json\n").await.unwrap();
    assert_eq!(fx.out().await["error"]["code"], JSONRPC_INTERNAL_ERROR);
    fx.prompt().await;
    let Request::Message { id, .. } = fx.request().await else {
        panic!("expected the second prompt");
    };
    fx.event(json!({"type":"soft_interrupt_injected","content":"also X","point":"D","client_ids":["s1"]}))
        .await;
    assert_eq!(steer_update(&fx.out().await), ("injected", Some("D")));
    fx.event(json!({"type":"done","id":id})).await;
    assert_eq!(fx.out().await["result"]["stopReason"], "end_turn");
}

#[tokio::test]
async fn cancelled_prompt_withdraws_and_reports_undelivered_steers() {
    let mut fx = Fixture::new(&["steer"]).await;
    fx.prompt_and_steer().await;
    fx.rpc(json!({"jsonrpc":"2.0","method":"session/cancel","params":{"sessionId":"parent"}}))
        .await;
    assert!(matches!(fx.request().await, Request::Cancel { .. }));
    fx.event(json!({"type":"error","id":1,"message":"interrupted"}))
        .await;
    assert!(matches!(
        fx.request().await,
        Request::CancelSoftInterrupts { client_ids: Some(ids), .. } if ids == ["s1"]
    ));
    assert_eq!(steer_update(&fx.out().await), ("cancelled", None));
    assert_eq!(fx.out().await["result"]["stopReason"], "cancelled");
}

#[tokio::test]
async fn steer_while_the_daemon_is_asked_what_it_still_queues_is_declined() {
    let mut fx = Fixture::new(&["steer"]).await;
    fx.prompt_and_steer().await;
    fx.event(json!({"type":"done","id":1})).await;
    assert!(matches!(
        fx.request().await,
        Request::CancelSoftInterrupts { .. }
    ));
    fx.steer(13).await;
    assert_eq!(
        fx.out().await["error"]["data"]["jcode"]["kind"],
        "no_active_turn"
    );
}
