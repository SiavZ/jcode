// Purpose: Coordinate capture startup, Nari negotiation and event delivery on a dedicated worker.
// Invariants: Return promptly, preserve queued lifecycle events and distinguish graceful stop from cancellation.
// Outbound module/file tree:
// crates/jcode-voice/src/streaming_capture.rs
// ├── crates/jcode-voice/src/command_capture.rs
// ├── crates/jcode-voice/src/lib.rs
// ├── crates/jcode-voice/src/nari.rs
// ├── crates/jcode-voice/src/pcm.rs
// ├── crates/jcode-voice/src/resample.rs
// ├── crates/jcode-voice/src/streaming_capture/tests.rs
// ├── crates/jcode-voice/src/timing.rs
// └── external: tokio [runtime]
// Inbound consuming file tree:
// crates/jcode-voice/src/streaming_capture.rs
// ├── crates/jcode-voice/examples/voice_recorder.rs
// ├── crates/jcode-voice/examples/voice_startup_profile.rs
// ├── crates/jcode-voice/src/lib.rs
// ├── crates/jcode-voice/src/streaming_capture/tests.rs
// └── crates/jcode-voice/src/streaming_capture/tests/fixtures.rs
//! Dedicated-thread streaming capture and the nonblocking push-to-talk handle.
//! Native (cpal) capture needs the `voice-capture` feature. External recorder
//! capture (`super::command_capture`) works in every build.
use super::pcm::StopHandle;
use super::*;
#[cfg(all(test, feature = "voice-capture"))]
use super::{pcm::Chunker, resample::Resampler};
#[cfg(test)]
use std::sync::mpsc;
use std::{
    collections::VecDeque,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicU32, Ordering},
    },
    thread,
};

#[derive(Default)]
struct Events {
    queue: VecDeque<NariEvent>,
    finished: bool,
    ready: Arc<tokio::sync::Notify>,
}
impl Events {
    fn lock(events: &Mutex<Self>) -> std::sync::MutexGuard<'_, Self> {
        events.lock().unwrap_or_else(|poisoned| {
            eprintln!("Voice event state was poisoned, recovering pending events and wakeup");
            // Queue and Notify remain structurally valid after interrupted mutation.
            events.clear_poison();
            poisoned.into_inner()
        })
    }

    fn push(&mut self, event: NariEvent) {
        // Stores a permit when nobody waits, so a wakeup is never lost.
        self.ready.notify_one();
        if matches!(event, NariEvent::Finished(_)) {
            self.finished = true;
        }
        // A slow UI needs only the latest full revision. Started and Finished survive.
        if matches!(event, NariEvent::Transcript(_)) {
            self.queue
                .retain(|e| !matches!(e, NariEvent::Transcript(_)));
        }
        self.queue.push_back(event);
    }
}
/// Unified network + microphone operation. Construction, every handle method
/// and Drop are nonblocking, so a push-to-talk UI can show recording at the
/// press. The microphone opens and the provider handshake runs concurrently in
/// the background. PCM is buffered until session.configured, so speech during
/// setup is kept. Setup failures arrive as `NariEvent::Finished(Err(_))`.
pub struct NariRecording {
    cancel: Arc<AtomicBool>,
    stop: Arc<AtomicBool>,
    events: Arc<Mutex<Events>>,
    worker: thread::JoinHandle<()>,
    // Set once the native stream exists. Reads zero until then.
    level: Arc<std::sync::OnceLock<Arc<AtomicU32>>>,
    // Microphone release signal once capture exists. The mutex orders it
    // against stop() so a release during setup is never lost.
    mic_stop: Arc<Mutex<Option<StopHandle>>>,
}
impl NariRecording {
    /// Native microphone capture. Requires the `voice-capture` feature.
    #[cfg(feature = "voice-capture")]
    pub fn start_cancellable(cancel: Arc<AtomicBool>, key: &str) -> Result<Self, VoiceError> {
        Self::start_with(
            cancel,
            key,
            super::nari::URL,
            MicrophoneRecording::start_pcm_cancellable,
        )
    }
    /// Capture through external recorder processes, tried in order until one
    /// delivers audio. Works without the `voice-capture` feature.
    pub fn start_with_recorders(
        cancel: Arc<AtomicBool>,
        key: &str,
        recorders: Vec<super::RecorderCommand>,
    ) -> Result<Self, VoiceError> {
        if recorders.is_empty() {
            return Err(VoiceError::MicrophoneUnavailable);
        }
        Self::start_with(cancel, key, super::nari::URL, move |c| {
            super::command_capture::start_pcm(c, recorders)
        })
    }
    /// Push-to-talk for terminal clients. A configured `recorder` command wins.
    /// Otherwise native capture is used when compiled in, else the first
    /// working external recorder found on `PATH`.
    pub fn start_auto(
        cancel: Arc<AtomicBool>,
        key: &str,
        recorder: &str,
    ) -> Result<Self, VoiceError> {
        let custom = recorder.trim();
        #[cfg(feature = "voice-capture")]
        if custom.is_empty() {
            return Self::start_cancellable(cancel, key);
        }
        Self::start_with_recorders(cancel, key, super::detect_recorders(custom))
    }
    fn start_with(
        cancel: Arc<AtomicBool>,
        key: &str,
        url: &str,
        factory: impl FnOnce(
            Arc<AtomicBool>,
        ) -> Result<
            (PcmRecording, tokio::sync::mpsc::Receiver<Vec<i16>>),
            VoiceError,
        > + Send
        + 'static,
    ) -> Result<Self, VoiceError> {
        if cancel.load(Ordering::SeqCst) {
            return Err(VoiceError::Cancelled);
        }
        let url = url.to_owned();
        let key = key.to_owned();
        let events = Arc::new(Mutex::new(Events::default()));
        let stop = Arc::new(AtomicBool::new(false));
        let level = Arc::new(std::sync::OnceLock::new());
        let mic_stop = Arc::new(Mutex::new(None::<StopHandle>));
        let (c, s, e, l) = (cancel.clone(), stop.clone(), events.clone(), level.clone());
        let m = mic_stop.clone();
        let worker = thread::Builder::new()
            .name("voice-nari".into())
            .spawn(move || {
                let result = (|| {
                    // Two workers so the provider handshake (native root loading
                    // and TLS setup are CPU-bound) never delays mic readiness.
                    let runtime = tokio::runtime::Builder::new_multi_thread()
                        .worker_threads(2)
                        .thread_name("voice-nari-rt")
                        .enable_all()
                        .build()
                        .map_err(|_| VoiceError::CaptureFailed)?;
                    let result = runtime.block_on(async {
                        super::timing::mark("nari worker started");
                        // The press is the consent to record. Open the microphone
                        // while the provider handshake is in flight and buffer PCM
                        // until it is configured, so the first words are never lost.
                        let connect = tokio::spawn({
                            let c = c.clone();
                            async move { NariSession::connect_to(&url, &key, c).await }
                        });
                        let setup_cancel = Arc::new(AtomicBool::new(false));
                        let factory_cancel = setup_cancel.clone();
                        let (mic, pcm) = tokio::select! {
                            biased;
                            _ = super::nari::cancelled(&c) => { setup_cancel.store(true, Ordering::SeqCst); return Err(VoiceError::Cancelled); },
                            result = tokio::task::spawn_blocking(move || factory(factory_cancel)) => result.map_err(|_|VoiceError::CaptureFailed)??,
                        };
                        l.set(mic.level.clone()).map_err(|_| VoiceError::CaptureFailed)?;
                        super::timing::mark("microphone capturing");
                        // Release reaches the microphone directly, even while still
                        // connecting. Buffered audio then drains and commits once
                        // the session is up.
                        {
                            let mut slot = m.lock().map_err(|_| VoiceError::CaptureFailed)?;
                            let handle = mic.stop_handle();
                            if s.load(Ordering::SeqCst) {
                                handle.stop();
                            }
                            *slot = Some(handle);
                        }
                        // Dropping `mic` on failure cancels the unfinished capture.
                        let session = connect.await.map_err(|_| VoiceError::CaptureFailed)??;
                        let stream = session.run(pcm, |event| {
                            if !matches!(event, NariEvent::Finished(_)) {
                                Events::lock(&e).push(event);
                            }
                        });
                        let result = stream.await;
                        super::timing::mark("nari stream finished");
                        mic.stop();
                        // Native stream is owned by its capture thread, never the UI.
                        let capture = mic.finish();
                        super::timing::mark("capture joined");
                        match (result, capture) {
                            (Err(err), _) => Err(err),
                            (Ok(_), Err(err)) => Err(err),
                            (Ok(text), Ok(())) => Ok(text),
                        }
                    });
                    runtime.shutdown_background();
                    super::timing::mark("runtime shut down");
                    result
                })();
                Events::lock(&e).push(NariEvent::Finished(result));
                super::timing::mark("finished event published");
            })
            .map_err(|_| VoiceError::CaptureFailed)?;
        Ok(Self {
            cancel,
            stop,
            events,
            worker,
            level,
            mic_stop,
        })
    }
    pub fn stop(&self) {
        let slot = self.mic_stop.lock();
        self.stop.store(true, Ordering::SeqCst);
        if let Ok(slot) = slot
            && let Some(mic) = slot.as_ref()
        {
            mic.stop();
        }
    }
    /// Resolves when an event may be available (or immediately if one arrived
    /// since the last wait). Lets a UI react to the final transcript at once
    /// instead of on its next poll. Executor-agnostic and `'static`.
    pub fn event_ready(&self) -> impl std::future::Future<Output = ()> + Send + 'static + use<> {
        let ready = self.event_notify();
        async move { ready.notified().await }
    }
    /// Shared wakeup behind [`Self::event_ready`], for a long-lived waker task
    /// that does not hold the recording itself. Stores a permit when nobody
    /// waits, so an event is never missed.
    pub fn event_notify(&self) -> Arc<tokio::sync::Notify> {
        Events::lock(&self.events).ready.clone()
    }
    /// Latest microphone callback's linear RMS of the downmixed mono signal,
    /// before resampling, normalized to `0.0..=1.0` (not decibels).
    /// Silence is zero. No smoothing or artificial animation is applied.
    /// Returns zero after stop, cancellation, or completion. Polling is lock-free
    /// and does not consume events or audio. Requires the `voice-capture` feature.
    pub fn audio_level(&self) -> f32 {
        if self.stop.load(Ordering::SeqCst)
            || self.cancel.load(Ordering::SeqCst)
            || self.is_finished()
        {
            return 0.0;
        }
        self.level
            .get()
            .map_or(0.0, |level| f32::from_bits(level.load(Ordering::Relaxed)))
    }
    pub fn try_event(&self) -> Option<NariEvent> {
        Events::lock(&self.events).queue.pop_front()
    }
    pub fn is_finished(&self) -> bool {
        self.worker.is_finished()
    }
}
impl Drop for NariRecording {
    fn drop(&mut self) {
        if !self.events.lock().is_ok_and(|events| events.finished) && !self.worker.is_finished() {
            self.cancel.store(true, Ordering::SeqCst);
        }
        self.stop();
    }
}

#[cfg(test)]
mod tests;
