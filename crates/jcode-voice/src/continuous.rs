// Purpose: Define recording state, gate context, quiet intervals and bounded caption and dispatch queues.
// Invariants: Keep chat and background speech distinct, expire manual candidates and protect pending requests from telemetry floods.
// Outbound module/file tree:
// crates/jcode-voice/src/continuous.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-voice/src/continuous/gate.rs
// ├── crates/jcode-voice/src/continuous/gate_eval.rs
// ├── crates/jcode-voice/src/continuous/history.rs
// ├── crates/jcode-voice/src/continuous/recording.rs
// ├── crates/jcode-voice/src/continuous/segment.rs
// ├── crates/jcode-voice/src/continuous/transport.rs
// ├── crates/jcode-voice/src/continuous_capture_loop.rs
// ├── crates/jcode-voice/src/continuous_tests.rs
// ├── crates/jcode-voice/src/global/session.rs
// ├── crates/jcode-voice/src/lib.rs
// ├── crates/jcode-voice/src/timing.rs
// ├── external: futures [runtime]
// ├── external: serde [runtime]
// ├── external: serde_json [runtime]
// └── external: tokio [runtime]
// Inbound consuming file tree:
// crates/jcode-voice/src/continuous.rs
// ├── crates/jcode-tui/src/tui/app/jarvis_listen.rs
// ├── crates/jcode-tui/src/tui/app/jarvis_listen/history_control.rs
// ├── crates/jcode-tui/src/tui/app/jarvis_listen/poll.rs
// ├── crates/jcode-tui/src/tui/app/jarvis_listen/tests.rs
// ├── crates/jcode-voice/src/continuous/gate.rs
// ├── crates/jcode-voice/src/continuous/gate_eval.rs
// ├── crates/jcode-voice/src/continuous/recording.rs
// ├── crates/jcode-voice/src/continuous/tests/capture.rs
// ├── crates/jcode-voice/src/continuous/tests/events.rs
// ├── crates/jcode-voice/src/continuous/tests/live.rs
// ├── crates/jcode-voice/src/continuous_capture_loop.rs
// ├── crates/jcode-voice/src/continuous_tests.rs
// └── crates/jcode-voice/src/lib.rs
//! Explicitly opted-in continuous listening. Only locally segmented utterances reach Nari.
#![allow(
    clippy::collapsible_if,
    clippy::too_many_arguments,
    clippy::type_complexity
)]
#[cfg(test)]
mod gate_eval;
mod history;
use crate::{NariSession, PcmRecording, VoiceError};
use std::{
    collections::VecDeque,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering},
    },
    time::{Duration, Instant},
};

mod gate;
mod recording;
mod segment;
mod transport;
pub use gate::directed_transcript;
use gate::{early_trigger, semantic_gate};
#[cfg(test)]
use gate::{gate_answer, semantic_gate_question};
use segment::{COMMIT_GRACE_MS, HARD_LIMIT_MS, PAUSE_MS};
use segment::{Seg, Segmenter, rms};
use transport::{WARM_MAX_IDLE, Warm, open_capture, recovery_delay, stream_job, wait_for_recovery};
/// A single monotonic clock lets diagnostics subtract endpoint from gate/final
/// even when multiple utterances are being classified concurrently.
fn trace_turn(id: u64, stage: &'static str) {
    let ms = crate::timing::monotonic_ms();
    jcode_base::logging::info(&format!(
        "JARVIS_CAPTURE utterance={id} stage={stage} monotonic_ms={ms}"
    ));
}

#[derive(Clone, Debug)]
pub struct ContinuousConfig {
    /// Require a Jarvis/Jev address in addition to semantic request intent.
    /// False by default: natural directed requests do not need a wake word.
    pub require_jev: bool,
    /// Minimum typed Jev probability for accepting a directed request (0.5..=1).
    pub action_probability: f64,
    /// Read once per utterance so partial and final decisions share one cutoff.
    pub live_action_probability: Option<fn() -> f64>,
    /// Keep one idle Nari session connected so speech onset skips the handshake.
    /// Idle sessions carry no audio. Audio is still sent only for detected speech.
    pub warm_nari: bool,
    #[cfg(test)]
    bypass_external_guards: bool,
}
impl Default for ContinuousConfig {
    fn default() -> Self {
        Self {
            require_jev: false,
            action_probability: 0.5,
            live_action_probability: None,
            warm_nari: false,
            #[cfg(test)]
            bypass_external_guards: false,
        }
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VoiceState {
    Starting,
    Listening,
    Speaking,
    Transcribing,
    Suppressed,
}
#[derive(Clone)]
pub enum ContinuousEvent {
    State(VoiceState),
    Level(f32),
    /// Transient display text only. Never dispatch as a request.
    Caption {
        id: u64,
        text: String,
    },
    /// Validated Jev result for the matching caption. Never dispatch as a request.
    CaptionScore {
        id: u64,
        probability: f64,
        accepted: bool,
    },
    /// Accepted JSON payload with prior background_transcript strings and the exact trigger.
    Transcript {
        id: u64,
        text: String,
    },
    /// The user finished speaking after an early (partial transcript) trigger.
    /// Carries the full final utterance. Never dispatch without a prior Transcript.
    Continuation {
        id: u64,
        text: String,
    },
    Rejected(String),
    /// Content-free provider diagnostic, never a caption or rejected utterance.
    Recovering {
        error: VoiceError,
        delay: Duration,
    },
    Error(VoiceError),
    Stopped,
}
#[derive(Default)]
struct GateContext {
    background: VecDeque<String>,
    /// When each `background` entry was heard, for manual triggers.
    heard: VecDeque<(Instant, u64)>,
    /// Transcribed caption still waiting on the gate. A manual trigger can
    /// claim it so speech said right before the tap is not missed.
    inflight: Option<(u64, String)>,
    /// Inflight caption a manual trigger already sent. Its gate result is dropped.
    claimed: Option<u64>,
    chat: Vec<(String, String)>,
    last_acceptance: Option<Instant>,
}
/// A manual trigger only sends speech heard this recently.
pub const MANUAL_TRIGGER_WINDOW: Duration = Duration::from_secs(120);
impl GateContext {
    fn remember(&mut self, id: u64, text: &str) {
        self.remember_at(id, text, Instant::now());
    }
    fn remember_at(&mut self, id: u64, text: &str, at: Instant) {
        if self.background.len() == 16 {
            self.background.pop_front();
            self.heard.pop_front();
        }
        self.background.push_back(text.chars().take(1024).collect());
        self.heard.push_back((at, id));
    }
    fn accepted(&mut self, trigger: String) -> String {
        self.last_acceptance = Some(Instant::now());
        self.heard.clear();
        serde_json::json!({"background_transcript": std::mem::take(&mut self.background), "trigger": trigger}).to_string()
    }
    /// The user asked Jarvis to act on what it just heard, bypassing the gate.
    /// The latest recent utterance is the trigger and earlier recent ones its
    /// background. None when nothing was heard within the window.
    fn manual(&mut self, now: Instant) -> Option<(u64, String)> {
        while self
            .heard
            .front()
            .is_some_and(|(at, _)| now.duration_since(*at) > MANUAL_TRIGGER_WINDOW)
        {
            self.heard.pop_front();
            self.background.pop_front();
        }
        let (id, trigger) = match self.inflight.take() {
            Some((id, text)) => {
                self.claimed = Some(id);
                (id, text)
            }
            None => {
                let text = self.background.pop_back()?;
                let (_, id) = self.heard.pop_back()?;
                (id, text)
            }
        };
        Some((id, self.accepted(trigger)))
    }
    fn state(&self, candidate: &str, require_name: bool) -> serde_json::Value {
        // Serialize a struct directly: serde_json::Value object maps may reorder
        // keys. The only changing partial belongs at the end of the wire state.
        #[derive(serde::Serialize)]
        struct State<'a> {
            require_explicit_name: bool,
            recent_chat: &'a [(String, String)],
            recent_acceptance: bool,
            background_transcript: Vec<&'a str>,
            candidate: &'a str,
        }
        let now = Instant::now();
        let mut background_transcript: Vec<_> = self
            .background
            .iter()
            .zip(&self.heard)
            .rev()
            .take(4)
            .take_while(|(_, (at, _))| now.saturating_duration_since(*at) <= MANUAL_TRIGGER_WINDOW)
            .map(|(text, _)| text.as_str())
            .collect();
        background_transcript.reverse();
        let state = State {
            require_explicit_name: require_name,
            recent_chat: &self.chat,
            recent_acceptance: self
                .last_acceptance
                .is_some_and(|at| now.saturating_duration_since(at) <= MANUAL_TRIGGER_WINDOW),
            background_transcript,
            candidate,
        };
        serde_json::Value::String(match serde_json::to_string(&state) {
            Ok(encoded) => encoded,
            Err(error) => {
                jcode_base::logging::warn(&format!(
                    "Failed to serialize Jarvis gate state: {error}"
                ));
                String::new()
            }
        })
    }
}
#[derive(Default)]
struct QuietWindow {
    since: Option<Instant>,
    last: Option<Instant>,
}
impl QuietWindow {
    fn observe(&mut self, now: Instant, voiced: bool) {
        if voiced
            || self
                .last
                .is_some_and(|last| now.duration_since(last) > Duration::from_millis(200))
        {
            self.since = None;
        }
        self.last = Some(now);
        if !voiced {
            self.since.get_or_insert(now);
        }
    }
    fn ready(&self, now: Instant) -> bool {
        self.last
            .is_some_and(|last| now.duration_since(last) <= Duration::from_millis(200))
            && self
                .since
                .is_some_and(|at| now.duration_since(at) >= Duration::from_millis(250))
    }
}
struct Events {
    history: history::History,
    context: GateContext,
    queue: VecDeque<ContinuousEvent>,
    quiet: QuietWindow,
    notify: Arc<tokio::sync::Notify>,
}
struct ClassifiedCaption {
    audio: history::Candidate,
    id: u64,
    text: String,
    score: Option<(f64, bool)>,
}
impl ContinuousEvent {
    fn discard_marker(&self) -> Option<(u64, &'static str)> {
        match self {
            Self::Transcript { id, .. } => Some((*id, "accepted_discarded")),
            Self::Continuation { id, .. } => Some((*id, "continuation_discarded")),
            _ => None,
        }
    }
    fn expendable(&self) -> bool {
        matches!(
            self,
            Self::Caption { .. }
                | Self::CaptionScore { .. }
                | Self::State(_)
                | Self::Level(_)
                | Self::Rejected(_)
        )
    }
}
fn trace_discard(id: u64, stage: &'static str, reason: &'static str) {
    let ms = crate::timing::monotonic_ms();
    jcode_base::logging::info(&format!(
        "JARVIS_CAPTURE utterance={id} stage={stage} monotonic_ms={ms} reason={reason}"
    ));
}
// Tokio cancellation drops this guard even when an in-flight job is aborted.
struct PendingFinal(Option<u64>);
impl Drop for PendingFinal {
    fn drop(&mut self) {
        if let Some(id) = self.0 {
            trace_discard(id, "continuation_discarded", "stream_aborted");
        }
    }
}
impl Events {
    fn retain_events(&mut self, reason: &'static str, keep: impl Fn(&ContinuousEvent) -> bool) {
        self.queue.retain(|e| {
            if keep(e) {
                return true;
            }
            if let Some((id, stage)) = e.discard_marker() {
                trace_discard(id, stage, reason);
            }
            false
        });
    }
    fn clear_pending_speech(&mut self, reason: &'static str) {
        self.retain_events(reason, |e| {
            !matches!(
                e,
                ContinuousEvent::Transcript { .. }
                    | ContinuousEvent::Continuation { .. }
                    | ContinuousEvent::Caption { .. }
                    | ContinuousEvent::CaptionScore { .. }
                    | ContinuousEvent::Rejected(_)
            )
        });
    }
    /// Queue a manual trigger. Returns false when nothing was heard recently.
    fn manual_trigger(&mut self) -> bool {
        match self.context.manual(Instant::now()) {
            Some((id, text)) => {
                trace_turn(id, "manual_accepted");
                self.push(ContinuousEvent::Transcript { id, text });
                true
            }
            None => false,
        }
    }
    fn classified(&mut self, caption: ClassifiedCaption) {
        if self
            .context
            .inflight
            .as_ref()
            .is_some_and(|(id, _)| *id == caption.id)
        {
            self.context.inflight = None;
        }
        if self.context.claimed == Some(caption.id) {
            self.context.claimed = None;
            self.history
                .accept(caption.audio, caption.id, &caption.text);
            return;
        }
        if let Some((probability, accepted)) = caption.score {
            self.push(ContinuousEvent::CaptionScore {
                id: caption.id,
                probability,
                accepted,
            });
            if accepted {
                self.history
                    .accept(caption.audio, caption.id, &caption.text);
                let text = self.context.accepted(caption.text);
                trace_turn(caption.id, "final_accepted");
                self.push(ContinuousEvent::Transcript {
                    id: caption.id,
                    text,
                });
                return;
            }
        }
        self.context.remember(caption.id, &caption.text);
    }
    fn push(&mut self, event: ContinuousEvent) {
        // Coalesce visual telemetry. Bound even when the consumer stops polling.
        match &event {
            ContinuousEvent::Level(_) => self
                .queue
                .retain(|e| !matches!(e, ContinuousEvent::Level(_))),
            ContinuousEvent::Caption { id, .. } => {
                // Live revisions replace only their own utterance's caption;
                // scores for other utterances must survive.
                let id = *id;
                if let Some(slot) = self
                    .queue
                    .iter_mut()
                    .find(|e| matches!(e, ContinuousEvent::Caption { id: old, .. } if *old == id))
                {
                    *slot = event;
                    return;
                }
            }
            ContinuousEvent::State(_) => self
                .queue
                .retain(|e| !matches!(e, ContinuousEvent::State(_))),
            _ => {}
        }
        if self.queue.len() >= 32 {
            // Visual updates must never evict an accepted request.
            if let Some(pos) = self.queue.iter().position(ContinuousEvent::expendable) {
                self.queue.remove(pos);
            } else if event.expendable() {
                return;
            } else if let Some((id, stage)) =
                self.queue.pop_front().and_then(|e| e.discard_marker())
            {
                trace_discard(id, stage, "queue_overflow");
            }
        }
        self.queue.push_back(event);
        self.notify.notify_one();
    }
}
fn emit(events: &Mutex<Events>, event: ContinuousEvent) {
    events.lock().unwrap_or_else(|e| e.into_inner()).push(event);
}
/// Nonblocking owner. Drop cancels capture and any in-flight transcription.
/// The microphone is opened only by this explicit constructor, never by capability checks.
pub struct ContinuousRecording {
    paused: Arc<AtomicBool>,
    capturing: Arc<AtomicBool>,
    cancel: Arc<AtomicBool>,
    suppressed: Arc<AtomicBool>,
    epoch: Arc<AtomicU64>,
    level: Arc<AtomicU32>,
    events: Arc<Mutex<Events>>,
    worker: std::thread::JoinHandle<()>,
}
pub type RestorationWait = fn() -> futures::future::BoxFuture<'static, ()>;

async fn session_permitted(_config: &ContinuousConfig) -> bool {
    #[cfg(test)]
    if _config.bypass_external_guards {
        return true;
    }
    crate::global::session::permitted().await
}

#[path = "continuous_capture_loop.rs"]
mod capture_loop;
use capture_loop::run;

#[cfg(test)]
#[path = "continuous_tests.rs"]
mod tests;
