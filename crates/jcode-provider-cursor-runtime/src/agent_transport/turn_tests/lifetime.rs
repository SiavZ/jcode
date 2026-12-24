// Purpose: Check idle and receipt deadlines, consumer cancellation and closed or overloaded tool result routes.
// Invariants: Idle text is not success, and a finished turn leaves no result route behind.
// Outbound module/file tree:
// crates/jcode-provider-cursor-runtime/src/agent_transport/turn_tests/lifetime.rs
// ├── crates/jcode-message-types/src/lib.rs
// ├── crates/jcode-provider-core/src/lib.rs
// ├── crates/jcode-provider-cursor-runtime/src/agent_transport/turn_tests.rs
// ├── crates/jcode-provider-cursor-runtime/src/multiplexer.rs
// ├── external: std [test]
// └── external: tokio [test]
use super::*;

#[tokio::test(start_paused = true)]
async fn text_idle_is_not_a_success_trailer() {
    let mut exchange = Exchange::open(200).await;
    exchange.send(text("partial"));
    assert!(matches!(
        exchange.event().await.unwrap(),
        StreamEvent::TextDelta(_)
    ));
    tokio::time::advance(Duration::from_secs(31)).await;
    assert!(exchange.failure().await.to_string().contains("timed out"));
}

#[tokio::test(start_paused = true)]
async fn missing_receipt_has_its_own_deadline_even_with_other_activity() {
    let mut exchange = Exchange::open(200).await;
    exchange.send(call(1, "exec", "tool"));
    let id = exchange.request_id().await;
    tokio::time::advance(Duration::from_secs(290)).await;
    exchange.send([text("progress"), call(2, "other", "other")].concat());
    assert!(matches!(
        exchange.event().await.unwrap(),
        StreamEvent::TextDelta(_)
    ));
    let _other = exchange.request_id().await;
    tokio::time::advance(Duration::from_secs(11)).await;
    assert!(
        exchange
            .failure()
            .await
            .to_string()
            .contains("native tool results")
    );
    assert!(
        exchange
            .callbacks
            .dispatch(NativeToolResult::success(id, "late".into()))
            .is_err()
    );
}

#[tokio::test]
async fn consumer_drop_cancels_an_idle_turn_and_removes_the_result_route() {
    let mut exchange = Exchange::open(200).await;
    exchange.send(call(1, "exec", "tool"));
    let id = exchange.request_id().await;
    drop(exchange.events);
    timeout(Duration::from_secs(1), exchange.tasks.join_next())
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    assert!(
        exchange
            .callbacks
            .dispatch(NativeToolResult::success(id, "late".into()))
            .is_err()
    );
    assert!(exchange.callbacks.routes.lock().unwrap().is_empty());
}

#[tokio::test]
async fn closed_callback_route_errors_immediately_while_a_tool_is_pending() {
    let mut exchange = Exchange::open(200).await;
    exchange.send(call(1, "exec", "tool"));
    let _id = exchange.request_id().await;
    exchange.callbacks.routes.lock().unwrap().clear();
    assert!(
        exchange
            .failure()
            .await
            .to_string()
            .contains("route closed")
    );
}

#[test]
fn an_overloaded_route_fails_closed_without_blocking_other_streams() {
    let mux = ToolResultMultiplexer::new();
    let (slow, mut slow_rx) = mpsc::channel(1);
    let (fast, mut fast_rx) = mpsc::channel(1);
    let _slow = mux.register("slow", slow);
    let _fast = mux.register("fast", fast);
    let receipt = |id: &str| NativeToolResult::success(id.into(), "done".into());
    mux.dispatch(receipt("slow:1:first")).unwrap();
    assert!(mux.dispatch(receipt("slow:2:second")).is_err());
    assert!(slow_rx.is_closed());
    assert_eq!(slow_rx.try_recv().unwrap().request_id, "slow:1:first");
    mux.dispatch(receipt("fast:3:third")).unwrap();
    assert_eq!(fast_rx.try_recv().unwrap().request_id, "fast:3:third");
}
