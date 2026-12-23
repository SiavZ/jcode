// Purpose: Build tool summaries, visual context and transcript anchors for provider-generated images.
// Invariants: Check regular file size and normalize actual image bytes before encoding visual context.
// Outbound module/file tree:
// crates/jcode-base/src/message/images.rs
// ├── crates/jcode-base/src/image_normalize.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/message.rs
// ├── crates/jcode-session-types/src/lib.rs
// ├── external: base64 [runtime]
// ├── external: serde_json [runtime]
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-base/src/message/images.rs
// ├── crates/jcode-base/src/message.rs
// ├── crates/jcode-base/src/message/tests.rs
// └── crates/jcode-tui/src/tui/app/turn/tool_events.rs
use super::ContentBlock;
use crate::logging;
use base64::Engine as _;
use std::path::Path;

pub const GENERATED_IMAGE_TOOL_NAME: &str = "image_generation";
pub const GENERATED_IMAGE_MAX_AUTO_VISION_BYTES: u64 = 20 * 1024 * 1024;

pub fn generated_image_tool_input(
    path: &str,
    metadata_path: Option<&str>,
    output_format: &str,
    revised_prompt: Option<&str>,
) -> serde_json::Value {
    logging::debug(&format!(
        "building generated image tool input path={path} format={output_format} has_metadata={} has_revised_prompt={}",
        metadata_path.is_some(),
        revised_prompt.is_some()
    ));
    serde_json::json!({
        "path": path,
        "metadata_path": metadata_path,
        "output_format": output_format,
        "revised_prompt": revised_prompt,
    })
}

pub fn generated_image_summary(
    path: &str,
    metadata_path: Option<&str>,
    output_format: &str,
    revised_prompt: Option<&str>,
) -> String {
    logging::debug(&format!(
        "building generated image summary path={path} format={output_format} has_metadata={} has_revised_prompt={}",
        metadata_path.is_some(),
        revised_prompt.is_some()
    ));
    let mut summary = format!("Generated image ({}) saved to `{}`.", output_format, path);
    if let Some(metadata_path) = metadata_path {
        summary.push_str(&format!("\nMetadata saved to `{}`.", metadata_path));
    }
    if let Some(revised_prompt) = revised_prompt.filter(|prompt| !prompt.trim().is_empty()) {
        summary.push_str("\n\nRevised prompt:\n");
        summary.push_str(revised_prompt.trim());
    }
    summary
}

pub fn generated_image_visual_context_blocks(
    path: &str,
    metadata_path: Option<&str>,
    output_format: &str,
    revised_prompt: Option<&str>,
) -> Option<Vec<ContentBlock>> {
    logging::debug(&format!(
        "building generated image visual context path={path} format={output_format}"
    ));
    let (media_type, data_b64) = generated_image_payload(path, output_format)?;
    let mut reminder = format!(
        "<system-reminder>\nA provider-native image generation call created `{}`. Jcode attached the image pixels as visual context for future turns because the active provider supports image input and the file is under the safe {} MB limit.\nFormat: {}",
        path,
        GENERATED_IMAGE_MAX_AUTO_VISION_BYTES / 1024 / 1024,
        output_format,
    );
    if let Some(metadata_path) = metadata_path.filter(|value| !value.trim().is_empty()) {
        reminder.push_str(&format!("\nMetadata: {}", metadata_path));
    }
    if let Some(revised_prompt) = revised_prompt.filter(|value| !value.trim().is_empty()) {
        reminder.push_str("\nRevised prompt:\n");
        reminder.push_str(revised_prompt.trim());
    }
    reminder.push_str("\n</system-reminder>");

    Some(vec![
        ContentBlock::Text {
            text: reminder,
            cache_control: None,
        },
        ContentBlock::Image {
            media_type,
            data: data_b64,
        },
    ])
}

/// Convert a provider-native generated image into the same rendered-image
/// representation used by image-producing tools. The tool-call anchor keeps
/// the image beside the synthetic `image_generation` row in the transcript.
pub fn generated_image_rendered_image(
    id: &str,
    path: &str,
    output_format: &str,
) -> Option<jcode_session_types::RenderedImage> {
    let (media_type, data) = generated_image_payload(path, output_format)?;
    Some(jcode_session_types::RenderedImage {
        history_message_index: None,
        media_type,
        data,
        label: Some(path.to_string()),
        source: jcode_session_types::RenderedImageSource::ToolResult {
            tool_name: GENERATED_IMAGE_TOOL_NAME.to_string(),
        },
        anchor: Some(jcode_session_types::RenderedImageAnchor::ToolCall { id: id.to_string() }),
    })
}

fn generated_image_payload(path: &str, output_format: &str) -> Option<(String, String)> {
    let path_ref = Path::new(path);
    let metadata = std::fs::metadata(path_ref).ok()?;
    if !metadata.is_file() || metadata.len() > GENERATED_IMAGE_MAX_AUTO_VISION_BYTES {
        logging::warn(&format!(
            "skipping generated image payload path={path} is_file={} bytes={} limit={}",
            metadata.is_file(),
            metadata.len(),
            GENERATED_IMAGE_MAX_AUTO_VISION_BYTES
        ));
        return None;
    }

    let data = match std::fs::read(path_ref) {
        Ok(data) => data,
        Err(err) => {
            logging::error(&format!(
                "failed to read generated image path={path}: {err}"
            ));
            return None;
        }
    };
    // The media type comes from the bytes, not the extension or the requested
    // output format, and non-provider formats are converted (#1712).
    let image = match crate::image_normalize::normalize_image_bytes(data) {
        Ok(image) => image,
        Err(reason) => {
            logging::warn(&format!(
                "skipping generated image payload path={path} format={output_format}: {reason}"
            ));
            return None;
        }
    };
    let data_b64 = base64::engine::general_purpose::STANDARD.encode(&image.data);
    Some((image.media_type.to_string(), data_b64))
}
