// Purpose: Manage microphone lifetime, deferred playback, captions and explicit capture retry.
// Invariants: Associate caption revisions with utterance IDs and suppress playback when detached.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/jarvis_listen.rs
// ├── crates/jcode-app-core/src/network_retry.rs
// ├── crates/jcode-base/src/bus.rs
// ├── crates/jcode-base/src/config.rs
// ├── crates/jcode-base/src/jev.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/message.rs
// ├── crates/jcode-env/src/lib.rs
// ├── crates/jcode-session-types/src/lib.rs
// ├── crates/jcode-tui-messages/src/message.rs
// ├── crates/jcode-tui/src/tui/app/input/reasoning_transcript.rs
// ├── crates/jcode-tui/src/tui/app/jarvis_listen/controls.rs
// ├── crates/jcode-tui/src/tui/app/jarvis_listen/dispatch.rs
// ├── crates/jcode-tui/src/tui/app/jarvis_listen/history_control.rs
// ├── crates/jcode-tui/src/tui/app/jarvis_listen/poll.rs
// ├── crates/jcode-tui/src/tui/app/jarvis_listen/tests.rs
// ├── crates/jcode-tui/src/tui/app/jarvis_status.rs
// ├── crates/jcode-tui/src/tui/backend.rs
// ├── crates/jcode-tui/src/tui/mod.rs
// ├── crates/jcode-voice/src/continuous.rs
// ├── crates/jcode-voice/src/lib.rs
// ├── external: anyhow [runtime]
// ├── external: serde_json [runtime]
// ├── external: std [runtime]
// └── external: tokio [runtime]
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/app/jarvis_listen.rs
// ├── crates/jcode-tui/src/tui/app.rs
// ├── crates/jcode-tui/src/tui/app/commands/settings.rs
// ├── crates/jcode-tui/src/tui/app/jarvis.rs
// ├── crates/jcode-tui/src/tui/app/jarvis_listen/controls.rs
// ├── crates/jcode-tui/src/tui/app/jarvis_listen/poll.rs
// ├── crates/jcode-tui/src/tui/app/jarvis_listen/tests.rs
// └── crates/jcode-tui/src/tui/app/session_fields.rs
//! Continuous voice remains client-side. Only gated requests become user turns.
mod dispatch;
mod history_control;
use super::jarvis_status::CaptureStatus;
use super::*;
use crate::tui::JarvisCaption;
use crate::tui::backend::RemoteConnection;
use jcode_voice::continuous::{ContinuousConfig, ContinuousEvent, ContinuousRecording, VoiceState};
use serde_json::json;
use std::collections::VecDeque;
mod poll;
#[cfg(test)]
mod tests;
/// Audible cue that speech reached Jarvis (gate or Fn tap). Fire and forget.
fn play_trigger_sound() -> Option<std::process::Child> {
    let sound = crate::config::config()
        .jarvis
        .listening
        .trigger_sound
        .clone();
    if sound.is_empty() || !std::path::Path::new(&sound).is_file() {
        return None;
    }
    for player in ["pw-play", "paplay"] {
        if let Ok(child) = jcode_env::command(player)
            .arg(&sound)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
        {
            jcode_voice::timing::mark("trigger sound started");
            return Some(child);
        }
    }
    None
}

fn recent_chat(messages: &[DisplayMessage]) -> Vec<(String, String)> {
    let mut chat: Vec<_> = messages
        .iter()
        .rev()
        .filter(|m| matches!(m.role.as_str(), "user" | "assistant") && !m.content.trim().is_empty())
        .filter_map(|m| {
            let visible;
            let text = if m.role == "assistant" {
                visible = super::input::strip_reasoning_lines(&m.content);
                visible.as_str()
            } else {
                m.content.as_str()
            };
            if text.trim().is_empty() {
                return None;
            }
            let (text, _) = jcode_session_types::strip_transcription(text);
            let trigger = m.is_jarvis_user().then(|| m.user_row_text(false));
            Some((
                m.role.clone(),
                trigger
                    .as_deref()
                    .unwrap_or(&text)
                    .chars()
                    .take(1024)
                    .collect(),
            ))
        })
        .take(8)
        .collect();
    chat.reverse();
    chat
}

fn turn_retry_after(turns: &VecDeque<Instant>, limit: u32, continuation: bool) -> Option<Duration> {
    if continuation || limit == 0 {
        return None;
    }
    let oldest_blocking = turns.get(turns.len().checked_sub(limit as usize)?)?;
    Some(Duration::from_secs(3600).saturating_sub(oldest_blocking.elapsed()))
}

#[derive(Default)]
pub(super) struct AlwaysListening {
    playback: DeferredPlayback,
    history: history_control::HistoryControl,
    history_command: Option<String>,
    history_request: Option<u64>,
    initialized: bool,
    recording: Option<ContinuousRecording>,
    status: Option<CaptureStatus>,
    wake: Option<tokio::task::JoinHandle<()>>,
    session: Option<String>,
    dispatch: dispatch::Dispatch,
    turns: VecDeque<Instant>,
    state: Option<VoiceState>,
    failed: bool,
    captions: VecDeque<JarvisCaption>,
    chat_version: Option<u64>,
    triggered_at: Option<Instant>,
}

#[derive(Default)]
struct DeferredPlayback {
    partial: Option<(u64, String, Instant)>,
    cue_player: Option<(std::process::Child, Instant)>,
    latest: Option<u64>,
    speech: Option<(String, Instant)>,
    ding: bool,
}

impl DeferredPlayback {
    fn prepare_spoken_cue(&mut self) {
        if std::mem::take(&mut self.ding) && self.speech.is_none() {
            self.speech = Some(("On it".into(), Instant::now()));
        }
    }

    fn trigger(&mut self, id: u64, text: &str) {
        self.latest = Some(id);
        self.speech = None;
        self.partial = match serde_json::from_str::<serde_json::Value>(text) {
            Ok(env) if env["still_speaking"].as_bool() == Some(true) => Some((
                id,
                env["trigger"].as_str().unwrap_or("").trim().to_owned(),
                Instant::now(),
            )),
            _ => None,
        };
        // No cue while the user is still talking: it plays on finalize.
        self.ding = self.partial.is_none();
    }

    fn finalize(&mut self, id: u64, text: &str) {
        let Some((_, partial, _)) = self.partial.take_if(|(old, _, _)| *old == id) else {
            return;
        };
        self.ding = true;
        if partial != text.trim() {
            self.speech = None;
        }
    }
}

fn stop_cue(child: &mut std::process::Child) {
    if let Err(error) = child.kill()
        && error.kind() != std::io::ErrorKind::InvalidInput
    {
        crate::logging::warn(&format!("Could not stop voice cue: {error}"));
    }
}

impl Drop for DeferredPlayback {
    fn drop(&mut self) {
        if let Some((mut child, _)) = self.cue_player.take() {
            stop_cue(&mut child);
            if let Err(error) = child.wait() {
                crate::logging::warn(&format!("Could not reap voice cue: {error}"));
            }
        }
    }
}

impl Drop for AlwaysListening {
    fn drop(&mut self) {
        if let Some(task) = self.wake.take() {
            task.abort();
        }
    }
}

impl AlwaysListening {
    pub(super) fn queue_history(&mut self, cmd: &str) -> &'static str {
        if self.recording.is_none() || self.session.is_none() {
            return "Always-on Jarvis is not ready";
        }
        self.history_command = Some(
            if cmd.trim().is_empty() {
                "status"
            } else {
                cmd.trim()
            }
            .into(),
        );
        "Local audio history command queued"
    }
    fn playback_trace(&self) -> jcode_voice::speech::PlaybackTrace {
        jcode_voice::speech::PlaybackTrace {
            session: self.session.clone().unwrap_or_else(|| "none".into()),
            utterance: self.playback.latest.unwrap_or(0),
        }
    }
    pub(super) fn defer_speech(&mut self, text: String) {
        self.playback_trace().mark("deferred", 0);
        self.playback.speech = Some((text, Instant::now()));
        jcode_voice::timing::mark("speech callback deferred");
    }

    pub(super) fn clear_playback(&mut self) {
        self.playback = DeferredPlayback::default();
    }
    pub(super) fn captions(&self) -> &VecDeque<JarvisCaption> {
        &self.captions
    }

    fn caption_text(text: &str) -> String {
        let plain = crate::message::strip_ansi_escape_sequences(text);
        let text: String = plain.chars().filter_map(|c| {
            if c.is_whitespace() { Some(' ') } else if c.is_control() || matches!(c, '\u{061c}' | '\u{200e}'..='\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}') { None } else { Some(c) }
        }).take(160).collect();
        text.trim().to_owned()
    }

    fn update_caption(&mut self, id: u64, text: &str) {
        let text = Self::caption_text(text);
        if text.is_empty() {
            return;
        }
        if let Some(row) = self.captions.iter_mut().find(|r| r.id == id) {
            // Streaming revision of the same utterance: grow in place.
            row.text = text;
            return;
        }
        if self.captions.len() == 4 {
            self.captions.pop_front();
        }
        self.captions.push_back(JarvisCaption {
            id,
            text,
            score: None,
        });
    }

    fn finalize_caption(&mut self, id: u64, text: &str) {
        // A late final must not resurrect an evicted or suppressed row.
        if self.captions.iter().any(|r| r.id == id) {
            self.update_caption(id, text);
        }
    }

    fn score_caption(&mut self, id: u64, probability: f64, accepted: bool) -> bool {
        let Some(row) = self.captions.iter_mut().find(|r| r.id == id) else {
            return false;
        };
        row.score = Some((probability, accepted));
        true
    }

    fn indicator_state(&self, paused: bool, speech_busy: bool, now: Instant) -> &'static str {
        if self.failed {
            "error"
        } else if paused {
            "paused"
        } else if self
            .triggered_at
            .is_some_and(|at| now.duration_since(at) < Duration::from_secs(3))
        {
            "triggered"
        } else if speech_busy {
            "speech suppressed"
        } else {
            match self.state {
                Some(VoiceState::Transcribing) => "transcribing",
                Some(VoiceState::Speaking) => "hearing speech",
                Some(VoiceState::Listening) => "listening",
                _ => "starting",
            }
        }
    }

    fn trace(&self, id: u64, stage: &str) {
        dispatch::trace(self.session.as_deref(), id, stage);
    }
    fn clear_dispatch(&mut self, reason: &str) {
        let session = self.session.as_deref();
        self.dispatch
            .clear(|id| dispatch::trace(session, id, reason));
    }
    fn capture_failure(&mut self, error: Option<&jcode_voice::VoiceError>) -> Option<String> {
        if self.failed {
            return None;
        }
        self.failed = true;
        if let Some(status) = &mut self.status {
            status.set_failure(error);
        }
        self.clear_dispatch("capture_failed");
        if self.playback.latest.is_some() {
            self.clear_playback();
        }
        self.captions.clear();
        self.triggered_at = None;
        let reason = error
            .map(ToString::to_string)
            .unwrap_or_else(|| "Capture stopped".into());
        Some(format!(
            "Always-on Jarvis stopped: {reason}. After resolving the issue, use /voice to retry."
        ))
    }

    fn request_retry(&mut self) -> &'static str {
        if self.recording.as_ref().is_some_and(|r| !r.is_finished()) {
            return "Microphone is still stopping. Use /voice again once stopped.";
        }
        self.detach();
        self.recording = None;
        self.status = None;
        if let Some(task) = self.wake.take() {
            task.abort();
        }
        self.state = None;
        self.failed = false;
        self.initialized = false;
        Bus::global().publish(BusEvent::VoiceInputWake);
        "Retrying always-on Jarvis. Previous speech will not be replayed."
    }

    fn initialize(&mut self) -> anyhow::Result<()> {
        self.initialized = true;
        self.status = Some(CaptureStatus::new()?);
        self.wake = Some(tokio::spawn(async {
            let mut tick = tokio::time::interval(Duration::from_millis(50));
            loop {
                tick.tick().await;
                Bus::global().publish(BusEvent::VoiceInputWake);
            }
        }));
        let cfg = &crate::config::config().jarvis.listening;
        anyhow::ensure!(
            cfg.max_agent_turns_per_hour <= 120
                && cfg.action_probability.is_finite()
                && (0.5..=1.0).contains(&cfg.action_probability),
            "Invalid Jarvis listening limits: agent turns 0 (unlimited) or 1..120/hour, probability 0.5..1"
        );
        let key = jcode_voice::nari_api_key().ok_or(jcode_voice::VoiceError::NariNotConfigured)?;
        // Resolve before opening the microphone. A missing gate must not turn
        // continuous speech into unchecked agent requests.
        crate::jev::JevClient::for_voice()?;
        let recording = ContinuousRecording::start_auto_with_restoration(
            Arc::new(AtomicBool::new(false)),
            &key,
            &crate::config::config().dictation.recorder,
            ContinuousConfig {
                require_jev: false,
                action_probability: cfg.action_probability,
                live_action_probability: Some(|| {
                    crate::config::config().jarvis.listening.action_probability
                }),
                warm_nari: cfg.warm_nari,
            },
            || Box::pin(crate::network_retry::wait_for_connectivity_restoration()),
        )?;
        self.recording = Some(recording);
        Ok(())
    }

    pub(super) fn suppress_speech(&self) {
        if let Some(recording) = &self.recording {
            recording.set_suppressed(true);
        }
    }

    pub(super) fn detach(&mut self) {
        self.clear_playback();
        self.captions.clear();
        self.clear_dispatch("detached");
        self.chat_version = None;
        self.triggered_at = None;
        self.session = None;
        self.history = Default::default();
        self.history_command = None;
        self.history_request = None;
        if let Some(recording) = &self.recording {
            recording.set_suppressed(true);
            recording.set_paused(true);
            recording.reset_audio_history(Some(false));
        }
    }
}

mod controls;
