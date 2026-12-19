// Purpose: Negotiate direct and relay connections and stream bounded PCM into transcript events.
// Invariants: Validate relay destinations before authentication, use bundled TLS roots and keep provider content out of errors.
// Outbound module/file tree:
// crates/jcode-voice/src/nari.rs
// ├── crates/jcode-provider-env/src/lib.rs
// ├── crates/jcode-voice/src/lib.rs
// ├── crates/jcode-voice/src/nari/prompt.rs
// ├── crates/jcode-voice/src/nari/tests.rs
// ├── crates/jcode-voice/src/nari/transcript.rs
// ├── crates/jcode-voice/src/timing.rs
// ├── external: Nari [runtime]
// ├── external: base64 [runtime]
// ├── external: futures [runtime]
// ├── external: rustls [runtime]
// ├── external: serde_json [runtime]
// ├── external: tokio [runtime]
// ├── external: tokio-tungstenite [runtime]
// └── external: webpki-roots [runtime]
// Inbound consuming file tree:
// crates/jcode-voice/src/nari.rs
// ├── crates/jcode-voice/examples/nari_pcm.rs
// ├── crates/jcode-voice/examples/voice_recorder.rs
// ├── crates/jcode-voice/examples/voice_startup_profile.rs
// ├── crates/jcode-voice/src/continuous/tests/capture.rs
// ├── crates/jcode-voice/src/continuous/tests/live.rs
// ├── crates/jcode-voice/src/continuous/transport.rs
// ├── crates/jcode-voice/src/continuous_capture_loop.rs
// ├── crates/jcode-voice/src/continuous_tests.rs
// ├── crates/jcode-voice/src/lib.rs
// ├── crates/jcode-voice/src/nari/tests.rs
// ├── crates/jcode-voice/src/nari/tests/server.rs
// ├── crates/jcode-voice/src/pcm.rs
// ├── crates/jcode-voice/src/streaming_capture.rs
// ├── crates/jcode-voice/src/streaming_capture/tests.rs
// └── crates/jcode-voice/src/streaming_capture/tests/fixtures.rs
//! Native Nari streaming. No audio, transcript, credential, or provider body is logged.
use super::{MAX_RECORDING_DURATION, MAX_RESPONSE_BYTES, VoiceError};
use base64::{Engine, engine::general_purpose::STANDARD};
use futures::{SinkExt, StreamExt};
use serde_json::{Value, json};
use std::{
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};
use tokio::{
    net::TcpStream,
    sync::mpsc,
    time::{Instant, timeout},
};
use tokio_tungstenite::{
    MaybeTlsStream, WebSocketStream,
    tungstenite::{Message, client::IntoClientRequest, protocol::WebSocketConfig},
};

pub(super) const URL: &str = "wss://api.narilabs.com/v1/realtime?intent=transcription";
mod prompt;
mod transcript;
pub use prompt::{correct_transcript, recognition_prompt};
use transcript::{END, TranscriptState, provider_error};
const IO_TIMEOUT: Duration = Duration::from_secs(15);
const FINAL_TIMEOUT: Duration = Duration::from_secs(20);
pub const NARI_PCM_CHUNK_SAMPLES: usize = 6400;
/// Published `qwen3-asr-fast` list price per input audio hour.
/// Source: <https://docs.narilabs.com/models-and-pricing> (checked 2026-09-22).
pub const NARI_USD_PER_AUDIO_HOUR: f64 = 0.12;

/// Estimated Nari transcription cost for the given streamed audio duration.
pub fn estimated_transcription_usd(audio: Duration) -> f64 {
    audio.as_secs_f64() / 3600.0 * NARI_USD_PER_AUDIO_HOUR
}

/// Full aggregate revisions, not deltas. Finished is emitted exactly once by run().
#[derive(Clone, PartialEq, Eq)]
pub enum NariEvent {
    Started,
    Transcript(String),
    Finished(Result<String, VoiceError>),
}

pub fn nari_api_key() -> Option<String> {
    jcode_provider_env::load_api_key_from_env_or_config("NARI_API_KEY", "nari.env")
        .filter(|key| !key.trim().is_empty())
}

/// Bounded mono 16 kHz PCM16 source. Drop all senders to commit and finalize.
/// Chunks must contain 1..=6400 samples. Backpressure is intentional.
pub fn nari_pcm_channel() -> (mpsc::Sender<Vec<i16>>, mpsc::Receiver<Vec<i16>>) {
    mpsc::channel(16)
}

/// Microphone-owned channel. Holds 100 ms chunks for longer than the setup
/// timeout so audio captured during the handshake is buffered, never dropped.
#[cfg(feature = "desktop-config")]
pub(super) fn capture_pcm_channel() -> (mpsc::Sender<Vec<i16>>, mpsc::Receiver<Vec<i16>>) {
    mpsc::channel((IO_TIMEOUT.as_secs() as usize + 5) * 10)
}

pub(super) async fn cancelled(cancel: &AtomicBool) {
    loop {
        if cancel.load(Ordering::SeqCst) {
            return;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

type Socket = WebSocketStream<MaybeTlsStream<TcpStream>>;

fn bundled_root_store() -> rustls::RootCertStore {
    rustls::RootCertStore {
        roots: webpki_roots::TLS_SERVER_ROOTS.to_vec(),
    }
}

/// iOS is Unix but has no OpenSSL CA bundle. rustls-native-certs 0.8 uses
/// its Unix filesystem loader there, not the Apple trust store. An explicit
/// connector also avoids Cargo feature unification selecting native roots or
/// another TLS backend. Keep rustls's default chain, time and hostname checks.
fn tls_connector() -> tokio_tungstenite::Connector {
    tokio_tungstenite::Connector::Rustls(Arc::new(
        rustls::ClientConfig::builder()
            .with_root_certificates(bundled_root_store())
            .with_no_client_auth(),
    ))
}

pub struct NariSession {
    socket: Socket,
    cancel: Arc<AtomicBool>,
}

impl NariSession {
    /// Connect to a Jcode cloud relay using a Jcode bearer, never a Nari key.
    /// The endpoint must be `wss://.../voice/realtime`, without credentials,
    /// query, or fragment. Plain WebSockets are permitted only in unit tests
    /// and only to literal loopback IP addresses.
    pub async fn connect_relay(
        url: &str,
        bearer: &str,
        cancel: Arc<AtomicBool>,
    ) -> Result<Self, VoiceError> {
        if cancel.load(Ordering::SeqCst) {
            return Err(VoiceError::Cancelled);
        }
        validate_relay_url(url)?;
        Self::connect_socket(url, bearer, 4096, &recognition_prompt(), cancel).await
    }

    /// Resolves only after the server acknowledges session.configure. No microphone access.
    pub async fn connect(key: &str, cancel: Arc<AtomicBool>) -> Result<Self, VoiceError> {
        Self::connect_to(URL, key, cancel).await
    }
    pub(super) async fn connect_to(
        url: &str,
        key: &str,
        cancel: Arc<AtomicBool>,
    ) -> Result<Self, VoiceError> {
        Self::connect_with_prompt(url, key, &recognition_prompt(), cancel).await
    }
    pub(super) async fn connect_with_prompt(
        url: &str,
        key: &str,
        prompt: &str,
        cancel: Arc<AtomicBool>,
    ) -> Result<Self, VoiceError> {
        Self::connect_socket(url, key, 1024, prompt, cancel).await
    }

    async fn connect_socket(
        url: &str,
        key: &str,
        max_bearer_bytes: usize,
        prompt: &str,
        cancel: Arc<AtomicBool>,
    ) -> Result<Self, VoiceError> {
        if cancel.load(Ordering::SeqCst) {
            return Err(VoiceError::Cancelled);
        }
        if key.is_empty()
            || key.len() > max_bearer_bytes
            || !key.bytes().all(|b| (33..=126).contains(&b))
        {
            return Err(VoiceError::NariNotConfigured);
        }
        let setup = async {
            // Standalone library callers may not have initialized TLS. Preserve
            // any installed provider, otherwise use the same one as Jcode main.
            if rustls::crypto::CryptoProvider::get_default().is_none()
                && rustls::crypto::aws_lc_rs::default_provider()
                    .install_default()
                    .is_err()
                && rustls::crypto::CryptoProvider::get_default().is_none()
            {
                return Err(VoiceError::Network);
            }
            let mut request = url.into_client_request().map_err(|_| VoiceError::Network)?;
            let mut auth = format!("Bearer {key}")
                .parse::<tokio_tungstenite::tungstenite::http::HeaderValue>()
                .map_err(|_| VoiceError::NariNotConfigured)?;
            auth.set_sensitive(true);
            request.headers_mut().insert("Authorization", auth);
            let config = WebSocketConfig {
                max_message_size: Some(MAX_RESPONSE_BYTES),
                max_frame_size: Some(MAX_RESPONSE_BYTES),
                ..Default::default()
            };
            let (mut socket, _) = tokio_tungstenite::connect_async_tls_with_config(
                request,
                Some(config),
                false,
                Some(tls_connector()),
            )
            .await
            .map_err(handshake_error)?;
            super::timing::mark("nari websocket connected");
            send(&mut socket, json!({"type":"session.configure", "session":{"model":"qwen3-asr-fast", "turn_detection":null, "language":"en", "prompt":prompt}})).await?;
            loop {
                let event = receive(&mut socket).await?;
                match event["type"].as_str() {
                    Some("session.configured") => {
                        super::timing::mark("nari session configured");
                        return Ok(socket);
                    }
                    Some("error") => return Err(provider_error(&event)),
                    _ => {}
                }
            }
        };
        let socket = tokio::select! {
            biased;
            _ = cancelled(&cancel) => return Err(VoiceError::Cancelled),
            result = timeout(IO_TIMEOUT, setup) => result.map_err(|_| VoiceError::Timeout)??,
        };
        Ok(Self { socket, cancel })
    }

    /// Stream bounded PCM from any source. Callback must be fast and nonblocking.
    /// EOF sends an explicit final commit, then waits for its acknowledgement AND
    /// every pending utterance, including duration auto-commits. Dropping this
    /// future closes the socket. Cancellation interrupts setup, reads and writes.
    pub async fn run(
        self,
        pcm: mpsc::Receiver<Vec<i16>>,
        mut event: impl FnMut(NariEvent),
    ) -> Result<String, VoiceError> {
        let cancel = self.cancel.clone();
        event(NariEvent::Started);
        let result = tokio::select! {
            biased;
            _ = cancelled(&cancel) => Err(VoiceError::Cancelled),
            result = self.run_inner(pcm, &mut event) => result,
        };
        event(NariEvent::Finished(result.clone()));
        result
    }
    async fn run_inner(
        self,
        mut pcm: mpsc::Receiver<Vec<i16>>,
        event: &mut impl FnMut(NariEvent),
    ) -> Result<String, VoiceError> {
        let (mut sink, mut source) = self.socket.split();
        let stopping = Arc::new(AtomicBool::new(false));
        let sender_stopping = stopping.clone();
        let sender = async move {
            let mut samples = 0usize;
            while let Some(chunk) = pcm.recv().await {
                if samples == 0 {
                    super::timing::mark("first audio chunk sent to nari");
                }
                if chunk.is_empty() || chunk.len() > NARI_PCM_CHUNK_SAMPLES {
                    return Err(VoiceError::InvalidAudio);
                }
                samples += chunk.len();
                if samples > 16000 * MAX_RECORDING_DURATION.as_secs() as usize {
                    return Err(VoiceError::InvalidAudio);
                }
                let bytes: Vec<u8> = chunk.iter().flat_map(|s| s.to_le_bytes()).collect();
                send(
                    &mut sink,
                    json!({"type":"input_audio_buffer.append", "audio":STANDARD.encode(bytes)}),
                )
                .await?;
            }
            sender_stopping.store(true, Ordering::SeqCst);
            super::timing::mark("pcm eof, sending final commit");
            send(
                &mut sink,
                json!({"type":"input_audio_buffer.commit", "event_id":END}),
            )
            .await
        };
        tokio::pin!(sender);
        let mut sent = false;
        let mut first_text = false;
        let mut state = TranscriptState::default();
        // Capture owns its normal five-minute stop. Allow queued PCM and filter
        // tail to drain rather than racing that stop with a network timeout.
        let mut deadline = Instant::now() + MAX_RECORDING_DURATION + IO_TIMEOUT;
        loop {
            tokio::select! {
                _ = tokio::time::sleep_until(deadline) => return Err(VoiceError::Timeout),
                result = &mut sender, if !sent => {
                    result?;
                    sent = true;
                    deadline = Instant::now() + FINAL_TIMEOUT;
                }
                incoming = receive(&mut source) => {
                    let incoming = incoming?;
                    if stopping.load(Ordering::SeqCst) {
                        super::timing::mark(incoming["type"].as_str().unwrap_or("?"));
                    }
                    if state.apply(&incoming, stopping.load(Ordering::SeqCst))? {
                        if !first_text { first_text = true; super::timing::mark("first transcript revision"); }
                        event(NariEvent::Transcript(state.text()));
                    }
                    if stopping.load(Ordering::SeqCst) && state.end_ack && state.pending.is_empty() { return Ok(state.text()); }
                }
            }
        }
    }
}
fn validate_relay_url(url: &str) -> Result<(), VoiceError> {
    use tokio_tungstenite::tungstenite::http::Uri;
    if url.bytes().any(|b| b <= 32 || b >= 127) || url.contains(['@', '?', '#', '\\', '%']) {
        return Err(VoiceError::Network);
    }
    let uri: Uri = url.parse().map_err(|_| VoiceError::Network)?;
    let host = uri.host().ok_or(VoiceError::Network)?;
    // A Jcode bearer must never be sent to the direct provider endpoint.
    let host_lower = host.to_ascii_lowercase();
    if host_lower.trim_end_matches('.') == "narilabs.com"
        || host_lower.trim_end_matches('.').ends_with(".narilabs.com")
        || !uri.path().ends_with("/voice/realtime")
        || uri.authority().is_none()
    {
        return Err(VoiceError::Network);
    }
    if uri.scheme_str() == Some("wss") {
        return Ok(());
    }
    #[cfg(test)]
    if uri.scheme_str() == Some("ws")
        && host
            .trim_start_matches('[')
            .trim_end_matches(']')
            .parse::<std::net::IpAddr>()
            .is_ok_and(|ip| ip.is_loopback())
    {
        return Ok(());
    }
    Err(VoiceError::Network)
}
fn handshake_error(error: tokio_tungstenite::tungstenite::Error) -> VoiceError {
    if let tokio_tungstenite::tungstenite::Error::Http(response) = error {
        match response.status().as_u16() {
            401 | 403 => VoiceError::NariNotConfigured,
            402 => VoiceError::NariCreditsExhausted,
            status => VoiceError::Http(status),
        }
    } else {
        VoiceError::Network
    }
}

async fn send<S>(socket: &mut S, value: Value) -> Result<(), VoiceError>
where
    S: futures::Sink<Message, Error = tokio_tungstenite::tungstenite::Error> + Unpin,
{
    timeout(IO_TIMEOUT, socket.send(Message::Text(value.to_string())))
        .await
        .map_err(|_| VoiceError::Timeout)?
        .map_err(|_| VoiceError::Network)
}
async fn receive<S>(socket: &mut S) -> Result<Value, VoiceError>
where
    S: futures::Stream<Item = Result<Message, tokio_tungstenite::tungstenite::Error>> + Unpin,
{
    loop {
        match socket.next().await {
            Some(Ok(Message::Text(text))) => {
                let value: Value =
                    serde_json::from_str(&text).map_err(|_| VoiceError::InvalidResponse)?;
                if !value.is_object() {
                    return Err(VoiceError::InvalidResponse);
                }
                return Ok(value);
            }
            Some(Ok(Message::Close(Some(frame)))) => {
                // Never retain server-controlled close reasons, which may contain user data.
                return Err(match u16::from(frame.code) {
                    4401 | 4403 => VoiceError::NariNotConfigured,
                    4402 => VoiceError::NariCreditsExhausted,
                    4429 => VoiceError::Http(429),
                    _ => VoiceError::Network,
                });
            }
            Some(Ok(Message::Ping(_) | Message::Pong(_))) => {
                // Tungstenite queues automatic pong responses on read.
            }
            _ => return Err(VoiceError::Network),
        }
    }
}
#[cfg(test)]
async fn assert_rejected_relay_urls() {
    for url in [
        "https://relay.example/voice/realtime",
        "ws://relay.example/voice/realtime",
        "wss://user:pass@relay.example/voice/realtime",
        "wss://relay.example/voice/realtime?token=secret",
        "wss://relay.example/voice/realtime#fragment",
        "wss://relay.example/wrong",
        "wss://api.narilabs.com/voice/realtime",
        "wss://API.NARILABS.COM./voice/realtime",
        "wss://relay.example/%2e/voice/realtime",
        "wss:///voice/realtime",
    ] {
        assert!(
            matches!(
                NariSession::connect_relay(url, "test", Arc::new(AtomicBool::new(false))).await,
                Err(VoiceError::Network)
            ),
            "unsafe URL accepted: {url}"
        );
    }
}

#[cfg(test)]
mod tests;
