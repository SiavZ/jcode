// Purpose: Verify multipart uploads, capability checks, WAV constraints and sanitized network errors.
// Invariants: Use loopback responders and gate configured account checks on desktop test support.
// Outbound module/file tree:
// crates/jcode-voice/src/tests.rs
// ├── crates/jcode-base/src/auth/test_sandbox.rs
// ├── crates/jcode-base/src/env.rs
// ├── crates/jcode-env/src/lib.rs
// ├── crates/jcode-voice/src/lib.rs
// ├── external: reqwest [test]
// └── external: tokio [test]
use super::*;
use std::io::{Read, Write};

fn mock(
    status: u16,
    headers: &str,
    body: Vec<u8>,
    delay: Duration,
) -> (String, std::thread::JoinHandle<Vec<u8>>) {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("http://{}/v1", listener.local_addr().unwrap());
    let headers = headers.to_owned();
    let worker = std::thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(5)))
            .unwrap();
        let mut request = Vec::new();
        let mut block = [0; 4096];
        loop {
            let n = stream.read(&mut block).unwrap();
            if n == 0 {
                break;
            }
            request.extend_from_slice(&block[..n]);
            if let Some(end) = request.windows(4).position(|w| w == b"\r\n\r\n") {
                let head = String::from_utf8_lossy(&request[..end]).to_ascii_lowercase();
                let len: usize = head
                    .lines()
                    .find_map(|line| line.strip_prefix("content-length: "))
                    .unwrap_or("0")
                    .parse()
                    .unwrap();
                if request.len() >= end + 4 + len {
                    break;
                }
            }
        }
        std::thread::sleep(delay);
        let response = format!(
            "HTTP/1.1 {status} Test\r\nContent-Length: {}\r\nConnection: close\r\n{headers}\r\n",
            body.len()
        );
        let _ = stream.write_all(response.as_bytes());
        let _ = stream.write_all(&body);
        request
    });
    (base, worker)
}
fn wav() -> Vec<u8> {
    encode_wav(&[0, -100, 100, i16::MAX], 16000).unwrap()
}
fn test_client() -> reqwest::Client {
    reqwest::Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .unwrap()
}
async fn upload(
    base: &str,
    language: Option<&str>,
    timeout: Duration,
) -> Result<String, VoiceError> {
    transcribe_with(
        &test_client(),
        base,
        "jcode-secret-key",
        wav(),
        language,
        timeout,
    )
    .await
}

#[cfg(feature = "desktop-test-support")]
#[tokio::test]
async fn configured_public_api_requires_key_and_uses_configured_base() {
    let _sandbox = jcode_base::auth::test_sandbox::AuthTestSandbox::new().unwrap();
    struct Restore(Vec<(&'static str, Option<String>)>);
    impl Drop for Restore {
        fn drop(&mut self) {
            for (key, value) in &self.0 {
                match value {
                    Some(value) => jcode_base::env::set_var(key, value),
                    None => jcode_base::env::remove_var(key),
                }
            }
        }
    }
    let _restore = Restore(
        ["JCODE_API_KEY", "JCODE_API_BASE"]
            .into_iter()
            .map(|key| (key, jcode_env::var(key).ok()))
            .collect(),
    );
    jcode_base::env::remove_var("JCODE_API_KEY");
    jcode_base::env::set_var("JCODE_API_BASE", "http://127.0.0.1:1");
    assert!(!subscription_voice_available().await);
    assert_eq!(
        transcribe_wav(wav(), None).await,
        Err(VoiceError::NotConfigured)
    );
    jcode_base::env::set_var("JCODE_API_KEY", "public-api-test-key");
    let (base, worker) = mock(
        200,
        "",
        br#"{"capabilities":{"voice_transcription":true}}"#.to_vec(),
        Duration::ZERO,
    );
    jcode_base::env::set_var("JCODE_API_BASE", &base);
    assert!(subscription_voice_available().await);
    assert!(
        String::from_utf8(worker.join().unwrap())
            .unwrap()
            .contains("authorization: Bearer public-api-test-key")
    );
    let (base, worker) = mock(
        200,
        "",
        br#"{"text":"configured upload"}"#.to_vec(),
        Duration::ZERO,
    );
    jcode_base::env::set_var("JCODE_API_BASE", &base);
    assert_eq!(
        transcribe_wav(wav(), None).await.unwrap(),
        "configured upload"
    );
    assert!(
        String::from_utf8_lossy(&worker.join().unwrap())
            .contains("authorization: Bearer public-api-test-key")
    );
}

#[tokio::test]
async fn multipart_and_bearer_auth_match_backend_contract() {
    let (base, worker) = mock(
        200,
        "Content-Type: application/json\r\n",
        br#"{"text":"Hello from voice"}"#.to_vec(),
        Duration::ZERO,
    );
    assert_eq!(
        upload(&base, Some("en"), Duration::from_secs(2))
            .await
            .unwrap(),
        "Hello from voice"
    );
    let request = worker.join().unwrap();
    let text = String::from_utf8_lossy(&request);
    assert!(text.starts_with("POST /v1/audio/transcriptions HTTP/1.1\r\n"));
    assert!(text.contains("authorization: Bearer jcode-secret-key\r\n"));
    assert!(text.contains("multipart/form-data; boundary="));
    assert!(text.contains("name=\"file\"; filename=\"recording.wav\""));
    assert!(text.contains("Content-Type: audio/wav"));
    assert!(text.contains("name=\"language\"\r\n\r\nen\r\n"));
    assert!(request.windows(wav().len()).any(|part| part == wav()));
    assert!(!text.contains("groq"));
    assert_eq!(text.matches("jcode-secret-key").count(), 1);
}

#[tokio::test]
async fn language_is_optional() {
    let (base, worker) = mock(200, "", br#"{"text":""}"#.to_vec(), Duration::ZERO);
    assert_eq!(
        upload(&base, None, Duration::from_secs(2)).await.unwrap(),
        ""
    );
    assert!(!String::from_utf8_lossy(&worker.join().unwrap()).contains("name=\"language\""));
}

#[tokio::test]
async fn capabilities_default_false_and_use_bearer_header() {
    for (body, expected) in [
        (r#"{"capabilities":{"voice_transcription":true}}"#, true),
        (r#"{"capabilities":{"voice_transcription":false}}"#, false),
        (r#"{"capabilities":{}}"#, false),
        (
            r#"{"account_id":"old-account","tier":"plus","status":"active"}"#,
            false,
        ),
    ] {
        let (base, worker) = mock(200, "", body.as_bytes().to_vec(), Duration::ZERO);
        assert_eq!(
            voice_available_with(&test_client(), &base, "secret")
                .await
                .unwrap(),
            expected
        );
        let request = String::from_utf8(worker.join().unwrap()).unwrap();
        assert!(request.starts_with("GET /v1/me HTTP/1.1\r\n"));
        assert!(request.contains("authorization: Bearer secret\r\n"));
    }
}

#[tokio::test]
async fn failures_never_expose_credentials_or_server_bodies() {
    for (status, body, expected) in [
        (401, "jcode-secret-key", VoiceError::Unavailable),
        (403, "groq-secret-key", VoiceError::Unavailable),
        (404, "legacy", VoiceError::Unavailable),
        (429, "groq-secret-key", VoiceError::Http(429)),
        (500, "jcode-secret-key", VoiceError::Http(500)),
        (200, "groq-secret-key", VoiceError::InvalidResponse),
    ] {
        let (base, worker) = mock(status, "", body.as_bytes().to_vec(), Duration::ZERO);
        let error = upload(&base, None, Duration::from_secs(2))
            .await
            .unwrap_err();
        assert_eq!(error, expected);
        let rendered = format!("{error:?} {error}");
        assert!(!rendered.contains("secret-key"));
        assert!(!rendered.contains(&base));
        worker.join().unwrap();
    }
}

#[tokio::test]
async fn requests_time_out_and_redirects_are_not_followed() {
    let (base, worker) = mock(
        200,
        "",
        br#"{"text":"late"}"#.to_vec(),
        Duration::from_millis(100),
    );
    assert_eq!(
        upload(&base, None, Duration::from_millis(20))
            .await
            .unwrap_err(),
        VoiceError::Timeout
    );
    worker.join().unwrap();
    let (base, worker) = mock(
        307,
        "Location: http://127.0.0.1:1/secret\r\n",
        Vec::new(),
        Duration::ZERO,
    );
    assert_eq!(
        upload(&base, None, Duration::from_secs(2))
            .await
            .unwrap_err(),
        VoiceError::Http(307)
    );
    worker.join().unwrap();
}

#[tokio::test]
async fn oversized_response_is_rejected() {
    let (base, worker) = mock(200, "", vec![b' '; MAX_RESPONSE_BYTES + 1], Duration::ZERO);
    assert_eq!(
        upload(&base, None, Duration::from_secs(2))
            .await
            .unwrap_err(),
        VoiceError::ResponseTooLarge
    );
    worker.join().unwrap();
}

#[tokio::test]
async fn invalid_input_is_rejected_before_network() {
    let client = test_client();
    assert_eq!(
        transcribe_with(
            &client,
            "http://127.0.0.1:1",
            "secret",
            vec![],
            None,
            Duration::from_secs(1)
        )
        .await,
        Err(VoiceError::InvalidAudio)
    );
    assert_eq!(
        upload(
            "http://127.0.0.1:1",
            Some("en\r\nsecret"),
            Duration::from_secs(1)
        )
        .await,
        Err(VoiceError::InvalidLanguage)
    );
    let error = upload(
        "http://127.0.0.1:1/private-secret",
        None,
        Duration::from_secs(1),
    )
    .await
    .unwrap_err();
    assert_eq!(error, VoiceError::Network);
    assert!(!format!("{error:?} {error}").contains("private-secret"));
}

#[test]
fn wav_encoding_and_bounds() {
    let bytes = wav();
    assert_eq!(bytes.len(), 52);
    assert_eq!(&bytes[44..], &[0, 0, 156, 255, 100, 0, 255, 127]);
    assert!(validate_wav(&bytes).is_ok());
    for end in 0..bytes.len() {
        assert_eq!(validate_wav(&bytes[..end]), Err(VoiceError::InvalidAudio));
    }
    assert_eq!(encode_wav(&[], 16000), Err(VoiceError::InvalidAudio));
    assert!(encode_wav(&vec![0; 8000 * 300], 8000).is_ok());
    assert_eq!(
        encode_wav(&vec![0; 8000 * 300 + 1], 8000),
        Err(VoiceError::InvalidAudio)
    );
    assert_eq!(
        encode_wav(&vec![0; MAX_AUDIO_BYTES / 2], 48000),
        Err(VoiceError::InvalidAudio)
    );
    for offset in [4, 16, 40] {
        let mut bad = bytes.clone();
        bad[offset..offset + 4].copy_from_slice(&u32::MAX.to_le_bytes());
        assert_eq!(validate_wav(&bad), Err(VoiceError::InvalidAudio));
    }
    let mut bad = bytes;
    bad[22] = 2;
    assert_eq!(validate_wav(&bad), Err(VoiceError::InvalidAudio));
}
