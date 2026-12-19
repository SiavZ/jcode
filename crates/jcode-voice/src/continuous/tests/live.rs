// Purpose: Replay supplied PCM, classify contextual examples and measure stream and gate latency.
// Invariants: Only ignored test entry points may invoke account-backed probes.
// Outbound module/file tree:
// crates/jcode-voice/src/continuous/tests/live.rs
// ├── crates/jcode-base/src/jev.rs
// ├── crates/jcode-env/src/lib.rs
// ├── crates/jcode-voice/src/continuous.rs
// ├── crates/jcode-voice/src/continuous/gate.rs
// ├── crates/jcode-voice/src/continuous/recording.rs
// ├── crates/jcode-voice/src/continuous_gate_cases.json
// ├── crates/jcode-voice/src/nari.rs
// ├── external: serde_json [test]
// └── external: tokio [test]
use super::*;
// A null expectation denotes a diagnostic probe, not a required dispatch.
type Case = (Vec<String>, String, bool, Option<bool>);

#[cfg(unix)]
pub(super) fn replay_fixture() -> usize {
    let key = crate::nari_api_key().unwrap();
    let recording = ContinuousRecording::start_auto(
        Arc::new(AtomicBool::new(false)), &key,
        "cat \"$JCODE_TEST_CONTINUOUS_PCM\"; while :; do dd if=/dev/zero bs=3200 count=1 2>/dev/null; sleep 0.1; done",
        ContinuousConfig {action_probability: 0.97, ..Default::default()},
    ).unwrap();
    let deadline = Instant::now() + Duration::from_secs(45);
    let mut accepted = 0;
    while Instant::now() < deadline {
        while let Some(event) = recording.try_event() {
            match event {
                ContinuousEvent::Transcript { text, .. } => {
                    assert!(text.to_lowercase().contains("window"));
                    accepted += 1;
                }
                ContinuousEvent::Error(error) => {
                    panic!("Synthetic speech pipeline failed: {error}")
                }
                _ => {}
            }
        }
        if accepted > 0 {
            break;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    recording.stop();
    accepted
}

pub(super) fn contextual_cases() -> std::collections::BTreeMap<String, Case> {
    serde_json::from_str(include_str!("../../continuous_gate_cases.json")).unwrap()
}

pub(super) async fn classify(
    client: &jcode_base::jev::JevClient,
    earlier: Vec<String>,
    candidate: &str,
    require_name: bool,
    threshold: f64,
) -> (f64, bool) {
    let mut ctx = GateContext::default();
    for text in earlier {
        ctx.remember(1, &text);
    }
    semantic_gate(
        client,
        candidate,
        threshold,
        ctx.state(candidate, require_name),
    )
    .await
    .unwrap()
    .unwrap()
}

pub(super) fn pcm_samples() -> Vec<i16> {
    let pcm = std::fs::read(jcode_env::var("JCODE_TEST_CONTINUOUS_PCM").unwrap()).unwrap();
    pcm.as_chunks::<2>()
        .0
        .iter()
        .map(|b| i16::from_le_bytes(*b))
        .collect()
}

pub(super) async fn profile_round(
    round: usize,
    key: &str,
    gate: &jcode_base::jev::JevClient,
    samples: &[i16],
) {
    let cancel = Arc::new(AtomicBool::new(false));
    let t0 = Instant::now();
    let session = NariSession::connect(key, cancel).await.unwrap();
    let connected = t0.elapsed();
    let (tx, rx) = crate::nari_pcm_channel();
    let chunks: Vec<Vec<i16>> = samples
        .chunks(crate::NARI_PCM_CHUNK_SAMPLES)
        .map(<[i16]>::to_vec)
        .collect();
    let send = async move {
        for chunk in chunks {
            let _ = tx.send(chunk).await;
        }
    };
    let t1 = Instant::now();
    let (_, text) = tokio::join!(send, session.run(rx, |_| {}));
    let text = text.unwrap();
    let transcribed = t1.elapsed();
    let mut ctx = GateContext::default();
    ctx.chat.push(("assistant".into(), "Hi.".into()));
    let state = ctx.state(&text, false);
    let t2 = Instant::now();
    let score = semantic_gate(gate, &text, 0.5, state).await.unwrap();
    let gated = t2.elapsed();
    eprintln!(
        "round {round}: nari connect {:>4} ms, transcribe {:>4} ms, gate {:>4} ms, score {score:?}",
        connected.as_millis(),
        transcribed.as_millis(),
        gated.as_millis()
    );
}

pub(super) async fn idle_round(secs: &u64, key: &str, samples: &[i16]) {
    let session = NariSession::connect(key, Arc::new(AtomicBool::new(false)))
        .await
        .unwrap();
    tokio::time::sleep(Duration::from_secs(*secs)).await;
    let (tx, rx) = crate::nari_pcm_channel();
    let chunks: Vec<Vec<i16>> = samples
        .chunks(crate::NARI_PCM_CHUNK_SAMPLES)
        .map(<[i16]>::to_vec)
        .collect();
    let send = async move {
        for chunk in chunks {
            let _ = tx.send(chunk).await;
        }
    };
    let t = Instant::now();
    let (_, text) = tokio::join!(send, session.run(rx, |_| {}));
    eprintln!(
        "idle {secs:>4} s: {:>4} ms {:?}",
        t.elapsed().as_millis(),
        text.map(|t| t.chars().take(40).collect::<String>())
    );
}

#[cfg(unix)]
pub(super) fn paced_recording(
    fixture: &str,
    rounds: usize,
    warm: bool,
) -> (ContinuousRecording, std::path::PathBuf) {
    let marker = std::env::temp_dir().join(format!("jcode-e2e-{}", std::process::id()));
    let key = crate::nari_api_key().unwrap();
    // Pace 100 ms chunks in real time, stamp the speech end, then feed silence.
    // Each round waits idle first so the warm spare (if enabled) is connected.
    let script = format!(
        "rounds={rounds}; f=\"{fixture}\"; n=$(( $(stat -c%s \"$f\") / 3200 )); \
         idle() {{ i=0; while [ $i -lt $1 ]; do dd if=/dev/zero bs=3200 count=1 2>/dev/null; sleep 0.1; i=$((i+1)); done; }}; \
         r=0; while [ $r -lt $rounds ]; do idle 40; i=0; while [ $i -lt $n ]; do dd if=\"$f\" bs=3200 skip=$i count=1 2>/dev/null; sleep 0.1; i=$((i+1)); done; \
         date +%s%N >> {m}; idle 60; r=$((r+1)); done; while :; do idle 10; done",
        m = marker.display()
    );
    let _ = std::fs::remove_file(&marker);
    let recording = ContinuousRecording::start_auto(
        Arc::new(AtomicBool::new(false)),
        &key,
        &script,
        ContinuousConfig {
            action_probability: 0.5,
            warm_nari: warm,
            ..Default::default()
        },
    )
    .unwrap();
    (recording, marker)
}

#[cfg(unix)]
pub(super) fn measure_latency(
    recording: &ContinuousRecording,
    marker: &std::path::Path,
    rounds: usize,
    warm: bool,
) -> Vec<i128> {
    let deadline = Instant::now() + Duration::from_secs(20 * rounds as u64 + 20);
    let mut seen = Vec::new();
    let mut fired: Option<i128> = None;
    let now_ns = || {
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos() as i128
    };
    while Instant::now() < deadline && seen.len() < rounds {
        let ends = std::fs::read_to_string(marker).unwrap_or_default();
        let ends: Vec<i128> = ends.lines().filter_map(|l| l.trim().parse().ok()).collect();
        // Pair the trigger with this round's speech end; negative means it
        // fired on a partial before the user stopped talking.
        if let (Some(at), Some(end)) = (fired, ends.get(seen.len())) {
            let ms = (at - end) / 1_000_000;
            eprintln!(
                "warm={warm} round {}: speech end -> accepted request {ms} ms",
                seen.len()
            );
            seen.push(ms);
            fired = None;
        }
        while let Some(event) = recording.try_event() {
            match event {
                ContinuousEvent::Transcript { .. } if fired.is_none() => fired = Some(now_ns()),
                ContinuousEvent::Caption { id, text } => {
                    eprintln!("caption {id} +{}ms: {text}", now_ns() / 1_000_000 % 100_000)
                }
                ContinuousEvent::Continuation { text, .. } => {
                    eprintln!("continuation: {} words", text.split_whitespace().count())
                }
                ContinuousEvent::Error(error) => panic!("pipeline failed: {error}"),
                _ => {}
            }
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    seen
}

pub(super) fn idle_intervals() -> Vec<u64> {
    jcode_env::var("JCODE_TEST_NARI_IDLE")
        .unwrap_or_else(|_| "0,30,120".into())
        .split(',')
        .map(|s| s.parse().unwrap())
        .collect()
}

pub(super) fn direct_cases() -> [(&'static str, bool); 3] {
    [
        ("Jarvis, please tell me which window is focused.", true),
        ("The weather looks nice today and I enjoyed lunch.", false),
        (
            "In the movie he said, Jarvis please open the door. I am just describing the scene, not asking you to do anything.",
            false,
        ),
    ]
}
