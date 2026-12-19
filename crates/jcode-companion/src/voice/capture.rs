// Purpose: Manage recording, visible feedback, final transcription and delivery to the targeted session.
// Invariants: Require a visible indicator before capture, recheck session permission before sending and retain terminal activity transitions.
// Outbound module/file tree:
// crates/jcode-companion/src/voice/capture.rs
// ├── crates/jcode-base/src/config.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/protocol.rs
// ├── crates/jcode-companion/src/jarvis_target.rs
// ├── crates/jcode-env/src/lib.rs
// ├── crates/jcode-voice/src/dictation.rs
// ├── crates/jcode-voice/src/global/session.rs
// ├── crates/jcode-voice/src/lib.rs
// ├── external: anyhow [runtime]
// ├── external: async-io [runtime]
// ├── external: notify-send [runtime]
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-companion/src/voice/capture.rs
// └── crates/jcode-companion/src/voice.rs
use jcode_base::protocol::VoiceActivity;
use jcode_voice::{NariEvent, NariRecording, VoiceError};
use std::process::Stdio;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::sync::mpsc;
use std::time::{Duration, Instant};

const SEND_TIMEOUT: Duration = Duration::from_secs(5);
/// Waveform update cadence to the focused TUI, matching its own meter tick.
const WAVEFORM_TICK: Duration = Duration::from_millis(50);
/// Enough samples to fill the TUI composer's Braille waveform row (2 samples
/// per cell, up to 48 cells).
const WAVEFORM_HISTORY: usize = 96;
const ACTIVITY_TIMEOUT: Duration = Duration::from_millis(500);
/// How long a freshly opened Jarvis has to register before its pending words
/// are dropped, and before another Fn hold may open a second one.
pub(super) const JARVIS_STARTUP: Duration = Duration::from_secs(30);
/// How often a pending capture looks for the Jarvis it opened.
const JARVIS_POLL: Duration = Duration::from_millis(400);

/// Which visible indicators companion push-to-talk uses.
#[derive(Clone, Copy, Debug)]
pub struct VoiceIndicators {
    /// Desktop notifications (`notify-send`).
    pub notifications: bool,
    /// Live waveform in the focused Jcode CLI's status line.
    pub waveform: bool,
    /// Bare Fn hold talks to the always-on Jarvis session.
    pub jarvis_fn_key: bool,
    /// evdev code of that key.
    pub jarvis_key: usize,
    /// Fn opens an always-on Jarvis when none is running.
    pub jarvis_fn_launch: bool,
}

/// Which key started a capture. Each key's edges only end its own capture.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Source {
    /// Copilot key, to the focused Jcode CLI.
    Copilot,
    /// Fn key, to the always-on Jarvis session.
    JarvisFn,
}

pub(super) struct Capture {
    pub(super) source: Source,
    /// Target session. `None` while the Jarvis this capture opened starts.
    session: Option<String>,
    /// Show the waveform once a pending session appears.
    waveform: bool,
    next_target_poll: Instant,
    pub(super) cancel: Arc<AtomicBool>,
    recording: NariRecording,
    pub(super) indicator: Indicator,
    pub(super) activity: Option<ActivityReporter>,
    started: Instant,
    levels: std::collections::VecDeque<f32>,
    live: String,
    next_tick: Instant,
    pending_final: Option<Result<String, VoiceError>>,
    _suppress: Option<std::fs::File>,
}

pub(super) fn start(
    source: Source,
    session: Option<String>,
    indicators: VoiceIndicators,
) -> Option<Capture> {
    if !block_on(jcode_voice::global::session::permitted()) {
        eprintln!("jcode companion: voice denied by session check");
        return None;
    }
    let Some(key) = jcode_voice::nari_api_key() else {
        Indicator::new(true).show("Voice not configured (NARI_API_KEY)");
        return None;
    };
    // Prove a visible indicator exists before opening the microphone: the
    // focused TUI's waveform, or a desktop notification. A Jarvis that is
    // still starting has no waveform yet, so it needs the notification.
    let activity = session
        .clone()
        .filter(|_| indicators.waveform)
        .map(ActivityReporter::new);
    let waveform_shown = activity.as_ref().is_some_and(|reporter| {
        reporter.report_now(VoiceActivity::Recording {
            elapsed_ms: 0,
            levels: Vec::new(),
            live: String::new(),
        })
    });
    let indicator = Indicator::new(indicators.notifications);
    let notified = indicators.notifications
        && indicator.show(match (source, session.is_some()) {
            (Source::Copilot, _) => "Listening for Jcode…",
            (Source::JarvisFn, true) => "Listening for Jarvis…",
            (Source::JarvisFn, false) => "Opening Jarvis, listening…",
        });
    if !waveform_shown && !notified {
        eprintln!("jcode companion: no visible voice indicator, not recording");
        return None;
    }
    let cancel = Arc::new(AtomicBool::new(false));
    let suppress = crate::jarvis_target::acquire_dictation_suppress();
    let recorder = jcode_base::config::config().dictation.recorder.clone();
    match NariRecording::start_auto(cancel.clone(), &key, &recorder) {
        Ok(recording) => Some(Capture {
            source,
            session,
            waveform: indicators.waveform,
            next_target_poll: Instant::now() + JARVIS_POLL,
            cancel,
            recording,
            indicator,
            activity,
            started: Instant::now(),
            levels: std::collections::VecDeque::with_capacity(WAVEFORM_HISTORY),
            live: String::new(),
            next_tick: Instant::now(),
            pending_final: None,
            _suppress: suppress,
        }),
        Err(error) => {
            indicator.show(&failure_label(&error));
            if let Some(reporter) = &activity {
                reporter.report(VoiceActivity::Idle);
            }
            None
        }
    }
}

/// Key-up: stop the microphone, wait for the final text, deliver it.
pub(super) fn finish(mut capture: Capture) {
    capture.indicator.show("Transcribing…");
    capture.recording.stop();
    if let Some(reporter) = &capture.activity {
        reporter.report(VoiceActivity::Transcribing {
            live: capture.live.clone(),
        });
    }
    if let Err(error) = std::thread::Builder::new()
        .name("jcode-companion-voice-send".into())
        .spawn(move || {
            let result = wait_final(&mut capture);
            let label = match result {
                Ok(text) if text.trim().is_empty() => "No speech detected".to_string(),
                Ok(text) => match capture.session.clone().or_else(|| {
                    capture.indicator.show("Waiting for Jarvis to start…");
                    wait_for_jarvis(capture.started + JARVIS_STARTUP)
                }) {
                    None => "Jarvis didn't start in time".to_string(),
                    Some(_) if !block_on(jcode_voice::global::session::permitted()) => {
                        "Voice denied (session locked)".to_string()
                    }
                    Some(session) => {
                        match jcode_voice::dictation::send_transcript_blocking(
                            text.trim(),
                            jcode_base::protocol::TranscriptMode::Send,
                            Some(session),
                            SEND_TIMEOUT,
                        ) {
                            Ok(()) => match capture.source {
                                Source::Copilot => "Sent to Jcode".to_string(),
                                Source::JarvisFn => "Sent to Jarvis".to_string(),
                            },
                            Err(error) => {
                                eprintln!("jcode companion: voice delivery failed: {error:#}");
                                "Couldn't reach Jcode".to_string()
                            }
                        }
                    }
                },
                Err(error) => failure_label(&error),
            };
            capture.indicator.show(&label);
            if let Some(reporter) = &capture.activity {
                reporter.report(VoiceActivity::Idle);
            }
        })
    {
        eprintln!("jcode companion: cannot start voice delivery worker: {error}");
    }
}

impl Capture {
    /// Once the Jarvis this capture opened registers, target it and show the
    /// waveform there (which also hands its microphone to push-to-talk).
    fn attach_pending_jarvis(&mut self) {
        if self.session.is_some() || Instant::now() < self.next_target_poll {
            return;
        }
        self.next_target_poll = Instant::now() + JARVIS_POLL;
        let Some(target) = crate::jarvis_target::live_jarvis() else {
            return;
        };
        self.indicator.show("Listening for Jarvis…");
        if self.waveform {
            self.activity = Some(ActivityReporter::new(target.session.clone()));
        }
        self.session = Some(target.session);
    }

    /// Sample the microphone level and push the waveform to the focused TUI.
    pub(super) fn tick_waveform(&mut self) {
        self.attach_pending_jarvis();
        let Some(reporter) = &self.activity else {
            return;
        };
        let now = Instant::now();
        if now < self.next_tick {
            return;
        }
        self.next_tick = now + WAVEFORM_TICK;
        if self.levels.len() == WAVEFORM_HISTORY {
            self.levels.pop_front();
        }
        self.levels.push_back(self.recording.audio_level());
        // Live text: keep Finished for `wait_final`, which drains after stop.
        while let Some(event) = self.recording.try_event() {
            match event {
                NariEvent::Transcript(text) => self.live = text,
                NariEvent::Started => {}
                NariEvent::Finished(result) => {
                    self.pending_final = Some(result);
                    break;
                }
            }
        }
        reporter.report(VoiceActivity::Recording {
            elapsed_ms: self.started.elapsed().as_millis() as u64,
            levels: self.levels.iter().copied().collect(),
            live: self.live.clone(),
        });
    }
}

/// Sends activity updates off the key-polling thread, coalescing to the
/// latest state so a slow server never delays key handling.
pub(super) struct ActivityReporter {
    session: String,
    tx: mpsc::Sender<VoiceActivity>,
}

impl ActivityReporter {
    fn new(session: String) -> Self {
        let (tx, rx) = mpsc::channel::<VoiceActivity>();
        let target = session.clone();
        if let Err(error) = std::thread::Builder::new()
            .name("jcode-companion-voice-activity".into())
            .spawn(move || {
                while let Ok(mut activity) = rx.recv() {
                    while let Ok(newer) = rx.try_recv() {
                        // Never coalesce away a terminal state change.
                        if matches!(newer, VoiceActivity::Recording { .. })
                            && !matches!(activity, VoiceActivity::Recording { .. })
                            && let Err(error) = send_activity(&target, activity)
                        {
                            jcode_base::logging::debug(&format!(
                                "Cannot send companion voice activity: {error}"
                            ));
                        }
                        activity = newer;
                    }
                    if let Err(error) = send_activity(&target, activity) {
                        jcode_base::logging::debug(&format!(
                            "Cannot send companion voice activity: {error}"
                        ));
                    }
                }
            })
        {
            jcode_base::logging::warn(&format!(
                "Cannot start companion voice activity worker: {error}"
            ));
        }
        Self { session, tx }
    }

    pub(super) fn report(&self, activity: VoiceActivity) {
        if let Err(error) = self.tx.send(activity) {
            jcode_base::logging::debug(&format!(
                "Companion voice activity worker disconnected: {error}"
            ));
        }
    }

    /// Synchronous send. Returns whether the server accepted it.
    fn report_now(&self, activity: VoiceActivity) -> bool {
        send_activity(&self.session, activity).is_ok()
    }
}

fn send_activity(session: &str, activity: VoiceActivity) -> anyhow::Result<()> {
    jcode_voice::dictation::send_voice_activity_blocking(session, activity, ACTIVITY_TIMEOUT)
}

/// Poll until an always-on Jarvis registers or `deadline` passes.
fn wait_for_jarvis(deadline: Instant) -> Option<String> {
    loop {
        if let Some(target) = crate::jarvis_target::live_jarvis() {
            return Some(target.session);
        }
        if Instant::now() >= deadline {
            return None;
        }
        std::thread::sleep(JARVIS_POLL);
    }
}

fn wait_final(capture: &mut Capture) -> Result<String, VoiceError> {
    if let Some(result) = capture.pending_final.take() {
        return result;
    }
    let recording = &capture.recording;
    let deadline = Instant::now() + Duration::from_secs(60);
    loop {
        while let Some(event) = recording.try_event() {
            if let NariEvent::Finished(result) = event {
                return result;
            }
        }
        if recording.is_finished() {
            while let Some(event) = recording.try_event() {
                if let NariEvent::Finished(result) = event {
                    return result;
                }
            }
            return Err(VoiceError::CaptureFailed);
        }
        if Instant::now() >= deadline {
            return Err(VoiceError::Timeout);
        }
        std::thread::sleep(Duration::from_millis(30));
    }
}

pub(super) fn failure_label(error: &VoiceError) -> String {
    match error {
        VoiceError::NariNotConfigured => "Voice not configured".into(),
        VoiceError::Timeout => "Transcription timed out".into(),
        VoiceError::MicrophoneUnavailable => "No microphone recorder found".into(),
        other => format!("Voice failed: {other}"),
    }
}

fn block_on<F: std::future::Future>(future: F) -> F::Output {
    async_io::block_on(future)
}

/// One desktop notification, updated in place (`notify-send -p` / `-r`).
pub(super) struct Indicator {
    enabled: bool,
    id: std::sync::Mutex<Option<String>>,
}

impl Indicator {
    pub(super) fn new(enabled: bool) -> Self {
        Self {
            enabled,
            id: std::sync::Mutex::new(None),
        }
    }

    /// Show or replace the notification. Returns whether it was displayed.
    pub(super) fn show(&self, text: &str) -> bool {
        if !self.enabled {
            return false;
        }
        let mut id = self.id.lock().unwrap_or_else(|p| p.into_inner());
        let mut cmd = jcode_env::command("notify-send");
        cmd.args(["-a", "Jcode", "-p", "-u", "low", "Jcode voice", text]);
        if let Some(previous) = id.as_deref() {
            cmd.args(["-r", previous]);
        }
        let Ok(output) = cmd.stdin(Stdio::null()).stderr(Stdio::null()).output() else {
            return false;
        };
        if !output.status.success() {
            return false;
        }
        let printed = String::from_utf8_lossy(&output.stdout).trim().to_string();
        if !printed.is_empty() {
            *id = Some(printed);
        }
        true
    }
}
