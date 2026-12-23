// Purpose: Expose feature-gated voice clients and validate and transcribe bounded mono PCM16 WAV uploads.
// Invariants: Capability probes never open a microphone, redirects stay disabled and errors omit credentials and response bodies.
// Outbound module/file tree:
// crates/jcode-voice/src/lib.rs
// ├── crates/jcode-base/src/subscription_api.rs
// ├── crates/jcode-base/src/subscription_catalog.rs
// ├── crates/jcode-voice/src/capture.rs
// ├── crates/jcode-voice/src/command_capture.rs
// ├── crates/jcode-voice/src/continuous.rs
// ├── crates/jcode-voice/src/dictation.rs
// ├── crates/jcode-voice/src/global.rs
// ├── crates/jcode-voice/src/nari.rs
// ├── crates/jcode-voice/src/nari/prompt.rs
// ├── crates/jcode-voice/src/pcm.rs
// ├── crates/jcode-voice/src/resample.rs
// ├── crates/jcode-voice/src/speech.rs
// ├── crates/jcode-voice/src/streaming_capture.rs
// ├── crates/jcode-voice/src/tests.rs
// ├── crates/jcode-voice/src/timing.rs
// ├── external: reqwest [runtime]
// ├── external: serde [runtime]
// ├── external: serde_json [runtime]
// └── external: subscription-API [runtime]
// Inbound consuming file tree:
// crates/jcode-voice/src/lib.rs
// ├── crates/jcode-companion/src/voice.rs
// ├── crates/jcode-companion/src/voice/capture.rs
// ├── crates/jcode-tui/src/tui/app/jarvis.rs
// ├── crates/jcode-tui/src/tui/app/jarvis_listen.rs
// ├── crates/jcode-tui/src/tui/app/jarvis_listen/dispatch.rs
// ├── crates/jcode-tui/src/tui/app/jarvis_listen/poll.rs
// ├── crates/jcode-tui/src/tui/app/jarvis_listen/tests.rs
// ├── crates/jcode-tui/src/tui/app/jarvis_status.rs
// ├── crates/jcode-voice/examples/nari_pcm.rs
// ├── crates/jcode-voice/examples/voice_recorder.rs
// ├── crates/jcode-voice/examples/voice_startup_profile.rs
// ├── crates/jcode-voice/src/capture.rs
// ├── crates/jcode-voice/src/command_capture.rs
// ├── crates/jcode-voice/src/command_capture/tests.rs
// ├── crates/jcode-voice/src/continuous.rs
// ├── crates/jcode-voice/src/continuous/gate.rs
// ├── crates/jcode-voice/src/continuous/recording.rs
// ├── crates/jcode-voice/src/continuous/tests/capture.rs
// ├── crates/jcode-voice/src/continuous/transport.rs
// ├── crates/jcode-voice/src/continuous_capture_loop.rs
// ├── crates/jcode-voice/src/continuous_tests.rs
// ├── crates/jcode-voice/src/nari.rs
// ├── crates/jcode-voice/src/nari/tests.rs
// ├── crates/jcode-voice/src/nari/transcript.rs
// ├── crates/jcode-voice/src/pcm.rs
// ├── crates/jcode-voice/src/resample.rs
// ├── crates/jcode-voice/src/streaming_capture.rs
// ├── crates/jcode-voice/src/streaming_capture/tests.rs
// ├── crates/jcode-voice/src/tests.rs
// └── src/cli/commands/live_session.rs
#![deny(unsafe_code)]
//! Native Nari streaming and subscription-backed WAV transcription.
//!
//! Capability checks never open a microphone. Call `MicrophoneRecording::start` only
//! after an explicit user action. Capture is opt-in via the `voice-capture` feature.
//! `NariRecording` combines confirmed network setup and native capture for desktop
//! clients. `NariSession` and `nari_pcm_channel` accept bounded mono 16 kHz PCM16
//! from any source without the capture feature. Nari requires a caller-supplied
//! provider key. The existing subscription APIs still need no provider key.
//!
//! Disable default features for a transport-only client with caller-owned PCM.
//! The default `desktop-config` feature adds desktop settings, subscription APIs,
//! hotkeys, and recorder processes. `voice-capture` also enables `desktop-config`.
#[cfg(feature = "desktop-config")]
use jcode_base::{subscription_api, subscription_catalog};
#[cfg(feature = "desktop-config")]
use serde::Deserialize;
use std::{fmt, time::Duration};

#[cfg(feature = "desktop-config")]
pub mod continuous;
#[cfg(feature = "desktop-config")]
pub mod dictation;
#[cfg(feature = "desktop-config")]
pub mod global;
mod nari;
pub mod speech;
pub mod timing;
pub use nari::{
    NARI_PCM_CHUNK_SAMPLES, NARI_USD_PER_AUDIO_HOUR, NariEvent, NariSession, correct_transcript,
    estimated_transcription_usd, nari_api_key, nari_pcm_channel, recognition_prompt,
};
#[cfg(feature = "desktop-config")]
mod command_capture;
#[cfg(feature = "desktop-config")]
mod pcm;
#[cfg(any(feature = "voice-capture", test))]
mod resample;
#[cfg(feature = "desktop-config")]
mod streaming_capture;
#[cfg(feature = "desktop-config")]
pub use command_capture::{RecorderCommand, detect_recorders};
#[cfg(feature = "desktop-config")]
pub use pcm::PcmRecording;
#[cfg(feature = "desktop-config")]
pub use streaming_capture::NariRecording;

/// Native (cpal) microphone capture is compiled in. Without it, voice input
/// records through an external recorder process.
pub const NATIVE_CAPTURE: bool = cfg!(feature = "voice-capture");
pub const MAX_AUDIO_BYTES: usize = 10 * 1024 * 1024;
pub const MAX_RECORDING_DURATION: Duration = Duration::from_secs(5 * 60);
pub const TRANSCRIPTION_TIMEOUT: Duration = Duration::from_secs(120);
const MAX_RESPONSE_BYTES: usize = 256 * 1024;

/// Deliberately retains no URLs, credentials, provider errors, or response bodies.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum VoiceError {
    NariNotConfigured,
    NariCreditsExhausted,
    NariRejected,
    NotConfigured,
    InvalidAudio,
    InvalidLanguage,
    Unavailable,
    Timeout,
    Network,
    Http(u16),
    InvalidResponse,
    ResponseTooLarge,
    MicrophoneUnavailable,
    CaptureFailed,
    Cancelled,
}
impl fmt::Display for VoiceError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NariNotConfigured => {
                f.write_str("Configure a valid Nari API key to use voice transcription")
            }
            Self::NariCreditsExhausted => {
                f.write_str("Nari credits are exhausted. Add credits before retrying")
            }
            Self::NariRejected => f.write_str(
                "Nari rejected the voice session. Check your key, credits, and settings",
            ),
            Self::NotConfigured => f.write_str("Sign in to Jcode to use voice transcription"),
            Self::InvalidAudio => {
                f.write_str("Audio must be a nonempty mono PCM16 WAV, at most 5 minutes and 10 MiB")
            }
            Self::InvalidLanguage => f.write_str("Invalid transcription language code"),
            Self::Unavailable => {
                f.write_str("Voice transcription is unavailable for this subscription")
            }
            Self::Timeout => f.write_str("Voice transcription request timed out"),
            Self::Network => f.write_str("Unable to reach the voice transcription service"),
            Self::Http(status) => write!(f, "Voice transcription service returned HTTP {status}"),
            Self::InvalidResponse => f.write_str("Invalid voice transcription response"),
            Self::ResponseTooLarge => {
                f.write_str("Voice transcription response exceeds the size limit")
            }
            Self::MicrophoneUnavailable => {
                f.write_str("No supported microphone is available. Check microphone permissions")
            }
            Self::CaptureFailed => f.write_str("Microphone recording failed"),
            Self::Cancelled => f.write_str("Microphone recording was cancelled"),
        }
    }
}
impl std::error::Error for VoiceError {}

#[cfg(feature = "desktop-config")]
fn network_error(error: reqwest::Error) -> VoiceError {
    if error.is_timeout() {
        VoiceError::Timeout
    } else {
        VoiceError::Network
    }
}

#[cfg(feature = "desktop-config")]
fn client() -> Result<reqwest::Client, VoiceError> {
    reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .connect_timeout(Duration::from_secs(5))
        .timeout(TRANSCRIPTION_TIMEOUT)
        .build()
        .map_err(network_error)
}

#[cfg(feature = "desktop-config")]
async fn response_bytes(mut response: reqwest::Response) -> Result<Vec<u8>, VoiceError> {
    let status = response.status();
    if !status.is_success() {
        return Err(match status.as_u16() {
            401 | 403 | 404 => VoiceError::Unavailable,
            status => VoiceError::Http(status),
        });
    }
    if response
        .content_length()
        .is_some_and(|n| n > MAX_RESPONSE_BYTES as u64)
    {
        return Err(VoiceError::ResponseTooLarge);
    }
    let mut bytes = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(network_error)? {
        if chunk.len() > MAX_RESPONSE_BYTES - bytes.len() {
            return Err(VoiceError::ResponseTooLarge);
        }
        bytes.extend_from_slice(&chunk);
    }
    Ok(bytes)
}

#[cfg(feature = "desktop-config")]
#[derive(Deserialize, Default)]
struct CapabilityResponse {
    #[serde(default)]
    capabilities: subscription_api::SubscriptionCapabilities,
}

/// Fail closed for missing keys, old servers, offline errors, and denied requests.
/// This does not capture audio, request microphone access, or cache account secrets.
#[cfg(feature = "desktop-config")]
pub async fn subscription_voice_available() -> bool {
    let Some(key) = subscription_catalog::configured_api_key().filter(|key| !key.trim().is_empty())
    else {
        return false;
    };
    let Ok(client) = client() else { return false };
    voice_available_with(&client, &subscription_api::configured_api_base(), &key)
        .await
        .unwrap_or(false)
}

#[cfg(feature = "desktop-config")]
async fn voice_available_with(
    client: &reqwest::Client,
    base: &str,
    key: &str,
) -> Result<bool, VoiceError> {
    let response = client
        .get(format!("{}/me", base.trim_end_matches('/')))
        .bearer_auth(key)
        .timeout(subscription_api::ME_FETCH_TIMEOUT)
        .send()
        .await
        .map_err(network_error)?;
    let me: CapabilityResponse = serde_json::from_slice(&response_bytes(response).await?)
        .map_err(|_| VoiceError::InvalidResponse)?;
    Ok(me.capabilities.voice_transcription)
}

/// Upload one bounded in-memory WAV using the configured Jcode subscription key.
/// The server is authoritative about entitlement, so no preflight check is required.
/// `language`, if supplied, is a lowercase ISO 639-1 code (for example `en`).
/// Dropping the future cancels the request. Neither audio nor transcripts are logged.
#[cfg(feature = "desktop-config")]
pub async fn transcribe_wav(wav: Vec<u8>, language: Option<&str>) -> Result<String, VoiceError> {
    let key = subscription_catalog::configured_api_key()
        .filter(|key| !key.trim().is_empty())
        .ok_or(VoiceError::NotConfigured)?;
    transcribe_with(
        &client()?,
        &subscription_api::configured_api_base(),
        &key,
        wav,
        language,
        TRANSCRIPTION_TIMEOUT,
    )
    .await
}

#[cfg(feature = "desktop-config")]
async fn transcribe_with(
    client: &reqwest::Client,
    base: &str,
    key: &str,
    wav: Vec<u8>,
    language: Option<&str>,
    timeout: Duration,
) -> Result<String, VoiceError> {
    validate_wav(&wav)?;
    let mut form = reqwest::multipart::Form::new().part(
        "file",
        reqwest::multipart::Part::bytes(wav)
            .file_name("recording.wav")
            .mime_str("audio/wav")
            .map_err(|_| VoiceError::InvalidAudio)?,
    );
    if let Some(language) = language {
        if language.len() != 2 || !language.bytes().all(|b| b.is_ascii_lowercase()) {
            return Err(VoiceError::InvalidLanguage);
        }
        form = form.text("language", language.to_owned());
    }
    let response = client
        .post(format!(
            "{}/audio/transcriptions",
            base.trim_end_matches('/')
        ))
        .bearer_auth(key)
        .multipart(form)
        .timeout(timeout)
        .send()
        .await
        .map_err(network_error)?;
    #[derive(Deserialize)]
    struct Transcript {
        text: String,
    }
    let transcript: Transcript = serde_json::from_slice(&response_bytes(response).await?)
        .map_err(|_| VoiceError::InvalidResponse)?;
    Ok(nari::correct_transcript(&transcript.text))
}

/// Validate the PCM16 mono WAV format emitted by capture, including duration.
#[cfg(feature = "desktop-config")]
fn validate_wav(bytes: &[u8]) -> Result<(), VoiceError> {
    let invalid = || VoiceError::InvalidAudio;
    if bytes.len() < 44
        || bytes.len() > MAX_AUDIO_BYTES
        || &bytes[..4] != b"RIFF"
        || &bytes[8..12] != b"WAVE"
    {
        return Err(invalid());
    }
    let u32_at =
        |pos| u32::from_le_bytes([bytes[pos], bytes[pos + 1], bytes[pos + 2], bytes[pos + 3]]);
    if u32_at(4) as usize != bytes.len() - 8 {
        return Err(invalid());
    }
    let mut pos = 12;
    let mut rate = None;
    let mut data_len = None;
    while pos + 8 <= bytes.len() {
        let len = u32_at(pos + 4) as usize;
        let start = pos + 8;
        let end = start
            .checked_add(len)
            .filter(|end| *end <= bytes.len())
            .ok_or_else(invalid)?;
        match &bytes[pos..pos + 4] {
            b"fmt " => {
                if rate.is_some()
                    || len < 16
                    || bytes[start..start + 4] != [1, 0, 1, 0]
                    || bytes[start + 12..start + 16] != [2, 0, 16, 0]
                {
                    return Err(invalid());
                }
                let sample_rate = u32_at(start + 4);
                if !(8000..=192000).contains(&sample_rate) || u32_at(start + 8) != sample_rate * 2 {
                    return Err(invalid());
                }
                rate = Some(sample_rate);
            }
            b"data" => {
                if data_len.is_some() || len == 0 || !len.is_multiple_of(2) {
                    return Err(invalid());
                }
                data_len = Some(len);
            }
            _ => {}
        }
        pos = end + len % 2;
    }
    if pos != bytes.len()
        || data_len.ok_or_else(invalid)? as u64
            > rate.ok_or_else(invalid)? as u64 * 2 * MAX_RECORDING_DURATION.as_secs()
    {
        return Err(invalid());
    }
    Ok(())
}

#[cfg(all(feature = "desktop-config", any(feature = "voice-capture", test)))]
fn encode_wav(samples: &[i16], sample_rate: u32) -> Result<Vec<u8>, VoiceError> {
    let len = samples
        .len()
        .checked_mul(2)
        .filter(|len| *len <= MAX_AUDIO_BYTES - 44)
        .ok_or(VoiceError::InvalidAudio)? as u32;
    let mut wav = Vec::with_capacity(44 + len as usize);
    wav.extend_from_slice(b"RIFF");
    wav.extend_from_slice(&(36 + len).to_le_bytes());
    wav.extend_from_slice(b"WAVEfmt ");
    wav.extend_from_slice(&16u32.to_le_bytes());
    wav.extend_from_slice(&1u16.to_le_bytes()); // PCM
    wav.extend_from_slice(&1u16.to_le_bytes()); // mono
    wav.extend_from_slice(&sample_rate.to_le_bytes());
    wav.extend_from_slice(&(sample_rate * 2).to_le_bytes());
    wav.extend_from_slice(&2u16.to_le_bytes());
    wav.extend_from_slice(&16u16.to_le_bytes());
    wav.extend_from_slice(b"data");
    wav.extend_from_slice(&len.to_le_bytes());
    for sample in samples {
        wav.extend_from_slice(&sample.to_le_bytes());
    }
    validate_wav(&wav)?;
    Ok(wav)
}

#[cfg(feature = "voice-capture")]
pub use capture::MicrophoneRecording;

#[cfg(feature = "voice-capture")]
mod capture;

#[cfg(all(test, feature = "desktop-config"))]
mod tests;
