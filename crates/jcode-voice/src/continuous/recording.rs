// Purpose: Start and control the capture worker, playback suppression, history access and event polling.
// Invariants: Reject invalid configuration before capture and invalidate stale work on pause, suppression and stop.
// Outbound module/file tree:
// crates/jcode-voice/src/continuous/recording.rs
// ├── crates/jcode-base/src/jev.rs
// ├── crates/jcode-voice/src/continuous.rs
// ├── crates/jcode-voice/src/continuous/history.rs
// ├── crates/jcode-voice/src/continuous_capture_loop.rs
// ├── crates/jcode-voice/src/lib.rs
// └── external: tokio [runtime]
// Inbound consuming file tree:
// crates/jcode-voice/src/continuous/recording.rs
// ├── crates/jcode-voice/src/continuous.rs
// ├── crates/jcode-voice/src/continuous/tests/capture.rs
// ├── crates/jcode-voice/src/continuous/tests/live.rs
// └── crates/jcode-voice/src/continuous_tests.rs
use super::*;
impl ContinuousRecording {
    pub fn start_auto(
        cancel: Arc<AtomicBool>,
        key: &str,
        recorder: &str,
        config: ContinuousConfig,
    ) -> Result<Self, VoiceError> {
        Self::start_auto_with_restoration(cancel, key, recorder, config, || {
            Box::pin(std::future::pending())
        })
    }

    pub fn start_auto_with_restoration(
        cancel: Arc<AtomicBool>,
        key: &str,
        recorder: &str,
        config: ContinuousConfig,
        restoration: RestorationWait,
    ) -> Result<Self, VoiceError> {
        if cancel.load(Ordering::SeqCst) {
            return Err(VoiceError::Cancelled);
        }
        if key.trim().is_empty() {
            return Err(VoiceError::NariNotConfigured);
        }
        if !config.action_probability.is_finite()
            || !(0.5..=1.0).contains(&config.action_probability)
        {
            return Err(VoiceError::InvalidResponse);
        }
        #[cfg(not(test))]
        let gate =
            Some(jcode_base::jev::JevClient::for_voice().map_err(|_| VoiceError::NotConfigured)?);
        #[cfg(test)]
        let gate = if config.bypass_external_guards {
            None
        } else {
            Some(jcode_base::jev::JevClient::for_voice().map_err(|_| VoiceError::NotConfigured)?)
        };
        let paused = Arc::new(AtomicBool::new(false));
        let capturing = Arc::new(AtomicBool::new(false));
        let (p, a) = (paused.clone(), capturing.clone());
        let suppressed = Arc::new(AtomicBool::new(false));
        let epoch = Arc::new(AtomicU64::new(0));
        let level = Arc::new(AtomicU32::new(0));
        let events = Arc::new(Mutex::new(Events {
            history: history::History::default(),
            context: GateContext::default(),
            queue: VecDeque::new(),
            quiet: QuietWindow::default(),
            notify: Arc::new(tokio::sync::Notify::new()),
        }));
        let (c, s, g, l, e) = (
            cancel.clone(),
            suppressed.clone(),
            epoch.clone(),
            level.clone(),
            events.clone(),
        );
        let (key, recorder) = (key.to_owned(), recorder.to_owned());
        let worker = std::thread::Builder::new()
            .name("voice-continuous".into())
            .spawn(move || {
                let result = match tokio::runtime::Builder::new_multi_thread()
                    .worker_threads(2)
                    .enable_all()
                    .build()
                {
                    Ok(rt) => {
                        let result = rt.block_on(run(
                            c.clone(),
                            s,
                            g.clone(),
                            l.clone(),
                            e.clone(),
                            key,
                            recorder,
                            config,
                            restoration,
                            p,
                            a.clone(),
                            gate,
                        ));
                        rt.shutdown_background();
                        result
                    }
                    Err(_) => Err(VoiceError::CaptureFailed),
                };
                a.store(false, Ordering::SeqCst);
                l.store(0, Ordering::Relaxed);
                // Setup/reap failures can bypass the capture loop's cleanup.
                // Invalidate outstanding completions before publishing terminal events.
                g.fetch_add(1, Ordering::SeqCst);
                let mut output = e.lock().unwrap_or_else(|e| e.into_inner());
                output.clear_pending_speech(if c.load(Ordering::SeqCst) {
                    "stopped"
                } else {
                    "capture_failed"
                });
                if let Err(error) = result {
                    if error != VoiceError::Cancelled {
                        output.push(ContinuousEvent::Error(error));
                    }
                }
                output.push(ContinuousEvent::Stopped);
            })
            .map_err(|_| VoiceError::CaptureFailed)?;
        Ok(Self {
            paused,
            capturing,
            cancel,
            suppressed,
            epoch,
            level,
            events,
            worker,
        })
    }
    /// Replace recent user/assistant chat for the current attachment. Never dispatch chat as speech.
    pub fn set_chat_context(&self, turns: Vec<(String, String)>) {
        let mut output = self.events.lock().unwrap_or_else(|e| e.into_inner());
        if self.paused.load(Ordering::SeqCst) || self.cancel.load(Ordering::SeqCst) {
            return;
        }
        output.context.chat = turns
            .into_iter()
            .rev()
            .filter(|(role, _)| matches!(role.as_str(), "user" | "assistant"))
            .take(4)
            .map(|(role, text)| (role, text.chars().take(512).collect()))
            .collect();
        output.context.chat.reverse();
    }
    /// Closes capture asynchronously and invalidates queued/in-flight speech.
    pub fn set_paused(&self, value: bool) {
        if self.paused.swap(value, Ordering::SeqCst) != value {
            self.epoch.fetch_add(1, Ordering::SeqCst);
            self.level.store(0, Ordering::Relaxed);
            self.clear_speech_events(value, if value { "paused" } else { "epoch_changed" });
        }
    }
    fn clear_speech_events(&self, clear_chat: bool, reason: &'static str) {
        let mut output = self.events.lock().unwrap_or_else(|e| e.into_inner());
        output.quiet = QuietWindow::default();
        // Aborted gate jobs never report back: forget their pending caption.
        output.context.inflight = None;
        output.context.claimed = None;
        if clear_chat {
            output.context = GateContext::default();
        }
        output.clear_pending_speech(reason);
    }
    /// Send recently heard speech as a request without the semantic gate:
    /// an explicit user action (Fn tap) replaces the classifier's decision.
    /// Returns false when nothing was heard in `MANUAL_TRIGGER_WINDOW`.
    pub fn manual_trigger(&self) -> bool {
        let mut output = self.events.lock().unwrap_or_else(|e| e.into_inner());
        if self.paused.load(Ordering::SeqCst)
            || self.cancel.load(Ordering::SeqCst)
            || self.suppressed.load(Ordering::SeqCst)
        {
            return false;
        }
        output.manual_trigger()
    }
    pub fn reset_audio_history(&self, enabled: Option<bool>) {
        self.events
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .history
            .reset(enabled);
    }
    pub fn audio_history_status(&self) -> (bool, Vec<u64>) {
        self.events
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .history
            .status()
    }
    pub fn audio_history_clip(&self, id: u64) -> Option<(Vec<i16>, String)> {
        self.events
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .history
            .clip(id)
    }
    /// Claim a quiet playback window without invalidating pending transcript events.
    pub fn suppress_if_quiet(&self) -> bool {
        let mut output = self.events.lock().unwrap_or_else(|e| e.into_inner());
        if !self.is_capturing()
            || !output.quiet.ready(Instant::now())
            || output.queue.iter().any(|e| {
                matches!(
                    e,
                    ContinuousEvent::Transcript { .. }
                        | ContinuousEvent::Continuation { .. }
                        | ContinuousEvent::State(VoiceState::Speaking | VoiceState::Transcribing)
                )
            })
        {
            return false;
        }
        output.quiet = QuietWindow::default();
        if !self.suppressed.swap(true, Ordering::SeqCst) {
            self.epoch.fetch_add(1, Ordering::SeqCst);
        }
        true
    }
    /// Suppress capture for a ready reply even when continuous ambient noise
    /// prevents a quiet window, as long as no accepted request is queued.
    pub fn suppress_for_playback(&self) -> bool {
        let mut output = self.events.lock().unwrap_or_else(|e| e.into_inner());
        if !self.is_capturing()
            || output.queue.iter().any(|e| {
                matches!(
                    e,
                    ContinuousEvent::Transcript { .. } | ContinuousEvent::Continuation { .. }
                )
            })
        {
            return false;
        }
        output.quiet = QuietWindow::default();
        if !self.suppressed.swap(true, Ordering::SeqCst) {
            self.epoch.fetch_add(1, Ordering::SeqCst);
        }
        true
    }
    pub fn is_capturing(&self) -> bool {
        self.capturing.load(Ordering::SeqCst) && !self.is_finished()
    }
    pub fn stop(&self) {
        self.cancel.store(true, Ordering::SeqCst);
        self.clear_speech_events(true, "stopped");
    }
    /// Invalidates captured and pending speech on both edges. TTS cannot turn into a request.
    pub fn set_suppressed(&self, value: bool) {
        if self.suppressed.swap(value, Ordering::SeqCst) != value {
            self.epoch.fetch_add(1, Ordering::SeqCst);
        }
        if value {
            self.level.store(0, Ordering::Relaxed);
            self.clear_speech_events(false, "suppressed");
        }
    }
    pub fn audio_level(&self) -> f32 {
        if self.cancel.load(Ordering::SeqCst)
            || self.paused.load(Ordering::SeqCst)
            || self.suppressed.load(Ordering::SeqCst)
            || self.is_finished()
        {
            0.0
        } else {
            f32::from_bits(self.level.load(Ordering::Relaxed))
        }
    }
    pub fn try_event(&self) -> Option<ContinuousEvent> {
        self.events
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .queue
            .pop_front()
    }
    pub fn event_notify(&self) -> Arc<tokio::sync::Notify> {
        self.events
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .notify
            .clone()
    }
    pub fn is_finished(&self) -> bool {
        self.worker.is_finished()
    }
}
impl Drop for ContinuousRecording {
    fn drop(&mut self) {
        self.stop();
    }
}
