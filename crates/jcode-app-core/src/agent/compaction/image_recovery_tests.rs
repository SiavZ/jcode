// Purpose: Drive scripted providers that reject images to verify one-shot recovery repairs a decodable BMP, omits corrupt PNGs and keeps earlier images on retry.
// Invariants: Recovery must not loop, must refuse ambiguous candidates and must never rewrite compacted images absent from the request.
// Outbound module/file tree:
// crates/jcode-app-core/src/agent/compaction/image_recovery_tests.rs
// ├── crates/jcode-app-core/src/agent/compaction.rs
// ├── crates/jcode-base/src/auth/test_sandbox.rs
// ├── crates/jcode-base/src/image_normalize.rs
// ├── crates/jcode-base/src/provider/mod.rs
// ├── external: anyhow [test]
// ├── external: async_trait [test]
// ├── external: base64 [test]
// ├── external: futures [test]
// └── external: tokio [test]
use super::*;
use async_trait::async_trait;
use base64::Engine as _;

const REJECTION: &str = "400 invalid_request_error: unsupported image media type";

fn bmp_bytes() -> Vec<u8> {
    // A complete 1x1, 24-bit BMP with one padded pixel row.
    let mut bmp = b"BM".to_vec();
    bmp.extend_from_slice(&58u32.to_le_bytes());
    bmp.extend_from_slice(&[0; 4]);
    bmp.extend_from_slice(&54u32.to_le_bytes());
    bmp.extend_from_slice(&40u32.to_le_bytes());
    bmp.extend_from_slice(&1i32.to_le_bytes());
    bmp.extend_from_slice(&1i32.to_le_bytes());
    bmp.extend_from_slice(&1u16.to_le_bytes());
    bmp.extend_from_slice(&24u16.to_le_bytes());
    bmp.extend_from_slice(&[0; 24]);
    bmp.extend_from_slice(&[0, 0, 255, 0]);
    bmp
}

fn png_data() -> String {
    // Generate a truly decodable PNG rather than a signature-only fixture.
    let png = crate::image_normalize::normalize_image_bytes(bmp_bytes()).unwrap();
    assert_eq!(png.media_type, "image/png");
    assert_eq!(png.converted_from, Some("BMP"));
    base64::engine::general_purpose::STANDARD.encode(png.data)
}

#[derive(Clone, Default)]
struct RecordingProvider {
    requests: Arc<StdMutex<Vec<Vec<Message>>>>,
}

#[async_trait]
impl Provider for RecordingProvider {
    async fn complete(
        &self,
        messages: &[Message],
        _: &[ToolDefinition],
        _: &str,
        _: Option<&str>,
    ) -> Result<crate::provider::EventStream> {
        let mut requests = self.requests.lock().unwrap();
        requests.push(messages.to_vec());
        if requests.len() == 1 {
            anyhow::bail!(REJECTION);
        }
        assert_eq!(requests.len(), 2, "recovery must not loop");
        Ok(Box::pin(futures::stream::iter([
            Ok(StreamEvent::TextDelta("recovered".into())),
            Ok(StreamEvent::MessageEnd {
                stop_reason: Some("end_turn".into()),
            }),
        ])))
    }

    fn name(&self) -> &str {
        "image-recovery-test"
    }

    fn supports_compaction(&self) -> bool {
        false
    }

    fn fork(&self) -> Arc<dyn Provider> {
        Arc::new(self.clone())
    }
}

fn image(media_type: &str, data: &str) -> ContentBlock {
    ContentBlock::Image {
        media_type: media_type.into(),
        data: data.into(),
    }
}

fn images(messages: &[Message]) -> Vec<(String, String)> {
    messages
        .iter()
        .flat_map(|message| &message.content)
        .filter_map(|block| match block {
            ContentBlock::Image { media_type, data } => Some((media_type.clone(), data.clone())),
            _ => None,
        })
        .collect()
}

async fn exercise_recovery(rejected: Vec<ContentBlock>, expected: Option<usize>, streaming: bool) {
    let _home = crate::auth::test_sandbox::AuthTestSandbox::new().unwrap();
    let provider = Arc::new(RecordingProvider::default());
    let mut agent = Agent::new(provider.clone(), Registry::empty());
    agent.memory_enabled = false;
    agent.session.system_prompt = Some("Image recovery regression".into());
    // Separate older, valid history from the offending attachment. Seed the
    // provider cache and disk before entering the real public turn API.
    let png = png_data();
    agent.add_message(Role::User, vec![image("image/png", &png)]);
    agent.add_message(Role::User, rejected);
    let before = images(&agent.session.messages_for_provider());
    agent.session.save().unwrap();
    let id = agent.session.id.clone();
    agent.session = Session::load(&id).unwrap();
    let result = if streaming {
        let (tx, _rx) = mpsc::unbounded_channel();
        agent
            .run_once_streaming_mpsc("Continue", vec![], None, tx)
            .await
    } else {
        agent.run_once_capture("Continue").await.map(|_| ())
    };
    let requests = provider.requests.lock().unwrap();
    assert_eq!(images(&requests[0]), before);
    let mut reopened = Session::load(&id).unwrap();
    let persisted = images(&reopened.messages_for_provider());
    assert_eq!(persisted.first(), Some(&("image/png".into(), png)));
    if let Some(count) = expected {
        result.unwrap();
        assert_eq!(requests.len(), 2);
        let retried = images(&requests[1]);
        assert_eq!(retried.len(), count);
        assert_eq!(retried, persisted);
        assert!(
            retried
                .iter()
                .all(|(media_type, _)| media_type == "image/png")
        );
    } else {
        assert!(
            result
                .unwrap_err()
                .to_string()
                .contains("unsupported image")
        );
        assert_eq!(
            requests.len(),
            1,
            "ambiguous rejection must fail without retry"
        );
        assert_eq!(
            persisted, before,
            "ambiguous recovery must not rewrite history"
        );
    }
}

#[tokio::test]
async fn public_recovery_preserves_earlier_png_in_retry_and_reopened_history() {
    for streaming in [false, true] {
        exercise_recovery(
            vec![image("image/bmp", "Qk0=")], // BMP signature, truncated data
            Some(1),
            streaming,
        )
        .await;
    }
}

#[tokio::test]
async fn public_recovery_repairs_decodable_bmp_without_discarding_it() {
    let data = base64::engine::general_purpose::STANDARD.encode(bmp_bytes());
    for streaming in [false, true] {
        exercise_recovery(vec![image("image/bmp", &data)], Some(2), streaming).await;
    }
}

#[tokio::test]
async fn public_recovery_fails_safely_when_image_is_ambiguous() {
    for streaming in [false, true] {
        // No locally identifiable defect, despite a deterministic rejection.
        exercise_recovery(vec![image("image/png", &png_data())], None, streaming).await;
        // Multiple malformed attachments cannot identify one offender either.
        exercise_recovery(
            vec![
                image("image/bmp", "Qk0="),
                image("image/png", "not base64!"),
            ],
            None,
            streaming,
        )
        .await;
    }
}

#[tokio::test]
async fn public_recovery_omits_a_corrupt_png_with_a_valid_signature() {
    let data = base64::engine::general_purpose::STANDARD.encode(b"\x89PNG\r\n\x1a\n");
    for streaming in [false, true] {
        exercise_recovery(vec![image("image/png", &data)], Some(1), streaming).await;
    }
}

#[test]
fn recovery_never_rewrites_compacted_images_absent_from_the_request() {
    let _home = crate::auth::test_sandbox::AuthTestSandbox::new().unwrap();
    let provider = Arc::new(RecordingProvider::default());
    let mut agent = Agent::new(provider, Registry::empty());
    let bmp = base64::engine::general_purpose::STANDARD.encode(bmp_bytes());
    agent.add_message(Role::User, vec![image("image/bmp", &bmp)]);
    agent.add_message(Role::User, vec![image("image/png", &png_data())]);
    let history = agent.session.messages_for_provider();
    // Compaction excludes the first stored message from the outgoing history.
    let request = vec![history.last().unwrap().clone()];
    let positions = agent.image_positions_for_request(&request);
    assert_eq!(positions, vec![(agent.session.messages.len() - 1, 0)]);
    assert!(!agent.try_recover_after_image_rejection(REJECTION, &positions));
    assert_eq!(
        images(&agent.session.messages_for_provider()),
        images(&history)
    );

    // Identical old bytes must not steal the active occurrence's position.
    agent.add_message(Role::User, vec![image("image/bmp", &bmp)]);
    let request = vec![
        agent
            .session
            .messages_for_provider()
            .last()
            .unwrap()
            .clone(),
    ];
    assert_eq!(
        agent.image_positions_for_request(&request),
        vec![(agent.session.messages.len() - 1, 0)]
    );
}
