// Purpose: Simulate silence, rejected sessions, network outages and resumed speech for continuous tests.
// Invariants: Use controlled samples, loopback handshakes and bounded waits and check cancellation before capture.
// Outbound module/file tree:
// crates/jcode-voice/src/continuous/tests/capture.rs
// ├── crates/jcode-voice/src/continuous.rs
// ├── crates/jcode-voice/src/continuous/recording.rs
// ├── crates/jcode-voice/src/continuous/segment.rs
// ├── crates/jcode-voice/src/continuous/transport.rs
// ├── crates/jcode-voice/src/lib.rs
// ├── crates/jcode-voice/src/nari.rs
// ├── external: base64 [test]
// ├── external: futures [test]
// ├── external: serde_json [test]
// ├── external: tokio [test]
// └── external: tokio-tungstenite [test]
use super::*;
pub(super) const OFFLINE_ATTEMPTS: usize = 8;

pub(super) async fn rejected_stream(error: VoiceError) -> (VoiceError, Result<String, VoiceError>) {
    let expected = error.clone();
    let failed = tokio::spawn(async move { Err(error) });
    let (_, rx) = tokio::sync::mpsc::unbounded_channel();
    let (partial, _) = tokio::sync::watch::channel(String::new());
    // Empty key makes an unintended fallback fail differently, without network I/O.
    let result = stream_job(
        Some(failed),
        String::new(),
        rx,
        Arc::new(AtomicBool::new(false)),
        |text| {
            partial.send_replace(text);
        },
    )
    .await;
    (expected, result)
}

#[cfg(unix)]
pub(super) fn silent_recorder() -> ContinuousRecording {
    // This synthetic recorder emits silence, not microphone audio. An invalid
    // provider key would fail if the engine accidentally uploaded silence.
    ContinuousRecording::start_auto(
        Arc::new(AtomicBool::new(false)),
        "synthetic-invalid-key",
        "while :; do dd if=/dev/zero bs=3200 count=1 2>/dev/null; sleep 0.1; done",
        ContinuousConfig {
            bypass_external_guards: true,
            ..Default::default()
        },
    )
    .unwrap()
}

#[cfg(unix)]
pub(super) fn wait_for_heartbeat(recording: &ContinuousRecording) {
    let deadline = Instant::now() + Duration::from_secs(5);
    let (mut listening, mut heartbeat) = (false, false);
    while !(listening && heartbeat) && Instant::now() < deadline {
        while let Some(event) = recording.try_event() {
            match event {
                ContinuousEvent::State(VoiceState::Listening) => listening = true,
                ContinuousEvent::Level(value) => {
                    assert_eq!(value, 0.0);
                    heartbeat = true;
                }
                ContinuousEvent::Error(error) => panic!("unexpected capture error: {error}"),
                ContinuousEvent::Transcript { .. } => panic!("silence was transcribed"),
                _ => {}
            }
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(
        listening && heartbeat,
        "capture must report real readiness and telemetry"
    );
}

#[cfg(unix)]
pub(super) fn wait_for_suppression(recording: &ContinuousRecording) {
    let deadline = Instant::now() + Duration::from_secs(2);
    let mut saw_suppressed = false;
    while !saw_suppressed && Instant::now() < deadline {
        while let Some(event) = recording.try_event() {
            if matches!(event, ContinuousEvent::State(VoiceState::Suppressed)) {
                saw_suppressed = true;
            }
            assert!(!matches!(
                event,
                ContinuousEvent::Error(_) | ContinuousEvent::Transcript { .. }
            ));
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(saw_suppressed);
}

#[cfg(unix)]
pub(super) fn wait_for_pause(recording: &ContinuousRecording) {
    let deadline = Instant::now() + Duration::from_secs(2);
    while recording.is_capturing() && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(!recording.is_capturing(), "pause must close recorder");
}

#[cfg(unix)]
pub(super) fn wait_for_resume(recording: &ContinuousRecording) {
    let deadline = Instant::now() + Duration::from_secs(2);
    while !recording.is_capturing() && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(recording.is_capturing(), "resume must reopen recorder");
}

#[cfg(unix)]
pub(super) fn stop_and_drain(recording: &ContinuousRecording) -> bool {
    let stopped_at = Instant::now();
    recording.stop();
    while !recording.is_finished() && stopped_at.elapsed() < Duration::from_secs(2) {
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(
        recording.is_finished(),
        "stop must tear down recorder promptly"
    );
    assert_eq!(recording.audio_level(), 0.0);
    let mut stopped = false;
    while let Some(event) = recording.try_event() {
        assert!(!matches!(
            event,
            ContinuousEvent::Error(_) | ContinuousEvent::Transcript { .. }
        ));
        stopped |= matches!(event, ContinuousEvent::Stopped);
    }
    stopped
}

pub(super) async fn outage_server() -> (String, tokio::task::JoinHandle<()>) {
    use futures::{SinkExt, StreamExt};
    use serde_json::{Value, json};
    use tokio_tungstenite::tungstenite::Message;

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("ws://{}/voice/realtime", listener.local_addr().unwrap());
    let server = tokio::spawn(async move {
        // Drop each TCP connection before the upgrade while the provider is offline.
        for _ in 0..OFFLINE_ATTEMPTS {
            drop(listener.accept().await.unwrap().0);
        }
        let mut ws = tokio_tungstenite::accept_async(listener.accept().await.unwrap().0)
            .await
            .unwrap();
        let mut samples = 0;
        while let Some(msg) = ws.next().await {
            let v: Value = serde_json::from_str(msg.unwrap().to_text().unwrap()).unwrap();
            let response = match v["type"].as_str().unwrap() {
                "session.configure" => json!({"type":"session.configured"}),
                "input_audio_buffer.append" => {
                    use base64::Engine;
                    samples += base64::engine::general_purpose::STANDARD
                        .decode(v["audio"].as_str().unwrap())
                        .unwrap()
                        .len()
                        / 2;
                    continue;
                }
                "input_audio_buffer.commit" => {
                    assert_eq!(samples, (400 + 1000 + 200 + 1300) * 16);
                    ws.send(Message::Text(json!({"type":"input_audio_buffer.committed","item_id":"a","client_event_id":v["event_id"]}).to_string())).await.unwrap();
                    json!({"type":"transcript.completed","item_id":"a","transcript":"both halves"})
                }
                other => panic!("unexpected message {other}"),
            };
            ws.send(Message::Text(response.to_string())).await.unwrap();
            if v["type"] == "input_audio_buffer.commit" {
                return;
            }
        }
        panic!("stream closed before final commit");
    });
    (url, server)
}

pub(super) async fn fail_during_handshake(url: &str, cancel: Arc<AtomicBool>) -> VoiceError {
    let endpoint = url.to_owned();
    let stopped = cancel.clone();
    let warm =
        tokio::spawn(async move { NariSession::connect_to(&endpoint, "test", stopped).await });
    let (tx, rx) = tokio::sync::mpsc::unbounded_channel();
    tx.send(vec![42; 320]).unwrap();
    drop(tx);
    stream_job(Some(warm), String::new(), rx, cancel.clone(), |_| {})
        .await
        .unwrap_err()
}

pub(super) fn resume_stream(
    url: String,
    cancel: Arc<AtomicBool>,
) -> Option<tokio::task::JoinHandle<Result<String, VoiceError>>> {
    let connect_cancel = cancel.clone();
    let mut warm = Some(tokio::spawn(async move {
        NariSession::connect_relay(&url, "test", connect_cancel).await
    }));
    let mut segmenter = Segmenter::default();
    let mut live = None;
    let mut job = None;
    for (value, ms) in [(3000, 400), (0, 1000), (3000, 200), (0, 1300)] {
        for event in segmenter.push_stream(&vec![value; ms * 16]) {
            match event {
                Seg::Start(audio) => {
                    assert!(job.is_none());
                    let (tx, rx) = tokio::sync::mpsc::unbounded_channel();
                    tx.send(audio).unwrap();
                    live = Some(tx);
                    let warm = warm.take().unwrap();
                    let cancel = cancel.clone();
                    job = Some(tokio::spawn(async move {
                        stream_job(Some(warm), String::new(), rx, cancel, |_| {}).await
                    }));
                }
                Seg::Audio(audio) => live.as_ref().unwrap().send(audio).unwrap(),
                Seg::Pause | Seg::Resume => assert!(live.is_some()),
                Seg::End => drop(live.take().unwrap()),
            }
        }
    }
    assert!(live.is_none());
    job
}

pub(super) async fn check_recovery_timers(stopped: &AtomicBool, delay: Duration) {
    for (watch, expected) in [(true, 3), (false, 60)] {
        let start = tokio::time::Instant::now();
        wait_for_recovery(
            stopped,
            delay,
            watch,
            tokio::time::sleep(Duration::from_secs(3)),
        )
        .await
        .unwrap();
        assert_eq!(start.elapsed(), Duration::from_secs(expected));
    }
}

pub(super) fn recent_silence(start: Instant) -> QuietWindow {
    let t = |ms| start + Duration::from_millis(ms);
    let mut quiet = QuietWindow::default();
    for ms in [0, 100, 200] {
        quiet.observe(t(ms), false);
    }
    assert!(!quiet.ready(t(200)));
    quiet.observe(t(250), false);
    assert!(quiet.ready(t(250)));
    assert!(!quiet.ready(t(501)));
    quiet
}

pub(super) fn pause_resume(s: &mut Segmenter) -> Vec<Seg> {
    let mut transitions = Vec::new();
    for (value, ms) in [(3000, 400), (0, 1280), (3000, 200), (0, 1280)] {
        transitions.extend(s.push_stream(&vec![value; ms * 16]));
    }
    transitions.retain(|e| !matches!(e, Seg::Audio(_)));
    transitions
}

pub(super) fn speech_over_noise(s: &mut Segmenter) -> Vec<Vec<i16>> {
    // Steady ambient noise (~0.024 RMS, above the 0.018 base floor).
    let bg = vec![800i16; 16000 * 3];
    let _ = s.push(&bg);
    assert!(!s.active, "steady background noise should settle as idle");
    // User speaks louder (~0.12 RMS) for 500ms, then stops back to ambient noise.
    assert!(s.push(&vec![4000i16; 8000]).is_empty());
    assert!(s.active);
    s.push(&vec![800i16; (PAUSE_MS + COMMIT_GRACE_MS + 200) * 16])
}

pub(super) fn trailing_click(s: &mut Segmenter) -> Vec<Vec<i16>> {
    assert!(s.push(&vec![3000i16; 6400]).is_empty());
    assert!(s.active);
    // 600ms quiet, then a 40ms click (below 60ms resume threshold), then 800ms quiet.
    let mut tail = vec![0i16; 600 * 16];
    tail.extend(vec![3000i16; 40 * 16]);
    tail.extend(vec![0i16; 800 * 16]);
    s.push(&tail)
}

pub(super) fn check_cancelled_start() {
    assert!(matches!(
        ContinuousRecording::start_auto(
            Arc::new(AtomicBool::new(true)),
            "key",
            "",
            ContinuousConfig::default()
        ),
        Err(VoiceError::Cancelled)
    ));
}
