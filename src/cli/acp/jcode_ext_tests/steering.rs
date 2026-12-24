// Purpose: Check where a steer ends up in each phase of a prompt.
// Invariants: Every steer gets one update.
// Outbound module/file tree:
// src/cli/acp/jcode_ext_tests/steering.rs
// ├── external: tokio [test]
// └── src/cli/acp/jcode_ext_tests.rs
use super::*;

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
