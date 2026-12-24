// Purpose: Test that tool result callbacks reach only the inference that asked for them.
// Invariants: A callback never crosses inferences or outlives its socket.
// Outbound module/file tree:
// crates/jcode-app-core/src/tool/remote_exec/delivery_tests/callbacks.rs
// ├── crates/jcode-app-core/src/tool/remote_exec.rs
// ├── crates/jcode-app-core/src/tool/remote_exec/delivery_tests.rs
// ├── crates/jcode-base/src/provider/mod.rs
// ├── external: serde_json [test]
// └── external: tokio [test]
use super::*;
use crate::provider::NativeToolResult;

fn callback(id: u64) -> Frame {
    Frame::InferCallback {
        id,
        request_id: "same-id".into(),
        tool_name: "read".into(),
        input: serde_json::json!({}),
    }
}

#[tokio::test]
async fn replacing_the_dispatch_slot_preserves_the_original_callback_socket() {
    let session = "transport::rotating-callback";
    let (_, mut original) = attach(session).await;
    let slot = Callbacks::new(false, true);
    let (id, mut stream) = open(session, &mut original, &slot).await;
    send(&mut original, callback(id)).await;
    assert!(matches!(
        timeout(LIMIT, stream.next()).await.unwrap(),
        Some(Ok(StreamEvent::NativeToolCall { .. }))
    ));
    // No Arc other than the pending request keeps the original Client alive.
    let (replacement, mut next) = attach(session).await;
    slot.sender()
        .unwrap()
        .send(NativeToolResult::success("same-id".into(), "first".into()))
        .await
        .unwrap();
    let finish = tokio::spawn(async move { stream.next().await });
    assert!(
        matches!(read(&mut original).await, Frame::InferReceipt {id: reply, content, ..} if reply == id && content == "first")
    );
    send(&mut original, Frame::InferEnd { id, error: None }).await;
    assert!(timeout(LIMIT, finish).await.unwrap().unwrap().is_none());
    assert!(
        timeout(LIMIT, transport::read_frame(&mut original))
            .await
            .unwrap()
            .unwrap()
            .is_none()
    );
    let mut request = replacement.submit(hook(1)).unwrap();
    assert!(matches!(
        read(&mut next).await,
        Frame::RunHook { id: 1, .. }
    ));
    send(&mut next, hook_result(1)).await;
    assert!(matches!(
        request.recv(LIMIT).await.unwrap(),
        Frame::HookResult { id: 1, .. }
    ));
    unregister_session_worker(session).await;
}

#[tokio::test]
async fn identical_callback_ids_on_two_inferences_do_not_cross_or_outlive_the_socket() {
    let session = "transport::callback-routing";
    let (client, mut peer) = attach(session).await;
    let a = Callbacks::new(false, true);
    let b = Callbacks::new(false, true);
    let (id_a, mut first) = open(session, &mut peer, &a).await;
    let (id_b, mut second) = open(session, &mut peer, &b).await;
    send(&mut peer, callback(id_b)).await;
    send(&mut peer, callback(id_a)).await;
    for s in [&mut first, &mut second] {
        assert!(matches!(
            timeout(LIMIT, s.next()).await.unwrap(),
            Some(Ok(StreamEvent::NativeToolCall { .. }))
        ));
    }
    let tx_a = a.sender().unwrap();
    b.sender()
        .unwrap()
        .send(NativeToolResult::error("same-id".into(), "second".into()))
        .await
        .unwrap();
    let handle = tokio::spawn(async move { second.next().await });
    assert!(
        matches!(read(&mut peer).await,Frame::InferReceipt{id,request_id,content,is_error:true} if id==id_b && request_id=="same-id" && content=="second")
    );
    send(
        &mut peer,
        Frame::InferEnd {
            id: id_b,
            error: None,
        },
    )
    .await;
    assert!(handle.await.unwrap().is_none());
    assert!(b.sender().is_none());
    // The first stream is not being polled while the foreground tool runs.
    drop(peer);
    timeout(LIMIT, tx_a.closed()).await.unwrap();
    assert!(first.next().await.unwrap().is_err());
    assert_eq!(client.pending_count(), 0);
    unregister_session_worker(session).await;
}

#[tokio::test]
async fn legacy_callback_and_mismatched_receipt_never_get_forwarded() {
    let session = "transport::legacy-callback";
    let (client, mut peer) = attach(session).await;
    let callbacks = Callbacks::new(false, true);
    for legacy in [true, false] {
        let (id, mut stream) = open(session, &mut peer, &callbacks).await;
        if legacy {
            let event = StreamEvent::NativeToolCall {
                request_id: "x".into(),
                tool_name: "write".into(),
                input: serde_json::json!({}),
            };
            send(
                &mut peer,
                Frame::InferEvent {
                    id,
                    input_includes_cache: None,
                    event: Box::new(event),
                },
            )
            .await;
        } else {
            send(&mut peer, callback(id)).await;
            assert!(stream.next().await.unwrap().is_ok());
            callbacks
                .sender()
                .unwrap()
                .send(NativeToolResult::success("wrong".into(), "result".into()))
                .await
                .unwrap();
        }
        let err = timeout(LIMIT, stream.next())
            .await
            .unwrap()
            .unwrap()
            .unwrap_err();
        assert!(crate::network_retry::hosted_turn_stop(&err.to_string()).is_some());
        drop(stream);
        assert!(matches!(read(&mut peer).await,Frame::Cancel{id:cancel} if cancel==id));
        assert_eq!(client.pending_count(), 0);
    }
    unregister_session_worker(session).await;
}

#[tokio::test]
async fn cancelling_an_active_callback_releases_the_return_channel_and_rpc() {
    let session = "transport::callback-drop";
    let (client, mut peer) = attach(session).await;
    let slot = Callbacks::new(false, true);
    let (id, mut stream) = open(session, &mut peer, &slot).await;
    send(&mut peer, callback(id)).await;
    assert!(stream.next().await.unwrap().is_ok());
    let sender = slot.sender().unwrap();
    drop(stream);
    assert!(matches!(read(&mut peer).await,Frame::Cancel{id:cancel} if cancel==id));
    timeout(LIMIT, sender.closed()).await.unwrap();
    assert_eq!(client.pending_count(), 0);
    unregister_session_worker(session).await;
}
