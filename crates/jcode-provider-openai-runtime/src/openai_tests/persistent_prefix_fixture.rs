// Purpose: Serve the loopback Responses socket and run one conversation turn while checking its transport and learned prefix.
// Invariants: Every cursor and hash comes from a response, never from fabricated persistent state.
// Outbound module/file tree:
// crates/jcode-provider-openai-runtime/src/openai_tests/persistent_prefix_fixture.rs
// ├── crates/jcode-base/src/provider/openai_request.rs
// ├── crates/jcode-message-types/src/cache.rs
// ├── crates/jcode-message-types/src/lib.rs
// ├── crates/jcode-provider-core/src/fingerprint.rs
// ├── crates/jcode-provider-openai-runtime/src/lib.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_provider_impl/provider.rs
// ├── crates/jcode-provider-openai-runtime/src/openai_tests/websocket_prewarm.rs
// ├── external: futures [test]
// ├── external: serde_json [test]
// ├── external: tokio [test]
// └── external: tokio-tungstenite [test]
// Exercise the public completion stream against a deterministic loopback server.
// No persistent state is fabricated: every cursor/hash is learned from a response.
use jcode_message_types::cache::{CacheObservation, WebSocketReset, WireInput};

type PrefixTestSocket = tokio_tungstenite::WebSocketStream<tokio::net::TcpStream>;

// A cold model catalog may be fetched before the Responses handshake.
async fn prefix_test_accept(listener: &tokio::net::TcpListener) -> tokio::net::TcpStream {
    use tokio::io::AsyncWriteExt;
    loop {
        let (mut tcp, _) = listener.accept().await.unwrap();
        let mut head = [0; 32];
        let n = tcp.peek(&mut head).await.unwrap();
        if !head[..n].starts_with(b"GET /v1/models ") {
            return tcp;
        }
        tcp.write_all(b"HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: 11\r\nConnection: close\r\n\r\n{\"data\":[]}").await.unwrap();
    }
}

async fn prefix_test_request(socket: &mut PrefixTestSocket) -> Value {
    loop {
        match socket
            .next()
            .await
            .expect("request frame")
            .expect("valid frame")
        {
            WsMessage::Text(text) => return serde_json::from_str(&text).expect("request JSON"),
            WsMessage::Ping(payload) => socket.send(WsMessage::Pong(payload)).await.unwrap(),
            other => panic!("expected response.create, got {other:?}"),
        }
    }
}

async fn prefix_test_response(socket: &mut PrefixTestSocket, id: &str) {
    prefix_test_output(socket, id, None).await;
}

async fn prefix_test_output(socket: &mut PrefixTestSocket, id: &str, output: Option<&Value>) {
    use serde_json::json;

    for event in [
        json!({"type":"response.created","response":{"id":id}}),
        match output {
            Some(item) => json!({"type":"response.output_item.done","item":item}),
            None => json!({"type":"response.output_text.delta","delta":id}),
        },
        json!({"type":"response.completed","response":{"id":id,"status":"completed","output":output.as_slice()}}),
    ] {
        socket
            .send(WsMessage::Text(event.to_string()))
            .await
            .unwrap();
    }
}

enum PrefixTurn<'a> {
    Initial,
    Append(&'a WireInput),
    Changed {
        previous: &'a WireInput,
        index: usize,
    },
}

async fn prefix_test_stream(
    provider: &OpenAIProvider,
    messages: &[ChatMessage],
    tools: &[ToolDefinition],
    turn: PrefixTurn<'_>,
) -> (String, WireInput) {
    use jcode_provider_core::fingerprint::stable_hash_json;

    let mut events = provider
        .complete(messages, tools, "prefix fixture", None)
        .await
        .unwrap();
    let mut text = String::new();
    let mut finished = false;
    let mut wire = None;
    let mut connections = Vec::new();
    let mut resets = Vec::new();
    while let Some(event) = events.next().await {
        match event.expect("valid completion event") {
            StreamEvent::CacheObservation(CacheObservation::Input(input)) => {
                assert!(wire.replace(input).is_none(), "duplicate wire input");
            }
            StreamEvent::CacheObservation(CacheObservation::WebSocketReset(reason)) => {
                resets.push(reason);
            }
            StreamEvent::ConnectionType { connection } => connections.push(connection),
            StreamEvent::TextDelta(delta) => text.push_str(&delta),
            StreamEvent::MessageEnd { .. } => finished = true,
            StreamEvent::Error { message, .. } => panic!("completion failed: {message}"),
            _ => {}
        }
    }
    assert!(finished);
    let wire = wire.expect("full normalized wire input");
    let instructions = if provider.model() == "gpt-6.3-astra" {
        "" // Astra moves the instructions to a developer item.
    } else {
        "prefix fixture"
    };
    assert_eq!(wire.system, Some(stable_hash_json(instructions)));
    assert_eq!(wire.tools, Some(stable_hash_json(&build_tools(tools))));
    match turn {
        PrefixTurn::Initial => {
            assert_eq!(connections, ["websocket/persistent-fresh"]);
            assert!(resets.is_empty(), "unexpected initial reset: {resets:?}");
        }
        PrefixTurn::Append(previous) => {
            assert_eq!(connections, ["websocket/persistent-reuse"]);
            assert!(resets.is_empty(), "unexpected append reset: {resets:?}");
            // The observation covers the full request, not just the delta sent
            // over the socket with previous_response_id.
            assert!(wire.items.len() > previous.items.len());
            assert!(wire.items.starts_with(&previous.items));
        }
        PrefixTurn::Changed { previous, index } => {
            assert_eq!(connections, ["websocket/persistent-fresh"]);
            assert_eq!(resets, [WebSocketReset::PrefixChanged]);
            assert_eq!(&wire.items[..index], &previous.items[..index]);
            assert_ne!(wire.items[index], previous.items[index]);
        }
    }
    (text, wire)
}

async fn prefix_test_complete(
    provider: &OpenAIProvider,
    messages: &[ChatMessage],
    id: &str,
    turn: PrefixTurn<'_>,
) -> WireInput {
    let (text, wire) = prefix_test_stream(provider, messages, &[], turn).await;
    assert_eq!(text, id);
    let guard = provider.persistent_ws.lock().await;
    let state = guard.as_ref().expect("completed response retained");
    let input = prefix_fixture_input(&provider.model(), messages);
    assert_eq!(state.last_response_id, id);
    assert_eq!(state.last_input_item_count, input.len());
    assert_eq!(
        state.last_input_item_hashes,
        persistent_ws_input_item_hashes(&input)
    );
    assert_eq!(wire.items, state.last_input_item_hashes);
    wire
}

fn prefix_fixture_input(model: &str, messages: &[ChatMessage]) -> Vec<Value> {
    let mut input = build_responses_input(messages);
    if model == "gpt-6.3-astra" {
        input.insert(
            0,
            serde_json::json!({"role":"developer", "content":"prefix fixture"}),
        );
    }
    input
}

async fn prefix_test_provider() -> OpenAIProvider {
    let provider = prewarm_test_provider().await;
    provider.set_model("gpt-5.6-sol").unwrap();
    provider.set_transport("websocket").unwrap();
    provider
}
