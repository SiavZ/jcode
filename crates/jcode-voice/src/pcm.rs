// Purpose: Manage stoppable PCM capture and convert native callbacks into bounded mono 16 kHz chunks.
// Invariants: Drop signals cancellation without blocking the UI and backpressure fails capture instead of silently losing audio.
// Outbound module/file tree:
// crates/jcode-voice/src/pcm.rs
// ├── crates/jcode-voice/src/capture.rs
// ├── crates/jcode-voice/src/lib.rs
// ├── crates/jcode-voice/src/nari.rs
// ├── crates/jcode-voice/src/resample.rs
// ├── crates/jcode-voice/src/timing.rs
// ├── external: audio-input [runtime]
// ├── external: cpal [runtime]
// └── external: tokio [runtime]
// Inbound consuming file tree:
// crates/jcode-voice/src/pcm.rs
// ├── crates/jcode-voice/src/command_capture.rs
// ├── crates/jcode-voice/src/command_capture/tests.rs
// ├── crates/jcode-voice/src/continuous/transport.rs
// ├── crates/jcode-voice/src/continuous_capture_loop.rs
// ├── crates/jcode-voice/src/lib.rs
// ├── crates/jcode-voice/src/streaming_capture.rs
// ├── crates/jcode-voice/src/streaming_capture/tests.rs
// └── crates/jcode-voice/src/streaming_capture/tests/fixtures.rs
#[cfg(feature = "voice-capture")]
use super::resample::Resampler;
use super::*;
#[cfg(feature = "voice-capture")]
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
#[cfg(feature = "voice-capture")]
use std::sync::Mutex;
use std::{
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicU32, Ordering},
        mpsc,
    },
    thread,
};

/// Mono 16k PCM capture. Stop is a signal, EOF follows buffered chunks.
/// Dropping an unfinished handle cancels, never blocks the UI on native teardown.
pub struct PcmRecording {
    pub(super) level: Arc<AtomicU32>,
    pub(super) stop: Arc<AtomicBool>,
    pub(super) cancel: Arc<AtomicBool>,
    pub(super) worker: Option<thread::JoinHandle<Result<(), VoiceError>>>,
}
#[cfg(feature = "voice-capture")]
impl MicrophoneRecording {
    /// Blocking setup, call off the UI thread and only after explicit user consent.
    pub fn start_pcm_cancellable(
        cancel: Arc<AtomicBool>,
    ) -> Result<(PcmRecording, tokio::sync::mpsc::Receiver<Vec<i16>>), VoiceError> {
        PcmRecording::start(cancel)
    }
}
impl PcmRecording {
    #[cfg(feature = "voice-capture")]
    pub(super) fn start(
        cancel: Arc<AtomicBool>,
    ) -> Result<(Self, tokio::sync::mpsc::Receiver<Vec<i16>>), VoiceError> {
        Self::start_worker(cancel, capture)
    }
    /// Shared setup: `body` owns the device on a dedicated thread, sends PCM on
    /// the channel, reports readiness once, and returns after stop or cancel.
    pub(super) fn start_worker(
        cancel: Arc<AtomicBool>,
        body: impl FnOnce(
            tokio::sync::mpsc::Sender<Vec<i16>>,
            &mpsc::SyncSender<Result<(), VoiceError>>,
            Arc<AtomicBool>,
            Arc<AtomicBool>,
            Arc<AtomicU32>,
        ) -> Result<(), VoiceError>
        + Send
        + 'static,
    ) -> Result<(Self, tokio::sync::mpsc::Receiver<Vec<i16>>), VoiceError> {
        if cancel.load(Ordering::SeqCst) {
            return Err(VoiceError::Cancelled);
        }
        let (tx, rx) = super::nari::capture_pcm_channel();
        let (ready, started) = mpsc::sync_channel(1);
        let stop = Arc::new(AtomicBool::new(false));
        let level = Arc::new(AtomicU32::new(0));
        let worker_level = level.clone();
        let (c, s) = (cancel.clone(), stop.clone());
        let worker = thread::Builder::new()
            .name("voice-pcm".into())
            .spawn(move || {
                let result = body(tx, &ready, c, s, worker_level);
                if let Err(e) = &result
                    && ready.try_send(Err(e.clone())).is_err()
                {
                    eprintln!("Voice setup error could not reach the startup receiver: {e}");
                }
                result
            })
            .map_err(|_| VoiceError::CaptureFailed)?;
        let started = wait_started(&started, &cancel);
        super::timing::mark("pcm start returned");
        match started {
            Ok(Ok(())) => Ok((
                Self {
                    level,
                    stop,
                    cancel,
                    worker: Some(worker),
                },
                rx,
            )),
            Ok(Err(e)) => Err(e),
            _ => Err(VoiceError::CaptureFailed),
        }
    }
    pub fn stop(&self) {
        self.stop_handle().stop();
    }
    /// Cloneable release signal that wakes the capture thread immediately.
    pub(super) fn stop_handle(&self) -> StopHandle {
        StopHandle {
            flag: self.stop.clone(),
            thread: self.worker.as_ref().map(|w| w.thread().clone()),
        }
    }
    pub fn is_finished(&self) -> bool {
        self.worker.as_ref().is_none_or(|w| w.is_finished())
    }
    /// Join off the UI thread to observe device/backpressure failures after EOF.
    pub fn finish(mut self) -> Result<(), VoiceError> {
        self.stop();
        self.worker
            .take()
            .ok_or(VoiceError::CaptureFailed)?
            .join()
            .map_err(|_| VoiceError::CaptureFailed)?
    }
}
impl Drop for PcmRecording {
    fn drop(&mut self) {
        if self.worker.as_ref().is_some_and(|w| !w.is_finished()) {
            self.cancel.store(true, Ordering::SeqCst);
        }
        self.stop();
    }
}
#[derive(Clone)]
pub(super) struct StopHandle {
    flag: Arc<AtomicBool>,
    thread: Option<thread::Thread>,
}
impl StopHandle {
    pub(super) fn stop(&self) {
        self.flag.store(true, Ordering::SeqCst);
        // The capture loop parks between checks. Waking it here makes release
        // take effect now rather than on the next poll.
        if let Some(thread) = &self.thread {
            thread.unpark();
        }
    }
}
fn wait_started(
    ready: &mpsc::Receiver<Result<(), VoiceError>>,
    cancel: &AtomicBool,
) -> Result<Result<(), VoiceError>, mpsc::RecvError> {
    let deadline = std::time::Instant::now() + Duration::from_secs(30);
    loop {
        if cancel.load(Ordering::SeqCst) {
            return Ok(Err(VoiceError::Cancelled));
        }
        if std::time::Instant::now() >= deadline {
            cancel.store(true, Ordering::SeqCst);
            return Ok(Err(VoiceError::Timeout));
        }
        match ready.recv_timeout(Duration::from_millis(20)) {
            Ok(result) => return Ok(result),
            Err(mpsc::RecvTimeoutError::Timeout) => {}
            Err(mpsc::RecvTimeoutError::Disconnected) => return Err(mpsc::RecvError),
        }
    }
}

#[cfg(feature = "voice-capture")]
pub(super) struct Chunker {
    pub(super) level: Arc<AtomicU32>,
    pub(super) resampler: Resampler,
    pub(super) chunk: Vec<i16>,
    pub(super) tx: tokio::sync::mpsc::Sender<Vec<i16>>,
    pub(super) failed: bool,
    pub(super) samples: usize,
    pub(super) first_callback: bool,
    pub(super) first_voice: bool,
}
#[cfg(feature = "voice-capture")]
impl Chunker {
    pub(super) fn push<T>(&mut self, data: &[T], channels: usize)
    where
        T: cpal::SizedSample,
        f32: cpal::FromSample<T>,
    {
        if self.failed {
            return;
        }
        if !self.first_callback {
            self.first_callback = true;
            super::timing::mark("first microphone callback");
        }
        let mut energy = 0.0f64;
        let mut frames = 0usize;
        for frame in data.chunks_exact(channels) {
            if self.samples >= 16000 * MAX_RECORDING_DURATION.as_secs() as usize {
                break;
            }
            let mono = frame
                .iter()
                .map(|s| {
                    let sample = <f32 as cpal::FromSample<T>>::from_sample_(*s);
                    if sample.is_finite() {
                        sample.clamp(-1.0, 1.0)
                    } else {
                        0.0
                    }
                })
                .sum::<f32>()
                / channels as f32;
            energy += f64::from(mono).powi(2);
            frames += 1;
            let before = self.chunk.len();
            self.resampler.push(mono, &mut self.chunk);
            // Upsampling can emit two output samples for one native frame.
            // Clamp this final frame as well as the filter tail.
            let remaining = 16000 * MAX_RECORDING_DURATION.as_secs() as usize - self.samples;
            self.chunk.truncate(before + remaining);
            self.samples += self.chunk.len() - before;
            if self.chunk.len() >= 1600 {
                self.flush();
                if self.failed {
                    break;
                }
            }
        }
        let rms = if frames == 0 {
            0.0
        } else {
            (energy / frames as f64).sqrt() as f32
        };
        if !self.first_voice && rms > 0.02 {
            self.first_voice = true;
            super::timing::mark("first audible input (rms > 0.02)");
        }
        self.level
            .store(rms.clamp(0.0, 1.0).to_bits(), Ordering::Relaxed);
    }
    pub(super) fn finish(&mut self, limit: usize) {
        let remaining = limit.saturating_sub(self.samples);
        let before = self.chunk.len();
        self.resampler.finish(&mut self.chunk);
        self.chunk.truncate(before + remaining);
        self.flush();
    }
    fn flush(&mut self) {
        if self.chunk.is_empty() {
            return;
        }
        let chunk = std::mem::replace(&mut self.chunk, Vec::with_capacity(1602));
        // Never block an audio callback. Fail closed rather than silently lose audio.
        if self.tx.try_send(chunk).is_err() {
            self.failed = true;
        }
    }
}
#[cfg(feature = "voice-capture")]
fn build<T>(
    device: &cpal::Device,
    config: &cpal::StreamConfig,
    state: Arc<Mutex<Chunker>>,
) -> Result<cpal::Stream, VoiceError>
where
    T: cpal::SizedSample,
    f32: cpal::FromSample<T>,
{
    let errors = state.clone();
    let channels = config.channels as usize;
    device
        .build_input_stream(
            config,
            move |data: &[T], _| {
                if let Ok(mut state) = state.lock() {
                    state.push(data, channels);
                }
            },
            move |_| {
                if let Ok(mut state) = errors.lock() {
                    state.failed = true;
                }
            },
            None,
        )
        .map_err(|_| VoiceError::MicrophoneUnavailable)
}
#[cfg(feature = "voice-capture")]
fn capture(
    tx: tokio::sync::mpsc::Sender<Vec<i16>>,
    ready: &mpsc::SyncSender<Result<(), VoiceError>>,
    cancel: Arc<AtomicBool>,
    stop: Arc<AtomicBool>,
    level: Arc<AtomicU32>,
) -> Result<(), VoiceError> {
    // Declared before the stream so teardown completes before the final reset.
    struct ResetLevel(Arc<AtomicU32>);
    impl Drop for ResetLevel {
        fn drop(&mut self) {
            self.0.store(0, Ordering::Relaxed);
        }
    }
    let _reset_level = ResetLevel(level.clone());
    if cancel.load(Ordering::SeqCst) {
        return Err(VoiceError::Cancelled);
    }
    super::timing::mark("capture thread started");
    let device = cpal::default_host()
        .default_input_device()
        .ok_or(VoiceError::MicrophoneUnavailable)?;
    let supported = device
        .default_input_config()
        .map_err(|_| VoiceError::MicrophoneUnavailable)?;
    super::timing::mark("microphone device opened");
    let format = supported.sample_format();
    let config: cpal::StreamConfig = supported.into();
    if config.channels == 0 {
        return Err(VoiceError::MicrophoneUnavailable);
    }
    let state = Arc::new(Mutex::new(Chunker {
        level,
        resampler: Resampler::new(config.sample_rate.0)?,
        chunk: Vec::with_capacity(1602),
        tx,
        failed: false,
        samples: 0,
        first_callback: false,
        first_voice: false,
    }));
    macro_rules! build {
        ($t:ty) => {
            build::<$t>(&device, &config, state.clone())?
        };
    }
    let stream = match format {
        cpal::SampleFormat::I8 => build!(i8),
        cpal::SampleFormat::I16 => build!(i16),
        cpal::SampleFormat::I32 => build!(i32),
        cpal::SampleFormat::I64 => build!(i64),
        cpal::SampleFormat::U8 => build!(u8),
        cpal::SampleFormat::U16 => build!(u16),
        cpal::SampleFormat::U32 => build!(u32),
        cpal::SampleFormat::U64 => build!(u64),
        cpal::SampleFormat::F32 => build!(f32),
        cpal::SampleFormat::F64 => build!(f64),
        _ => return Err(VoiceError::MicrophoneUnavailable),
    };
    if cancel.load(Ordering::SeqCst) {
        return Err(VoiceError::Cancelled);
    }
    super::timing::mark("input stream built");
    stream
        .play()
        .map_err(|_| VoiceError::MicrophoneUnavailable)?;
    super::timing::mark("input stream playing");
    // PipeWire can take hundreds of ms to deliver the first buffer after a cold
    // start. Report ready only once audio flows, so the recording indicator never
    // precedes capture. Bounded so a quiet device still starts.
    let first_audio_deadline = std::time::Instant::now() + Duration::from_millis(1500);
    loop {
        if cancel.load(Ordering::SeqCst) {
            return Err(VoiceError::Cancelled);
        }
        let state = state.lock().map_err(|_| VoiceError::CaptureFailed)?;
        if state.failed {
            return Err(VoiceError::CaptureFailed);
        }
        if state.first_callback || std::time::Instant::now() >= first_audio_deadline {
            break;
        }
        drop(state);
        thread::sleep(Duration::from_millis(2));
    }
    super::timing::mark("capture signalled ready");
    ready.send(Ok(())).map_err(|_| VoiceError::Cancelled)?;
    let deadline = std::time::Instant::now() + MAX_RECORDING_DURATION;
    loop {
        if cancel.load(Ordering::SeqCst) {
            return Err(VoiceError::Cancelled);
        }
        if stop.load(Ordering::SeqCst) || std::time::Instant::now() >= deadline {
            break;
        }
        {
            let state = state.lock().map_err(|_| VoiceError::CaptureFailed)?;
            if state.failed {
                return Err(VoiceError::CaptureFailed);
            }
            if state.samples >= 16000 * MAX_RECORDING_DURATION.as_secs() as usize {
                break;
            }
        }
        // Parked, not slept: stop() unparks so release is seen immediately.
        thread::park_timeout(Duration::from_millis(10));
    }
    super::timing::mark("capture saw stop");
    drop(stream);
    super::timing::mark("input stream dropped");
    let mut state = state.lock().map_err(|_| VoiceError::CaptureFailed)?;
    state.finish(16000 * MAX_RECORDING_DURATION.as_secs() as usize);
    super::timing::mark("capture flushed tail");
    if state.failed {
        Err(VoiceError::CaptureFailed)
    } else {
        Ok(())
    }
}
