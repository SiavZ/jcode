// Purpose: Select a capture source, manage an optional warm Nari connection and forward utterance audio.
// Invariants: Bound idle and retry intervals, stop on cancellation and propagate permanent setup failures.
// Outbound module/file tree:
// crates/jcode-voice/src/continuous/transport.rs
// ├── crates/jcode-voice/src/capture.rs
// ├── crates/jcode-voice/src/command_capture.rs
// ├── crates/jcode-voice/src/lib.rs
// ├── crates/jcode-voice/src/nari.rs
// ├── crates/jcode-voice/src/pcm.rs
// ├── crates/jcode-voice/src/timing.rs
// └── external: tokio [runtime]
// Inbound consuming file tree:
// crates/jcode-voice/src/continuous/transport.rs
// ├── crates/jcode-voice/src/continuous.rs
// ├── crates/jcode-voice/src/continuous/tests/capture.rs
// ├── crates/jcode-voice/src/continuous_capture_loop.rs
// └── crates/jcode-voice/src/continuous_tests.rs
use super::*;
pub(super) async fn open_capture(
    cancel: Arc<AtomicBool>,
    recorder: String,
) -> Result<(PcmRecording, tokio::sync::mpsc::Receiver<Vec<i16>>), VoiceError> {
    tokio::task::spawn_blocking(move || {
        #[cfg(feature = "voice-capture")]
        if recorder.trim().is_empty() {
            return crate::MicrophoneRecording::start_pcm_cancellable(cancel);
        }
        crate::command_capture::start_pcm(cancel, crate::detect_recorders(&recorder))
    })
    .await
    .map_err(|_| VoiceError::CaptureFailed)?
}
/// Nari is opened at speech onset (never for silence) and audio streams while
/// the user speaks, so the transcript is nearly final when the endpoint fires.
pub(super) async fn stream_job(
    warm: Option<tokio::task::JoinHandle<Result<NariSession, VoiceError>>>,
    key: String,
    rx: tokio::sync::mpsc::UnboundedReceiver<Vec<i16>>,
    cancel: Arc<AtomicBool>,
    mut partial: impl FnMut(String),
) -> Result<String, VoiceError> {
    let job = async {
        let session = match warm {
            Some(handle) => match handle.await {
                Ok(result) => result?,
                Err(_) => return Err(VoiceError::Network),
            },
            None => NariSession::connect(&key, cancel.clone()).await?,
        };
        crate::timing::mark("nari session ready for utterance");
        let (tx, nari_rx) = crate::nari_pcm_channel();
        let mut rx = rx;
        let forward = async move {
            while let Some(chunk) = rx.recv().await {
                for part in chunk.chunks(crate::NARI_PCM_CHUNK_SAMPLES) {
                    if tx.send(part.to_vec()).await.is_err() {
                        return;
                    }
                }
            }
        };
        let (_, result) = tokio::join!(
            forward,
            session.run(nari_rx, |event| {
                if let crate::NariEvent::Transcript(text) = event {
                    partial(text);
                }
            })
        );
        result
    };
    tokio::select! {
        biased;
        _ = crate::nari::cancelled(&cancel) => Err(VoiceError::Cancelled),
        result = job => result,
    }
}
// Retry only on fresh speech, never by replaying or recharging failed audio.
pub(super) async fn wait_for_recovery(
    cancel: &AtomicBool,
    delay: Duration,
    watch_network: bool,
    restoration: impl std::future::Future<Output = ()>,
) -> Result<(), VoiceError> {
    tokio::select! {
        biased;
        _ = crate::nari::cancelled(cancel) => Err(VoiceError::Cancelled),
        _ = tokio::time::sleep(delay) => Ok(()),
        _ = restoration, if watch_network => Ok(()),
    }
}

pub(super) fn recovery_delay(error: &VoiceError, failures: usize) -> Option<Duration> {
    let delays = match error {
        VoiceError::Http(429) => [15, 60, 60],
        VoiceError::Network | VoiceError::Timeout | VoiceError::Http(408 | 500..=599) => [2, 8, 60],
        // An unrecognized provider rejection may be configuration related.
        VoiceError::NariRejected => return [2, 8].get(failures).copied().map(Duration::from_secs),
        _ => return None,
    };
    Some(Duration::from_secs(delays[failures.min(delays.len() - 1)]))
}

/// Idle warm sessions are recycled before the provider could drop them.
pub(super) const WARM_MAX_IDLE: Duration = Duration::from_secs(50);
pub(super) struct Warm {
    handle: Option<tokio::task::JoinHandle<Result<NariSession, VoiceError>>>,
    pub(super) since: Instant,
}
impl Warm {
    pub(super) fn spawn(key: &str) -> Self {
        let key = key.to_string();
        Self {
            handle: Some(tokio::spawn(async move {
                NariSession::connect(&key, Arc::new(AtomicBool::new(false))).await
            })),
            since: Instant::now(),
        }
    }
    pub(super) fn take(
        mut self,
    ) -> Option<tokio::task::JoinHandle<Result<NariSession, VoiceError>>> {
        self.handle.take()
    }
}
impl Drop for Warm {
    fn drop(&mut self) {
        if let Some(handle) = self.handle.take() {
            handle.abort();
        }
    }
}
