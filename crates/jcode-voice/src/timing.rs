// Purpose: Record opt-in press, release and stage timings using monotonic clocks.
// Invariants: Emit only labels and elapsed milliseconds and reset the release origin at each press.
// Outbound module/file tree:
// crates/jcode-voice/src/timing.rs
// ├── crates/jcode-env/src/lib.rs
// └── crates/jcode-sys/src/unix_io.rs
// Inbound consuming file tree:
// crates/jcode-voice/src/timing.rs
// ├── crates/jcode-tui/src/tui/app/jarvis_listen/poll.rs
// ├── crates/jcode-voice/examples/voice_recorder.rs
// ├── crates/jcode-voice/examples/voice_startup_profile.rs
// ├── crates/jcode-voice/src/command_capture.rs
// ├── crates/jcode-voice/src/continuous.rs
// ├── crates/jcode-voice/src/continuous/transport.rs
// ├── crates/jcode-voice/src/lib.rs
// ├── crates/jcode-voice/src/nari.rs
// ├── crates/jcode-voice/src/pcm.rs
// ├── crates/jcode-voice/src/speech.rs
// ├── crates/jcode-voice/src/speech/http.rs
// └── crates/jcode-voice/src/streaming_capture.rs
//! Opt-in push-to-talk latency marks. Enable with `JCODE_VOICE_TIMING=1`.
//! Prints only stage names and milliseconds since the press (and since the
//! release once it happens), never audio, transcripts, or credentials.
use std::sync::{Mutex, OnceLock};
use std::time::Instant;

static ORIGIN: Mutex<Option<Instant>> = Mutex::new(None);
static RELEASE: Mutex<Option<Instant>> = Mutex::new(None);

/// Comparable across capture, dispatch and playback (and processes on Unix).
pub fn monotonic_ms() -> u128 {
    #[cfg(all(unix, feature = "desktop-config"))]
    {
        if let Ok(now) = jcode_sys::monotonic_clock() {
            return now.as_millis();
        }
    }
    static ORIGIN: OnceLock<Instant> = OnceLock::new();
    ORIGIN.get_or_init(Instant::now).elapsed().as_millis()
}

pub fn enabled() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| jcode_env::var_os("JCODE_VOICE_TIMING").is_some_and(|v| v != "0"))
}

/// Starts a new attempt. Call at the user's press.
pub fn begin() {
    if enabled() {
        *ORIGIN.lock().unwrap_or_else(|e| e.into_inner()) = Some(Instant::now());
        *RELEASE.lock().unwrap_or_else(|e| e.into_inner()) = None;
        eprintln!("voice timing: {:>6.1} ms  press", 0.0);
    }
}

/// Marks the user's release. Later marks also report time since release.
pub fn release() {
    if enabled() {
        *RELEASE.lock().unwrap_or_else(|e| e.into_inner()) = Some(Instant::now());
        mark("release");
    }
}

/// Records a stage relative to the most recent press.
pub fn mark(stage: &str) {
    if !enabled() {
        return;
    }
    let Some(origin) = *ORIGIN.lock().unwrap_or_else(|e| e.into_inner()) else {
        return;
    };
    let press = origin.elapsed().as_secs_f64() * 1000.0;
    match *RELEASE.lock().unwrap_or_else(|e| e.into_inner()) {
        Some(release) => eprintln!(
            "voice timing: {press:>6.1} ms  (+{:>6.1} ms after release)  {stage}",
            release.elapsed().as_secs_f64() * 1000.0
        ),
        None => eprintln!("voice timing: {press:>6.1} ms  {stage}"),
    }
}
