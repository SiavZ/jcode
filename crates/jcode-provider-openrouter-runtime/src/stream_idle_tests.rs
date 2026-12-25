//! Loopback regressions: the idle limit counts received bytes, not parsed events.
use super::*;
use crate::tests::{ENV_LOCK, EnvVarGuard};
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::time::Duration;

/// Stream one chat reply with a 1 s idle limit. The server sends the headers,
/// runs `quiet`, which may send only bytes that yield no event, then answers.
fn reply_after(quiet: fn(&mut TcpStream)) -> (Result<()>, String) {
    let _lock = ENV_LOCK.lock();
    let _idle = EnvVarGuard::set("JCODE_STREAM_IDLE_TIMEOUT_SECS", "1");
    jcode_base::config::invalidate_config_cache();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let api_base = format!("http://{}/v1", listener.local_addr().unwrap());
    let server = std::thread::spawn(move || {
        let (mut socket, _) = listener.accept().unwrap();
        let _ = socket.read(&mut [0; 65536]).unwrap();
        socket
            .write_all(
                b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\n",
            )
            .unwrap();
        quiet(&mut socket);
        // The client is gone after a timeout.
        let _ = socket.write_all(b"data: {\"choices\":[{\"delta\":{\"content\":\"done\"},\"finish_reason\":\"stop\"}]}\n\ndata: [DONE]\n\n");
    });
    let reply = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap()
        .block_on(async {
            let (tx, mut rx) = mpsc::channel(64);
            let result = stream_response(
                Client::builder().no_proxy().build().unwrap(),
                api_base,
                ProviderAuth::None {
                    label: "test".into(),
                },
                false,
                "test",
                &mut serde_json::json!({"model": "test/model", "messages": [], "stream": true}),
                false,
                false,
                tx,
                Arc::new(Mutex::new(None)),
                "test/model".into(),
                false,
                &mut AttemptUsage::default(),
            )
            .await;
            let mut text = String::new();
            while let Some(event) = rx.recv().await {
                if let Ok(StreamEvent::TextDelta(delta)) = event {
                    text.push_str(&delta);
                }
            }
            (result, text)
        });
    server.join().unwrap();
    reply
}

#[test]
fn keepalive_comments_extend_the_idle_window() {
    let (result, text) = reply_after(|socket| {
        for _ in 0..15 {
            // Ignore a client that gave up, so its own error is reported.
            let _ = socket.write_all(b": OPENROUTER PROCESSING\n\n");
            std::thread::sleep(Duration::from_millis(100));
        }
    });
    assert!(result.is_ok(), "{result:?}");
    assert_eq!(text, "done");
}

#[test]
fn a_stream_that_goes_silent_still_times_out() {
    let (result, text) = reply_after(|socket| {
        socket.write_all(b": OPENROUTER PROCESSING\n\n").unwrap();
        // Returns once the client closes the connection.
        let _ = socket.read(&mut [0; 1]);
    });
    let error = format!("{:#}", result.unwrap_err());
    assert!(error.contains("no data received for 1 seconds"), "{error}");
    assert_eq!(text, "");
}
