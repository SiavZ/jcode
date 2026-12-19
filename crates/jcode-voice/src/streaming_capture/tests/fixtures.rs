// Purpose: Construct synthetic callbacks, parked workers and local configure acknowledgements.
// Invariants: Keep fake capture lifetime and readiness under test control.
// Outbound module/file tree:
// crates/jcode-voice/src/streaming_capture/tests/fixtures.rs
// ├── crates/jcode-voice/src/nari.rs
// ├── crates/jcode-voice/src/pcm.rs
// ├── crates/jcode-voice/src/resample.rs
// ├── crates/jcode-voice/src/streaming_capture.rs
// ├── external: futures [test]
// ├── external: serde_json [test]
// ├── external: tokio [test]
// └── external: tokio-tungstenite [test]
use super::*;
#[cfg(feature = "voice-capture")]
pub(super) fn level_chunker() -> Chunker {
    let (tx, _rx) = nari_pcm_channel();
    Chunker {
        level: Arc::new(AtomicU32::new(0)),
        resampler: Resampler::new(48000).unwrap(),
        chunk: Vec::new(),
        tx,
        failed: false,
        samples: 0,
        first_callback: false,
        first_voice: false,
    }
}
#[cfg(feature = "voice-capture")]
pub(super) fn level(c: &Chunker) -> f32 {
    f32::from_bits(c.level.load(Ordering::Relaxed))
}
pub(super) fn fake_capture(
    cancel: Arc<AtomicBool>,
    released: Arc<AtomicBool>,
) -> (PcmRecording, tokio::sync::mpsc::Receiver<Vec<i16>>) {
    let (tx, rx) = nari_pcm_channel();
    let stop = Arc::new(AtomicBool::new(false));
    let s = stop.clone();
    let c = cancel.clone();
    let worker = thread::spawn(move || {
        while !s.load(Ordering::SeqCst) && !c.load(Ordering::SeqCst) {
            thread::sleep(Duration::from_millis(1));
        }
        drop(tx);
        released.store(true, Ordering::SeqCst);
        Ok(())
    });
    (
        PcmRecording {
            level: Arc::new(AtomicU32::new(0)),
            stop,
            cancel,
            worker: Some(worker),
        },
        rx,
    )
}
pub(super) fn parked_capture() -> PcmRecording {
    // A long park stands in for the capture loop. stop() must wake it
    // rather than waiting out the timeout.
    let stop = Arc::new(AtomicBool::new(false));
    let s = stop.clone();
    let worker = thread::spawn(move || {
        while !s.load(Ordering::SeqCst) {
            thread::park_timeout(Duration::from_secs(5));
        }
        Ok(())
    });
    PcmRecording {
        level: Arc::new(AtomicU32::new(0)),
        stop,
        cancel: Arc::new(AtomicBool::new(false)),
        worker: Some(worker),
    }
}
pub(super) fn event_recording() -> (Arc<Mutex<Events>>, NariRecording) {
    let events = Arc::new(Mutex::new(Events::default()));
    let recording = NariRecording {
        cancel: Arc::new(AtomicBool::new(false)),
        stop: Arc::new(AtomicBool::new(false)),
        level: Arc::new(std::sync::OnceLock::new()),
        events: events.clone(),
        worker: thread::spawn(|| {}),
        mic_stop: Arc::new(Mutex::new(None)),
    };
    (events, recording)
}
pub(super) async fn accept_configure(
    listener: tokio::net::TcpListener,
) -> tokio_tungstenite::WebSocketStream<tokio::net::TcpStream> {
    use futures::StreamExt;
    let (tcp, _) = listener.accept().await.unwrap();
    let mut ws = tokio_tungstenite::accept_async(tcp).await.unwrap();
    ws.next().await.unwrap().unwrap();
    ws
}
pub(super) async fn configure(ws: &mut tokio_tungstenite::WebSocketStream<tokio::net::TcpStream>) {
    use futures::SinkExt;
    use tokio_tungstenite::tungstenite::Message;
    ws.send(Message::Text(
        serde_json::json!({"type":"session.configured"}).to_string(),
    ))
    .await
    .unwrap();
}
