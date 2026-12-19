// Purpose: Check PCM assembly, levels, fallback and worker teardown using synthetic recorder input.
// Invariants: Cover split samples and duration boundaries without opening an input device.
// Outbound module/file tree:
// crates/jcode-voice/src/command_capture/tests.rs
// ├── crates/jcode-voice/src/command_capture.rs
// ├── crates/jcode-voice/src/lib.rs
// ├── crates/jcode-voice/src/pcm.rs
// └── external: tokio [test]
use super::*;

fn level_of(level: &AtomicU32) -> f32 {
    f32::from_bits(level.load(Ordering::Relaxed))
}

#[test]
fn assembler_joins_split_samples_and_bounds_chunks() {
    let level = AtomicU32::new(0);
    let mut pcm = PcmAssembler::default();
    let sample = 16384i16.to_le_bytes();
    // A sample split across two reads must not be dropped or misaligned.
    assert!(pcm.push(&[sample[0]], &level).is_empty());
    let mut bytes = vec![sample[1]];
    for _ in 0..CHUNK_SAMPLES {
        bytes.extend_from_slice(&sample);
    }
    let chunks = pcm.push(&bytes, &level);
    assert_eq!(chunks.len(), 1);
    assert_eq!(chunks[0].len(), CHUNK_SAMPLES);
    assert!(chunks[0].iter().all(|s| *s == 16384));
    assert_eq!(pcm.finish(), Some(vec![16384]));
    assert_eq!(level_of(&level), 0.5);
}

#[test]
fn assembler_stops_at_duration_cap() {
    let level = AtomicU32::new(0);
    let mut pcm = PcmAssembler {
        samples: MAX_SAMPLES - 2,
        ..Default::default()
    };
    pcm.push(&[1, 0, 2, 0, 3, 0, 4, 0], &level);
    assert_eq!(pcm.samples, MAX_SAMPLES);
    assert_eq!(pcm.finish(), Some(vec![1, 2]));
}

#[test]
fn custom_recorder_is_the_only_candidate() {
    let recorders = detect_recorders("  my-mic --raw  ");
    assert_eq!(recorders.len(), 1);
    assert_eq!(recorders[0].program, SHELL);
    assert_eq!(recorders[0].args.last().unwrap(), "my-mic --raw");
    assert_eq!(recorders[0].label(), "custom recorder");
}

#[test]
fn known_recorders_request_raw_mono_16k_s16le() {
    for recorder in known_recorders() {
        let args = recorder.args.join(" ");
        assert!(args.contains("16000"), "{}: {args}", recorder.program);
        assert!(
            args.contains("s16") || args.contains("S16_LE") || args.contains("signed-integer"),
            "{}: {args}",
            recorder.program
        );
    }
}

#[cfg(unix)]
fn shell(script: &str) -> RecorderCommand {
    RecorderCommand::new("sh", &["-c", script])
}

#[cfg(unix)]
fn drain(rx: &mut tokio::sync::mpsc::Receiver<Vec<i16>>) -> Vec<i16> {
    let mut all = Vec::new();
    while let Ok(chunk) = rx.try_recv() {
        all.extend(chunk);
    }
    all
}

#[cfg(unix)]
#[test]
fn recorder_streams_until_stop_then_is_terminated() {
    // Endless 0x01 0x00 bytes = sample value 1.
    let (recording, mut rx) = start_pcm(
        Arc::new(AtomicBool::new(false)),
        vec![shell("while :; do printf '\\001\\000\\001\\000'; done")],
    )
    .expect("recorder starts");
    // The real service drains PCM continuously. This unpaced fixture can
    // fill the bounded channel in 100ms unless the test does the same.
    let consumer = thread::spawn(move || {
        let mut samples = Vec::new();
        while let Some(chunk) = rx.blocking_recv() {
            samples.extend(chunk);
        }
        samples
    });
    thread::sleep(Duration::from_millis(100));
    let started = Instant::now();
    recording.finish().expect("clean stop");
    assert!(started.elapsed() < Duration::from_secs(2));
    let samples = consumer.join().expect("audio consumer completes");
    assert!(!samples.is_empty());
    assert!(samples.iter().all(|s| *s == 1));
    // The consumer only completes after EOF, proving stop closed the stream.
}

#[cfg(unix)]
#[test]
fn falls_through_broken_recorders_to_a_working_one() {
    let (recording, mut rx) = start_pcm(
        Arc::new(AtomicBool::new(false)),
        vec![
            RecorderCommand::new("jcode-definitely-missing-recorder", &[]),
            shell("exit 3"),
            shell("printf '\\002\\000\\002\\000'; sleep 5"),
        ],
    )
    .expect("third recorder works");
    thread::sleep(Duration::from_millis(50));
    recording.finish().unwrap();
    assert_eq!(drain(&mut rx), vec![2, 2]);
}

#[cfg(unix)]
#[test]
fn no_working_recorder_reports_microphone_unavailable() {
    let result = start_pcm(Arc::new(AtomicBool::new(false)), vec![shell("exit 1")]);
    assert!(matches!(result, Err(VoiceError::MicrophoneUnavailable)));
}

#[cfg(unix)]
#[test]
fn recorder_exiting_after_audio_ends_the_stream_cleanly() {
    let (recording, mut rx) = start_pcm(
        Arc::new(AtomicBool::new(false)),
        vec![shell("printf '\\003\\000'")],
    )
    .unwrap();
    let deadline = Instant::now() + Duration::from_secs(2);
    while !recording.is_finished() && Instant::now() < deadline {
        thread::sleep(Duration::from_millis(5));
    }
    assert!(recording.is_finished());
    recording.finish().unwrap();
    assert_eq!(drain(&mut rx), vec![3]);
}
