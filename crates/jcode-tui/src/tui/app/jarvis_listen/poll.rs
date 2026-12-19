// Purpose: Drive one always-on Jarvis poll tick that routes capture events, gates and dispatches voice requests, and schedules reply playback and cues.
// Invariants: Ambient speech is never saved to chat or logs, and requests wait while paused, failed, speaking, logging in, cloud-blocked or over the hourly turn cap.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/jarvis_listen/poll.rs
// ├── crates/jcode-base/src/config.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/protocol.rs
// ├── crates/jcode-tui-messages/src/message.rs
// ├── crates/jcode-tui/src/tui/app.rs
// ├── crates/jcode-tui/src/tui/app/commands_cloud/handoff.rs
// ├── crates/jcode-tui/src/tui/app/conversation_state/notices.rs
// ├── crates/jcode-tui/src/tui/app/jarvis_listen.rs
// ├── crates/jcode-tui/src/tui/app/jarvis_listen/dispatch.rs
// ├── crates/jcode-tui/src/tui/app/jarvis_status.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_messages.rs
// ├── crates/jcode-tui/src/tui/backend.rs
// ├── crates/jcode-tui/src/tui/backend/controls.rs
// ├── crates/jcode-tui/src/tui/jarvis.rs
// ├── crates/jcode-voice/src/continuous.rs
// ├── crates/jcode-voice/src/lib.rs
// ├── crates/jcode-voice/src/speech.rs
// ├── crates/jcode-voice/src/timing.rs
// ├── external: serde_json [runtime]
// └── external: std [runtime]
use super::*;

impl App {
    pub(in crate::tui::app) async fn poll_jarvis_listening(
        &mut self,
        remote: &mut RemoteConnection,
    ) -> bool {
        if !crate::tui::jarvis::always_on() {
            return false;
        }
        if !remote.jarvis_tools_configured
            || !remote.has_loaded_history()
            || self.remote_session_id.is_none()
        {
            self.jarvis_listener.detach();
            return false;
        }
        let mut listener = std::mem::take(&mut self.jarvis_listener);
        let mut changed = false;
        if listener.failed
            && listener
                .status
                .as_ref()
                .is_some_and(CaptureStatus::take_retry)
        {
            self.set_status_notice(listener.request_retry());
            changed = true;
        }
        if !listener.initialized {
            match listener.initialize() {
                Ok(()) => self.push_display_message(DisplayMessage::system(
                    "Always-on Jarvis: local speech detection, Nari transcription, and Jev request gating. Recent speech and visible chat are sent to Jev. Only accepted requests and their preceding speech are sent to the agent. Use /voice or click the Waybar microphone to pause. Speech audio is sent to Nari; request candidates are sent to Jev.")),
                Err(error) => {
                    listener.failed = true;
                    if let Some(status) = &mut listener.status { status.set_failure(error.downcast_ref::<jcode_voice::VoiceError>()); }
                    self.push_display_message(DisplayMessage::error(format!("Always-on Jarvis did not start: {error}. After resolving the issue, use /voice to retry.")));
                }
            }
            changed = true;
        }
        let session = self.remote_session_id.clone();
        if listener.session != session {
            listener.detach();
            listener.session = session;
            #[cfg(unix)]
            if let Some(status) = &listener.status {
                listener.history.attach(status.private_directory());
            }
        }
        let paused = listener.status.as_ref().is_some_and(CaptureStatus::paused);
        let cue_busy = listener
            .playback
            .cue_player
            .as_mut()
            .is_some_and(|(child, at)| {
                if at.elapsed() > Duration::from_secs(3) {
                    stop_cue(child);
                }
                matches!(child.try_wait(), Ok(None))
            });
        if !cue_busy {
            listener.playback.cue_player = None;
        }
        let mut speech_busy = cue_busy
            || self
                .jarvis_speech
                .as_ref()
                .is_some_and(|player| player.owns_audio_output());
        let external_capture = self.external_voice.as_ref().is_some_and(|(activity, at)| {
            matches!(activity, crate::protocol::VoiceActivity::Recording { .. })
                && at.elapsed() <= Duration::from_secs(3)
        }) || listener
            .status
            .as_ref()
            .is_some_and(CaptureStatus::external_dictation_active);
        let mut indicator_failed = false;
        let recording = listener.recording.take();
        if listener.failed
            && recording.is_none()
            && let Some(status) = &mut listener.status
        {
            // Setup can fail before a worker exists. Still heartbeat the error indicator
            // so its owner can explicitly retry without opening a microphone on its own.
            if status.publish(false, "error", 0.0, json!({})).is_err() {
                indicator_failed = true;
            }
        }
        if let Some(recording) = &recording {
            if let Some(cmd) = listener
                .history_command
                .take()
                .or_else(|| listener.history.incoming())
            {
                let blocked = speech_busy
                    || external_capture
                    || listener.failed
                    || listener.playback.partial.is_some()
                    || self.voice_input.is_some();
                let notice =
                    listener
                        .history
                        .command(recording, &cmd, listener.history_request, blocked);
                if let Some(caption) = listener.history.caption.take() {
                    self.set_status_notice(format!("Replaying local audio: {caption}"));
                } else {
                    self.set_status_notice(notice);
                }
            }
            speech_busy |= listener.history.busy();
            recording.set_paused(paused || listener.failed);
            // Fn tap (companion): act on what was just heard.
            if listener
                .status
                .as_ref()
                .is_some_and(CaptureStatus::take_wake)
            {
                if paused || listener.failed {
                    // Say why the tap did nothing instead of dropping it.
                    self.set_status_notice("Jarvis is paused; Fn tap ignored");
                } else if recording.manual_trigger() {
                    self.set_status_notice("Jarvis: sending what it just heard");
                } else {
                    self.set_status_notice("Jarvis hasn't heard anything recently");
                }
                changed = true;
            }
            if !paused
                && !listener.failed
                && listener.chat_version != Some(self.display_messages_version)
            {
                recording.set_chat_context(recent_chat(&self.display_messages));
                listener.chat_version = Some(self.display_messages_version);
            }
            recording.set_suppressed(speech_busy || external_capture || paused || listener.failed);
            for _ in 0..32 {
                let Some(event) = recording.try_event() else {
                    break;
                };
                match event {
                    ContinuousEvent::State(state) => {
                        listener.state = Some(state);
                    }
                    ContinuousEvent::Level(_) => {}
                    ContinuousEvent::Caption { id, text } => {
                        if !paused && !listener.failed && !speech_busy && !external_capture {
                            listener.update_caption(id, &text);
                            changed = true;
                        }
                    }
                    ContinuousEvent::CaptionScore {
                        id,
                        probability,
                        accepted,
                    } => {
                        changed |= listener.score_caption(id, probability, accepted);
                    }
                    ContinuousEvent::Recovering { error, delay } => {
                        listener.clear_dispatch("capture_recovering");
                        if listener.playback.latest.is_some() {
                            listener.clear_playback();
                            if let Some(player) = &self.jarvis_speech {
                                player.cancel();
                            }
                        }
                        self.set_status_notice(format!("{error}. Microphone released for {}s. Repeat the request when listening resumes.", delay.as_secs()));
                        changed = true;
                    }
                    ContinuousEvent::Rejected(_) => {} // Never save ambient speech in chat or logs.
                    ContinuousEvent::Transcript { id, text }
                        if !paused && !listener.failed && !speech_busy && !external_capture =>
                    {
                        listener.triggered_at = Some(Instant::now());
                        let outcome = listener.dispatch.enqueue(id, text.clone());
                        if outcome == "queued" {
                            if let Some(player) = &self.jarvis_speech {
                                player.cancel();
                            }
                            listener.history_request = Some(id);
                            listener.playback.trigger(id, &text);
                        }
                        listener.trace(id, outcome);
                        changed = true;
                    }
                    ContinuousEvent::Transcript { id, .. } => listener.trace(id, "suppressed"),
                    ContinuousEvent::Continuation { id, text }
                        if !paused && !listener.failed && !external_capture =>
                    {
                        listener.finalize_caption(id, &text);
                        listener.playback.finalize(id, &text);
                        let outcome = listener.dispatch.finalize(id, text);
                        listener.trace(id, outcome);
                        changed = true;
                    }
                    ContinuousEvent::Continuation { id, .. } => {
                        listener.trace(id, "final_suppressed")
                    }
                    ContinuousEvent::Error(error) => {
                        let voice_reply = listener.playback.latest.is_some();
                        if let Some(notice) = listener.capture_failure(Some(&error)) {
                            if voice_reply && let Some(player) = &self.jarvis_speech {
                                player.cancel();
                            }
                            self.push_display_message(DisplayMessage::error(notice));
                        }
                        changed = true;
                    }
                    ContinuousEvent::Stopped => {
                        let voice_reply = listener.playback.latest.is_some();
                        if let Some(notice) = listener.capture_failure(None) {
                            if voice_reply && let Some(player) = &self.jarvis_speech {
                                player.cancel();
                            }
                            self.push_display_message(DisplayMessage::error(notice));
                            changed = true;
                        }
                    }
                }
            }
            let state = listener.indicator_state(paused, speech_busy, Instant::now());
            // Companion push-to-talk (Fn or Copilot) owns the microphone for
            // this session while Jarvis's own capture is suppressed. Show its
            // live level so the Waybar waveform keeps tracking the voice.
            let push_to_talk_level = external_capture
                .then(|| match self.external_voice.as_ref() {
                    Some((crate::protocol::VoiceActivity::Recording { levels, .. }, _)) => {
                        Some(levels.last().copied().unwrap_or(0.0))
                    }
                    _ => None,
                })
                .flatten();
            let state = if push_to_talk_level.is_some() && !listener.failed {
                "push to talk"
            } else {
                state
            };
            if let Some(status) = &mut listener.status {
                let capturing = recording.is_capturing() || push_to_talk_level.is_some();
                if let Err(error) = status.publish(
                    capturing,
                    state,
                    recording
                        .audio_level()
                        .max(push_to_talk_level.unwrap_or(0.0)),
                    json!({"agent_turns_last_hour":listener.turns.len(),"audio_history":listener.history.info(recording)}),
                ) {
                    recording.stop();
                    listener.failed = true;
                    indicator_failed = true;
                    self.push_display_message(DisplayMessage::error(format!(
                        "Capture indicator failed; microphone paused: {error}. Use /voice to retry."
                    )));
                    changed = true;
                }
            }
        }
        if paused || listener.failed {
            changed |= !listener.captions.is_empty();
            listener.captions.clear();
            listener.clear_dispatch("paused_or_failed");
            listener.chat_version = None;
        }
        listener.recording = recording;
        if indicator_failed {
            listener.status = None;
        }
        let sid = listener.session.as_deref();
        listener
            .dispatch
            .expire(|id| dispatch::trace(sid, id, "expired"));
        while listener
            .turns
            .front()
            .is_some_and(|at| at.elapsed() >= Duration::from_secs(3600))
        {
            listener.turns.pop_front();
        }
        if self.pending_login.is_none()
            && !self.cloud_handoff_blocks_work()
            && !speech_busy
            && !paused
            && !listener.failed
            && let Some(req) = listener.dispatch.pop()
        {
            let limit = crate::config::config()
                .jarvis
                .listening
                .max_agent_turns_per_hour;
            if let Some(delay) = turn_retry_after(&listener.turns, limit, req.continuation) {
                listener.trace(req.id, "hourly_limit");
                self.set_status_notice(format!(
                    "Jarvis voice request not sent: {limit}-turn hourly cap reached. Try again in {}s.",
                    delay.as_secs_f64().ceil() as u64
                ));
            } else {
                let interleave = self.is_processing;
                let result = dispatch::submit(self, remote, &req.text, interleave).await;
                // The finished utterance must not wait for the turn's next safe
                // point: cancel the provisional turn. The server keeps the queued
                // interrupt and runs it as the next turn (Esc-redirect path).
                let result = match result {
                    Ok(id) if interleave && req.continuation => remote
                        .cancel_with_reason("jarvis_final_transcript")
                        .await
                        .map(|_| {
                            self.remote_interrupt_ack_deadline =
                                Some(Instant::now() + Duration::from_secs(3));
                            id
                        }),
                    other => other,
                };
                let (request_id, stage) = match result {
                    Err(error) => {
                        self.push_display_message(DisplayMessage::error(format!(
                            "Voice request was not sent: {error}"
                        )));
                        (None, "send_failed")
                    }
                    Ok(id) => {
                        if !req.continuation {
                            listener.turns.push_back(Instant::now());
                        }
                        listener.dispatch.sent(&req);
                        (
                            Some(id),
                            if interleave {
                                "interleave_sent"
                            } else {
                                "sent"
                            },
                        )
                    }
                };
                crate::logging::info(&format!(
                    "JARVIS_DISPATCH session={} utterance={} stage={} monotonic_ms={} request_id={request_id:?} queue_ms={} provisional={} final_update={}",
                    listener.session.as_deref().unwrap_or("none"),
                    req.id,
                    stage,
                    jcode_voice::timing::monotonic_ms(),
                    req.at.elapsed().as_millis(),
                    req.provisional,
                    req.continuation
                ));
            }
            changed = true;
        }
        let orphaned_partial = listener
            .playback
            .partial
            .as_ref()
            .is_some_and(|(_, _, at)| at.elapsed() >= Duration::from_secs(180));
        let disabled = paused || listener.failed;
        if (disabled && listener.playback.latest.is_some())
            || external_capture
            || self.voice_input.is_some()
            || orphaned_partial
        {
            if let Some(player) = &self.jarvis_speech {
                player.cancel();
            }
            listener.clear_playback();
        } else if !speech_busy && listener.playback.partial.is_none() {
            if listener.playback.ding && crate::tui::jarvis::handterm_spoken_cue() {
                listener.playback.prepare_spoken_cue();
            }
            let claim = || {
                if disabled {
                    return !listener
                        .recording
                        .as_ref()
                        .is_some_and(ContinuousRecording::is_capturing);
                }
                listener.state == Some(VoiceState::Listening)
                    && listener
                        .recording
                        .as_ref()
                        .is_some_and(ContinuousRecording::suppress_if_quiet)
            };
            const QUIET_MIC_GRACE: Duration = Duration::from_secs(3);
            if let Some((text, at)) = listener
                .playback
                .speech
                .take()
                .filter(|(_, at)| at.elapsed() < Duration::from_secs(30))
            {
                if let Some(player) = &self.jarvis_speech {
                    player.cancel(); // replace any synthesized but not yet authorized reply
                    listener.playback.ding = false;
                    let trace = listener.playback_trace();
                    trace.mark("enqueue", at.elapsed().as_millis());
                    if let Err(error) = player.enqueue_gated(&text, trace) {
                        self.push_display_message(DisplayMessage::error(error.to_string()));
                        changed = true;
                    }
                }
            } else if let Some(player) = self.jarvis_speech.as_ref()
                && let Some(waited) = player.awaiting_quiet_elapsed()
            {
                let ambient_fallback = !disabled && waited >= QUIET_MIC_GRACE;
                let mut used_ambient = false;
                if player.authorize_ready(|| {
                    if claim() {
                        true
                    } else if ambient_fallback
                        && listener
                            .recording
                            .as_ref()
                            .is_some_and(ContinuousRecording::suppress_for_playback)
                    {
                        used_ambient = true;
                        true
                    } else {
                        false
                    }
                }) {
                    listener.playback_trace().mark(
                        if used_ambient {
                            "ambient_authorized"
                        } else {
                            "quiet_authorized"
                        },
                        waited.as_millis(),
                    );
                }
            } else if listener.playback.ding
                && self.jarvis_speech.as_ref().is_none_or(|p| p.is_idle())
                && claim()
            {
                listener.playback.ding = false;
                listener.playback.cue_player = play_trigger_sound().map(|c| {
                    listener.playback_trace().mark("ding_started", 0);
                    (c, Instant::now())
                });
            }
        }
        self.jarvis_listener = listener;
        changed
    }
}
