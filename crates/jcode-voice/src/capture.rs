// Purpose: Run explicitly requested CPAL recording on a worker and downmix captured samples into a WAV.
// Invariants: Respect duration and byte caps and join the worker on stop or cancellation.
// Outbound module/file tree:
// crates/jcode-voice/src/capture.rs
// ├── crates/jcode-voice/src/lib.rs
// ├── external: audio-input [runtime]
// └── external: cpal [runtime]
// Inbound consuming file tree:
// crates/jcode-voice/src/capture.rs
// ├── crates/jcode-voice/src/continuous/transport.rs
// ├── crates/jcode-voice/src/lib.rs
// └── crates/jcode-voice/src/pcm.rs
use super::*;
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicBool, Ordering},
    mpsc,
};

enum Command {
    Stop,
    Cancel,
}
/// Owns a native microphone stream on a dedicated thread. No temporary files.
/// Start only on explicit user interaction. Stop, cancel, drop, device failure,
/// the byte cap, or the five-minute deadline releases the microphone.
pub struct MicrophoneRecording {
    command: mpsc::Sender<Command>,
    cancel: Arc<AtomicBool>,
    worker: Option<std::thread::JoinHandle<Result<Vec<u8>, VoiceError>>>,
}
impl MicrophoneRecording {
    pub fn start() -> Result<Self, VoiceError> {
        Self::start_cancellable(Arc::new(AtomicBool::new(false)))
    }
    /// Set `cancel` to true when the initiating UI action becomes stale.
    /// This is checked after native permission/setup calls before starting input.
    /// Run this blocking constructor off the UI thread.
    pub fn start_cancellable(cancel: Arc<AtomicBool>) -> Result<Self, VoiceError> {
        if cancel.load(Ordering::SeqCst) {
            return Err(VoiceError::Cancelled);
        }
        let worker_cancel = cancel.clone();
        let (command, rx) = mpsc::channel();
        let (ready, started) = mpsc::sync_channel(1);
        let worker = std::thread::spawn(move || {
            let result = run(rx, &ready, worker_cancel);
            // If setup failed, return a redacted setup error to start().
            if let Err(error) = &result
                && ready.try_send(Err(error.clone())).is_err()
            {
                eprintln!("Microphone setup error could not reach the startup receiver: {error}");
            }
            result
        });
        match started.recv() {
            Ok(Ok(())) => Ok(Self {
                command,
                cancel,
                worker: Some(worker),
            }),
            Ok(Err(error)) => {
                if worker.join().is_err() {
                    return Err(VoiceError::CaptureFailed);
                }
                Err(error)
            }
            _ => {
                if worker.join().is_err() {
                    return Err(VoiceError::CaptureFailed);
                }
                Err(VoiceError::MicrophoneUnavailable)
            }
        }
    }
    pub fn is_finished(&self) -> bool {
        self.worker
            .as_ref()
            .is_none_or(|worker| worker.is_finished())
    }
    /// Finish capture and return its WAV without cancelling the caller's
    /// shared operation token. Any cancellation already requested is preserved.
    pub fn stop(mut self) -> Result<Vec<u8>, VoiceError> {
        if self.command.send(Command::Stop).is_err() {
            eprintln!("Microphone worker already stopped before the stop request");
        }
        self.worker
            .take()
            .ok_or(VoiceError::CaptureFailed)?
            .join()
            .map_err(|_| VoiceError::CaptureFailed)?
    }
    pub fn cancel(self) {
        drop(self);
    }
}
impl Drop for MicrophoneRecording {
    fn drop(&mut self) {
        // stop() takes and joins the worker itself. Its consumed handle must
        // not cancel the shared recording/transcription operation afterward.
        if let Some(worker) = self.worker.take() {
            self.cancel.store(true, Ordering::SeqCst);
            if self.command.send(Command::Cancel).is_err() {
                eprintln!("Microphone worker already stopped before cancellation");
            }
            match worker.join() {
                Ok(Ok(_)) | Ok(Err(VoiceError::Cancelled)) => {}
                Ok(Err(error)) => eprintln!("Microphone worker failed during cleanup: {error}"),
                Err(_) => eprintln!("Microphone worker panicked during cleanup"),
            }
        }
    }
}

struct Buffer {
    samples: Vec<i16>,
    failed: bool,
    full: bool,
}
fn run(
    command: mpsc::Receiver<Command>,
    ready: &mpsc::SyncSender<Result<(), VoiceError>>,
    cancelled: Arc<AtomicBool>,
) -> Result<Vec<u8>, VoiceError> {
    if cancelled.load(Ordering::SeqCst) {
        return Err(VoiceError::Cancelled);
    }
    let device = cpal::default_host()
        .default_input_device()
        .ok_or(VoiceError::MicrophoneUnavailable)?;
    let supported = device
        .default_input_config()
        .map_err(|_| VoiceError::MicrophoneUnavailable)?;
    let format = supported.sample_format();
    let config: cpal::StreamConfig = supported.into();
    let rate = config.sample_rate.0;
    if config.channels == 0 || !(8000..=192000).contains(&rate) {
        return Err(VoiceError::MicrophoneUnavailable);
    }
    let max_samples =
        ((rate as u64 * MAX_RECORDING_DURATION.as_secs()) as usize).min((MAX_AUDIO_BYTES - 44) / 2);
    let buffer = Arc::new(Mutex::new(Buffer {
        samples: Vec::with_capacity(max_samples),
        failed: false,
        full: false,
    }));
    macro_rules! build {
        ($ty:ty) => {
            build::<$ty>(&device, &config, buffer.clone(), max_samples)?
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
    if cancelled.load(Ordering::SeqCst) {
        return Err(VoiceError::Cancelled);
    }
    stream
        .play()
        .map_err(|_| VoiceError::MicrophoneUnavailable)?;
    if cancelled.load(Ordering::SeqCst) {
        return Err(VoiceError::Cancelled);
    }
    let deadline = std::time::Instant::now() + MAX_RECORDING_DURATION;
    ready.send(Ok(())).map_err(|_| VoiceError::Cancelled)?;
    let mut cancel = false;
    loop {
        if cancelled.load(Ordering::SeqCst) {
            cancel = true;
            break;
        }
        match command.recv_timeout(Duration::from_millis(20)) {
            Ok(Command::Stop) => break,
            Ok(Command::Cancel) | Err(mpsc::RecvTimeoutError::Disconnected) => {
                cancel = true;
                break;
            }
            Err(mpsc::RecvTimeoutError::Timeout) => {}
        }
        let state = buffer.lock().map_err(|_| VoiceError::CaptureFailed)?;
        if state.failed || state.full || std::time::Instant::now() >= deadline {
            break;
        }
    }
    drop(stream);
    let state = buffer.lock().map_err(|_| VoiceError::CaptureFailed)?;
    if cancel || cancelled.load(Ordering::SeqCst) {
        return Err(VoiceError::Cancelled);
    }
    if state.failed {
        return Err(VoiceError::CaptureFailed);
    }
    encode_wav(&state.samples, rate)
}

fn append_samples<T>(state: &mut Buffer, data: &[T], channels: usize, max_samples: usize)
where
    T: cpal::SizedSample,
    f32: cpal::FromSample<T>,
{
    for frame in data.chunks_exact(channels) {
        if state.samples.len() == max_samples {
            break;
        }
        let mono = frame
            .iter()
            .map(|sample| <f32 as cpal::FromSample<T>>::from_sample_(*sample))
            .sum::<f32>()
            / channels as f32;
        state
            .samples
            .push((mono.clamp(-1.0, 1.0) * i16::MAX as f32).round() as i16);
    }
    state.full = state.samples.len() == max_samples;
}

fn build<T>(
    device: &cpal::Device,
    config: &cpal::StreamConfig,
    buffer: Arc<Mutex<Buffer>>,
    max_samples: usize,
) -> Result<cpal::Stream, VoiceError>
where
    T: cpal::SizedSample,
    f32: cpal::FromSample<T>,
{
    let errors = buffer.clone();
    let channels = config.channels as usize;
    device
        .build_input_stream(
            config,
            move |data: &[T], _| {
                let Ok(mut state) = buffer.lock() else { return };
                append_samples(&mut state, data, channels, max_samples);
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn downmix_and_cap_without_microphone_access() {
        let mut state = Buffer {
            samples: Vec::new(),
            full: false,
            failed: false,
        };
        append_samples(&mut state, &[1.0f32, -1.0, 0.5, 0.5, 1.0, 1.0], 2, 2);
        assert_eq!(state.samples, [0, 16384]);
        assert!(state.full);
        append_samples(&mut state, &[1.0f32, 1.0], 2, 2);
        assert_eq!(state.samples.len(), 2);
    }

    fn fake_recording(
        expect_stop: bool,
    ) -> (MicrophoneRecording, Arc<std::sync::atomic::AtomicBool>) {
        let completed = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let observed = completed.clone();
        let (command, rx) = mpsc::channel();
        let worker = std::thread::spawn(move || {
            let result = match (
                rx.recv_timeout(Duration::from_secs(1)).unwrap(),
                expect_stop,
            ) {
                (Command::Stop, true) => Ok(vec![42]),
                (Command::Cancel, false) => Ok(Vec::new()),
                _ => panic!("wrong capture command"),
            };
            observed.store(true, std::sync::atomic::Ordering::SeqCst);
            result
        });
        (
            MicrophoneRecording {
                command,
                cancel: Arc::new(AtomicBool::new(false)),
                worker: Some(worker),
            },
            completed,
        )
    }

    #[test]
    fn cancelled_start_never_opens_a_device() {
        assert!(matches!(
            MicrophoneRecording::start_cancellable(Arc::new(AtomicBool::new(true))),
            Err(VoiceError::Cancelled)
        ));
    }

    #[test]
    fn stop_joins_and_returns_audio() {
        let (recording, completed) = fake_recording(true);
        let cancel = recording.cancel.clone();
        assert_eq!(recording.stop().unwrap(), [42]);
        assert!(completed.load(Ordering::SeqCst));
        assert!(
            !cancel.load(Ordering::SeqCst),
            "successful stop must allow transcription"
        );
    }

    #[test]
    fn cancel_and_drop_signal_worker_and_join() {
        // Dedicated fake worker checks the command without opening a device.
        let (recording, completed) = fake_recording(false);
        let cancel = recording.cancel.clone();
        recording.cancel();
        assert!(cancel.load(Ordering::SeqCst));
        assert!(completed.load(std::sync::atomic::Ordering::SeqCst));
        let (recording, completed) = fake_recording(false);
        let cancel = recording.cancel.clone();
        drop(recording);
        assert!(cancel.load(Ordering::SeqCst));
        assert!(completed.load(std::sync::atomic::Ordering::SeqCst));
    }
}
