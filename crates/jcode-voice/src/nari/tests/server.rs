// Purpose: Serve direct and relay handshake, audio and completion sequences on loopback.
// Invariants: Check expected headers and message order before sending scripted acknowledgements.
// Outbound module/file tree:
// crates/jcode-voice/src/nari/tests/server.rs
// ├── crates/jcode-voice/src/nari.rs
// ├── crates/jcode-voice/src/nari/prompt.rs
// ├── crates/jcode-voice/src/nari/transcript.rs
// ├── external: base64 [test]
// ├── external: futures [test]
// ├── external: serde_json [test]
// ├── external: tokio [test]
// └── external: tokio-tungstenite [test]
use super::*;
#[expect(
    clippy::result_large_err,
    reason = "tungstenite's handshake callback signature fixes the error type"
)]
pub(super) async fn relay_server(
    bearer: String,
    stream: bool,
) -> (String, tokio::task::JoinHandle<()>) {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("ws://{}/voice/realtime", listener.local_addr().unwrap());
    let task = tokio::spawn(async move {
        let (tcp, _) = listener.accept().await.unwrap();
        let mut ws = tokio_tungstenite::accept_hdr_async(
            tcp,
            move |request: &tokio_tungstenite::tungstenite::handshake::server::Request,
                  response| {
                assert_eq!(request.uri().path(), "/voice/realtime");
                assert_eq!(
                    request.headers()["authorization"],
                    format!("Bearer {bearer}")
                );
                Ok(response)
            },
        )
        .await
        .unwrap();
        let config = receive(&mut ws).await.unwrap();
        assert_eq!(
            config,
            json!({"type":"session.configure", "session":{"model":"qwen3-asr-fast", "turn_detection":null, "language":"en", "prompt":recognition_prompt()}})
        );
        send(&mut ws, json!({"type":"session.configured"}))
            .await
            .unwrap();
        if !stream {
            while let Some(Ok(_)) = ws.next().await {}
            return;
        }
        let audio = receive(&mut ws).await.unwrap();
        assert_eq!(audio["type"], "input_audio_buffer.append");
        assert_eq!(
            STANDARD.decode(audio["audio"].as_str().unwrap()).unwrap(),
            [1, 0, 255, 255]
        );
        let commit = receive(&mut ws).await.unwrap();
        assert_eq!(commit["event_id"], END);
        for value in [
            json!({"type":"transcript.partial", "item_id":"a", "transcript":"Hel"}),
            json!({"type":"input_audio_buffer.committed", "item_id":"a", "client_event_id":END}),
            json!({"type":"transcript.completed", "item_id":"a", "transcript":"Hello"}),
        ] {
            send(&mut ws, value).await.unwrap();
        }
    });
    (url, task)
}

pub(super) async fn server(events: Vec<Value>) -> (String, tokio::task::JoinHandle<()>) {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("ws://{}", listener.local_addr().unwrap());
    let task = tokio::spawn(async move {
        let (tcp, _) = listener.accept().await.unwrap();
        let mut ws = tokio_tungstenite::accept_async(tcp).await.unwrap();
        let config: Value =
            serde_json::from_str(ws.next().await.unwrap().unwrap().to_text().unwrap()).unwrap();
        assert_eq!(config["type"], "session.configure");
        assert_eq!(config["session"]["model"], "qwen3-asr-fast");
        assert!(
            config["session"]["prompt"]
                .as_str()
                .unwrap()
                .starts_with(NAME_CONTEXT)
        );
        ws.send(Message::Text(
            json!({"type":"session.configured"}).to_string(),
        ))
        .await
        .unwrap();
        loop {
            let message = ws.next().await.unwrap().unwrap();
            let value: Value = serde_json::from_str(message.to_text().unwrap()).unwrap();
            if value["type"] == "input_audio_buffer.commit" {
                assert_eq!(value["event_id"], END);
                break;
            }
            assert_eq!(value["type"], "input_audio_buffer.append");
            assert_eq!(
                STANDARD.decode(value["audio"].as_str().unwrap()).unwrap(),
                [1, 0, 255, 255]
            );
        }
        for event in events {
            ws.send(Message::Text(event.to_string())).await.unwrap();
        }
    });
    (url, task)
}
