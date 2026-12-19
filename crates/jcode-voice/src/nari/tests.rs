// Purpose: Check TLS selection, relay validation, prompt normalization and out-of-order transcription events.
// Invariants: Use synthetic messages and loopback endpoints and assert cancellation and sanitized failures.
// Outbound module/file tree:
// crates/jcode-voice/src/nari/tests.rs
// ├── crates/jcode-voice/src/lib.rs
// ├── crates/jcode-voice/src/nari.rs
// ├── crates/jcode-voice/src/nari/prompt.rs
// ├── crates/jcode-voice/src/nari/tests/server.rs
// ├── crates/jcode-voice/src/nari/transcript.rs
// ├── external: futures [test]
// ├── external: rustls [test]
// ├── external: serde_json [test]
// ├── external: tokio [test]
// ├── external: tokio-tungstenite [test]
// └── external: webpki-roots [test]
use super::prompt::{BUILTIN_VOCABULARY, MAX_PROMPT_CHARS, NAME_CONTEXT, build_prompt};
mod server;
use super::*;
use server::{relay_server, server};

#[test]
fn bundled_tls_roots_are_complete_without_native_store() {
    // No native loader or environment override participates in this store.
    // Run with SSL_CERT_FILE/SSL_CERT_DIR pointing to missing paths as well.
    let roots = bundled_root_store();
    assert!(!roots.is_empty());
    assert_eq!(roots.len(), webpki_roots::TLS_SERVER_ROOTS.len());
    for (actual, expected) in roots.roots.iter().zip(webpki_roots::TLS_SERVER_ROOTS) {
        assert_eq!(actual, expected);
    }
}

#[test]
fn bundled_tls_connector_uses_rustls_even_with_unified_features() {
    let _ = rustls::crypto::aws_lc_rs::default_provider().install_default();
    let tokio_tungstenite::Connector::Rustls(config) = tls_connector() else {
        panic!("voice must use the explicit bundled-root rustls connector");
    };
    assert!(config.enable_sni);
    assert!(!config.client_auth_cert_resolver.has_certs());
    let connection = rustls::ClientConnection::new(
        config,
        rustls::pki_types::ServerName::try_from("relay.example").unwrap(),
    );
    assert!(connection.is_ok());
}

#[tokio::test]
async fn relay_rejects_unsafe_urls_and_invalid_bearers_before_network() {
    assert_rejected_relay_urls().await;
    assert!(validate_relay_url("wss://relay.example/api/voice/realtime").is_ok());
    for bearer in [
        String::new(),
        "x".repeat(4097),
        "bad\r\nheader".into(),
        "bad bearer".into(),
    ] {
        assert!(matches!(
            NariSession::connect_relay(
                "wss://relay.invalid/voice/realtime",
                &bearer,
                Arc::new(AtomicBool::new(false))
            )
            .await,
            Err(VoiceError::NariNotConfigured)
        ));
    }
    assert!(matches!(
        NariSession::connect(&"x".repeat(1025), Arc::new(AtomicBool::new(false))).await,
        Err(VoiceError::NariNotConfigured)
    ));
}

#[tokio::test]
async fn relay_auth_configure_partial_and_final_reuse_protocol() {
    let bearer = "x".repeat(4096);
    let (url, server) = relay_server(bearer.clone(), true).await;
    let session = NariSession::connect_relay(&url, &bearer, Arc::new(AtomicBool::new(false)))
        .await
        .unwrap();
    let (tx, rx) = nari_pcm_channel();
    tx.send(vec![1, -1]).await.unwrap();
    drop(tx);
    let mut events = Vec::new();
    assert_eq!(
        session.run(rx, |event| events.push(event)).await.unwrap(),
        "Hello"
    );
    assert!(
        events
            .iter()
            .any(|event| matches!(event, NariEvent::Transcript(text) if text == "Hel"))
    );
    assert!(matches!(events.last(), Some(NariEvent::Finished(Ok(text))) if text == "Hello"));
    server.await.unwrap();
}

#[tokio::test]
async fn relay_cancellation_interrupts_setup_and_streaming() {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let cancel = Arc::new(AtomicBool::new(false));
    let c = cancel.clone();
    let trigger = tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(30)).await;
        c.store(true, Ordering::SeqCst);
    });
    assert!(matches!(
        NariSession::connect_relay(
            &format!("ws://{}/voice/realtime", listener.local_addr().unwrap()),
            "test",
            cancel
        )
        .await,
        Err(VoiceError::Cancelled)
    ));
    trigger.await.unwrap();
    let (url, server) = relay_server("test".into(), false).await;
    let cancel = Arc::new(AtomicBool::new(false));
    let session = NariSession::connect_relay(&url, "test", cancel.clone())
        .await
        .unwrap();
    let (_tx, rx) = nari_pcm_channel();
    cancel.store(true, Ordering::SeqCst);
    let mut events = Vec::new();
    assert_eq!(
        session.run(rx, |event| events.push(event)).await,
        Err(VoiceError::Cancelled)
    );
    assert!(matches!(
        events.last(),
        Some(NariEvent::Finished(Err(VoiceError::Cancelled)))
    ));
    server.await.unwrap();
}

#[test]
fn silent_prompt_leaks_are_dropped_but_real_speech_is_kept() {
    for leak in [
        build_prompt(&[]).as_str(),
        "Jcode Desktop, Handterm, Nari, TypeSafe, GPUI",
    ] {
        assert_eq!(correct_transcript(leak), "", "{leak}");
    }
    for real in [
        "Okay Jeff. Thanks Jeff.",
        "Tell the user about Jcode Desktop and Handterm today.",
        "Can you ask Codex, Claude and OpenAI models to review the swarm hot reload code?",
    ] {
        assert_eq!(correct_transcript(real), real, "{real}");
    }
}
#[test]
fn product_name_mishearings_are_corrected() {
    assert_eq!(
        correct_transcript("Hey, Jeff. Open the JCode desktop and ask jeff's route."),
        "Hey, Jeff. Open the Jcode Desktop and ask jeff's route."
    );
    assert_eq!(
        correct_transcript("J code, j-code, Jay code"),
        "Jcode, Jcode, Jcode"
    );
    // Whole words only.
    assert_eq!(correct_transcript("Jefferson jcoder"), "Jefferson jcoder");

    assert_eq!(
        correct_transcript("Jade code and jake-code"),
        "Jcode and Jcode"
    );
}

#[test]
fn transcription_cost_uses_published_hourly_rate() {
    assert_eq!(estimated_transcription_usd(Duration::from_secs(3600)), 0.12);
    assert!((estimated_transcription_usd(Duration::from_secs(30)) - 0.001).abs() < 1e-12);
}

#[cfg(not(feature = "desktop-config"))]
#[test]
fn lightweight_prompt_uses_builtin_vocabulary() {
    assert_eq!(recognition_prompt(), build_prompt(&[]));
    assert!(recognition_prompt().contains("Jcode"));
}

#[test]
fn prompt_merges_user_terms_dedupes_and_stays_bounded() {
    let prompt = build_prompt(&[
        "  Alice   Zhang ".into(),
        "jcode".into(),
        "".into(),
        "bad\nterm".into(),
        ",Kubernetes,".into(),
    ]);
    assert!(prompt.starts_with(NAME_CONTEXT));
    assert!(!prompt.to_lowercase().contains("jev"));
    let terms = prompt.strip_prefix(NAME_CONTEXT).unwrap();
    assert!(terms.starts_with("Jcode, Jcode Desktop, Handterm"));
    assert!(terms.ends_with(", Alice Zhang, Kubernetes."));

    assert_eq!(terms.matches("code").count(), 2, "jcode deduped: {prompt}");
    assert!(!prompt.contains("bad"));
    let long = build_prompt(&(0..500).map(|i| format!("term{i}")).collect::<Vec<_>>());
    assert!(long.chars().count() <= MAX_PROMPT_CHARS);
    assert!(
        long.strip_prefix(NAME_CONTEXT)
            .unwrap()
            .trim_end_matches('.')
            .split(", ")
            .all(|t| t.starts_with("term") || BUILTIN_VOCABULARY.contains(&t))
    );
}
#[tokio::test]
async fn final_ack_waits_for_all_auto_commits_and_aggregates_revisions() {
    let events = vec![
        json!({"type":"input_audio_buffer.committed","item_id":"a","commit_reason":"duration"}),
        json!({"type":"transcript.partial","item_id":"a","transcript":"Hel"}),
        json!({"type":"input_audio_buffer.committed","item_id":"b","client_event_id":END}),
        json!({"type":"transcript.completed","item_id":"b","transcript":"world"}),
        json!({"type":"transcript.completed","item_id":"a","transcript":"Hello"}),
    ];
    let (url, task) = server(events).await;
    let session = NariSession::connect_to(&url, "test", Arc::new(AtomicBool::new(false)))
        .await
        .unwrap();
    let (tx, rx) = nari_pcm_channel();
    tx.send(vec![1, -1]).await.unwrap();
    drop(tx);
    let mut updates = Vec::new();
    let result = session.run(rx, |e| updates.push(e)).await.unwrap();
    assert_eq!(result, "Hello world");
    assert!(matches!(updates.first(), Some(NariEvent::Started)));
    assert!(matches!(updates.last(),Some(NariEvent::Finished(Ok(s))) if s=="Hello world"));
    task.await.unwrap();
}
#[tokio::test]
async fn empty_final_commit_waits_for_pending_duration_item() {
    let (url, task) = server(vec![
        json!({"type":"input_audio_buffer.committed","item_id":"a"}),
        json!({"type":"input_audio_buffer.commit_empty","client_event_id":END}),
        json!({"type":"transcript.completed","item_id":"a","transcript":"kept"}),
    ])
    .await;
    let session = NariSession::connect_to(&url, "test", Arc::new(AtomicBool::new(false)))
        .await
        .unwrap();
    let (tx, rx) = nari_pcm_channel();
    drop(tx);
    assert_eq!(session.run(rx, |_| {}).await.unwrap(), "kept");
    task.await.unwrap();
}
#[tokio::test]
async fn empty_recording_can_finalize() {
    let (url, task) = server(vec![
        json!({"type":"input_audio_buffer.commit_empty","client_event_id":END}),
    ])
    .await;
    let session = NariSession::connect_to(&url, "test", Arc::new(AtomicBool::new(false)))
        .await
        .unwrap();
    let (tx, rx) = nari_pcm_channel();
    drop(tx);
    assert_eq!(session.run(rx, |_| {}).await.unwrap(), "");
    task.await.unwrap();
}
#[tokio::test]
async fn cancellation_interrupts_handshake_without_credentials_or_audio() {
    let cancel = Arc::new(AtomicBool::new(true));
    assert!(matches!(
        NariSession::connect("", cancel).await,
        Err(VoiceError::Cancelled)
    ));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let cancel = Arc::new(AtomicBool::new(false));
    let c = cancel.clone();
    let task = tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(30)).await;
        c.store(true, Ordering::SeqCst);
    });
    assert!(matches!(
        NariSession::connect_to(
            &format!("ws://{}", listener.local_addr().unwrap()),
            "test",
            cancel
        )
        .await,
        Err(VoiceError::Cancelled)
    ));
    task.await.unwrap();
}
#[test]
fn completed_before_committed_and_late_partial_are_safe() {
    let mut s = TranscriptState::default();
    s.apply(
        &json!({"type":"transcript.completed","item_id":"a","transcript":"final"}),
        false,
    )
    .unwrap();
    s.apply(
        &json!({"type":"input_audio_buffer.committed","item_id":"a"}),
        false,
    )
    .unwrap();
    s.apply(
        &json!({"type":"transcript.partial","item_id":"a","transcript":"stale"}),
        false,
    )
    .unwrap();
    assert!(s.pending.is_empty());
    assert_eq!(s.text(), "final");
    assert_eq!(
        s.apply(
            &json!({"type":"transcript.partial","item_id":42,"transcript":"secret"}),
            false
        ),
        Err(VoiceError::InvalidResponse)
    );
    assert_eq!(
        s.apply(&json!({"type":"error","error":{"message":"secret"}}), false),
        Err(VoiceError::NariRejected)
    );
    assert!(!VoiceError::NariRejected.to_string().contains("secret"));
}
#[tokio::test]
async fn nari_transport_categories_expose_no_provider_content() {
    use tokio_tungstenite::tungstenite::protocol::{CloseFrame, frame::coding::CloseCode};
    for (code, expected) in [
        (4401, VoiceError::NariNotConfigured),
        (4402, VoiceError::NariCreditsExhausted),
        (4429, VoiceError::Http(429)),
        (1011, VoiceError::Network),
    ] {
        let close = CloseFrame {
            code: CloseCode::from(code),
            reason: "private provider detail".into(),
        };
        let mut socket = futures::stream::iter([Ok(Message::Close(Some(close)))]);
        assert_eq!(receive(&mut socket).await, Err(expected));
    }
    for (code, expected) in [
        ("INVALID_API_KEY", VoiceError::NariNotConfigured),
        ("INSUFFICIENT_CREDITS", VoiceError::NariCreditsExhausted),
        ("RATE_LIMITED", VoiceError::Http(429)),
        ("private provider detail", VoiceError::NariRejected),
    ] {
        assert_eq!(
            provider_error(&json!({"error":{"code":code,"message":"private"}})),
            expected
        );
    }
}

#[test]
fn handshake_statuses_are_sanitized() {
    use tokio_tungstenite::tungstenite::{Error, http::Response};
    for (status, expected) in [
        (401, VoiceError::NariNotConfigured),
        (403, VoiceError::NariNotConfigured),
        (402, VoiceError::NariCreditsExhausted),
        (429, VoiceError::Http(429)),
    ] {
        let response = Response::builder()
            .status(status)
            .body(Some(b"secret provider body".to_vec()))
            .unwrap();
        assert_eq!(handshake_error(Error::Http(response)), expected);
    }
}
#[tokio::test]
async fn wrong_final_ack_cannot_return_success() {
    let (url, task) = server(vec![
        json!({"type":"transcript.completed","item_id":"a","transcript":"kept"}),
        json!({"type":"input_audio_buffer.commit_empty","client_event_id":"wrong"}),
    ])
    .await;
    let session = NariSession::connect_to(&url, "test", Arc::new(AtomicBool::new(false)))
        .await
        .unwrap();
    let (tx, rx) = nari_pcm_channel();
    drop(tx);
    assert_eq!(session.run(rx, |_| {}).await, Err(VoiceError::Network));
    task.await.unwrap();
}
#[test]
fn full_partial_revisions_can_replace_non_prefix_text() {
    let mut s = TranscriptState::default();
    s.apply(
        &json!({"type":"transcript.partial","item_id":"a","transcript":"I scream"}),
        false,
    )
    .unwrap();
    s.apply(
        &json!({"type":"transcript.partial","item_id":"a","transcript":"ice cream"}),
        false,
    )
    .unwrap();
    assert_eq!(s.text(), "ice cream");
}
