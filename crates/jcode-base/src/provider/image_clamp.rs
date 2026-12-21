// Purpose: Omit unsupported images and normalize outbound image dimensions, format and encoded size.
// Invariants: Avoid cloning unchanged histories. Preserve tool-result associations when an image must be omitted.
// Outbound module/file tree:
// crates/jcode-base/src/provider/image_clamp.rs
// ├── crates/jcode-base/src/image_normalize.rs
// ├── crates/jcode-base/src/provider/image_clamp/tests.rs
// ├── crates/jcode-message-types/src/lib.rs
// ├── external: base64 [runtime]
// ├── external: image [runtime]
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-base/src/provider/image_clamp.rs
// ├── crates/jcode-base/src/provider/completion.rs
// ├── crates/jcode-base/src/provider/image_clamp/tests.rs
// ├── crates/jcode-base/src/provider/mod.rs
// └── crates/jcode-base/tests/image_preflight_probe.rs
//! Clamp outbound image dimensions before sending a request to a provider.
//!
//! Anthropic's Messages API enforces a per-image pixel cap that depends on how
//! many images the request carries:
//!
//! | images in request | max edge per image |
//! | ------------------ | ------------------ |
//! | `> 20`             | `2000px`           |
//! | `<= 20`            | `8000px`           |
//!
//! jcode previously only enforced a 20 MB byte cap when reading images and
//! never clamped pixel dimensions, so a session that accumulated more than ~20
//! large screenshots would fail on resume with:
//!
//! ```text
//! image dimensions exceed max allowed size for many-image requests: 2000 pixels
//! ```
//!
//! This module downscales oversized images (preserving aspect ratio) so the
//! request stays within provider per-image limits. The clamp runs at the
//! `MultiProvider` chokepoint, so every provider benefits and the limits only
//! ever shrink genuinely oversized images. See issue #381.
//!
//! Separately from pixel dimensions, Anthropic also rejects any single image
//! whose **base64 payload** exceeds 10 MB, regardless of how many images the
//! request carries:
//!
//! ```text
//! image exceeds 10 MB maximum: 24621232 bytes > 10485760 bytes
//! ```
//!
//! A screenshot can stay well under the pixel cap yet still blow past this byte
//! cap (e.g. a large, high-detail PNG). When that happens we re-encode the
//! image as JPEG and progressively downscale it until its base64 payload fits
//! within budget.

use base64::Engine as _;
use jcode_message_types::{ContentBlock, Message};

use crate::image_normalize::{normalize_image_bytes, sniff_provider_media_type};

/// Prefix of the label the agent emits after an image attached to a tool
/// result (see `agent::tools`). Folded together with an omitted image.
const TOOL_IMAGE_LABEL_PREFIX: &str = "[Attached image associated with the preceding tool result: ";

/// Anthropic requires parallel results to be contiguous. Fold the note into
/// the preceding result and report whether it also consumed an image label.
fn append_image_note(result: &mut String, marker: &str, next: Option<&ContentBlock>) -> bool {
    if !result.is_empty() {
        result.push('\n');
    }
    result.push_str(marker);
    if let Some(ContentBlock::Text { text, .. }) = next
        && text.starts_with(TOOL_IMAGE_LABEL_PREFIX)
    {
        result.push('\n');
        result.push_str(text);
        return true;
    }
    false
}

/// Replace a rejected image in an already detached request. Return the next index.
fn omit_image_block(content: &mut Vec<ContentBlock>, index: usize, marker: String) -> usize {
    let (prefix, tail) = content.split_at_mut(index);
    if let Some(ContentBlock::ToolResult {
        content: result, ..
    }) = prefix.last_mut()
    {
        let label = append_image_note(result, &marker, tail.get(1));
        content.drain(index..index + 1 + usize::from(label));
        index
    } else {
        tail[0] = ContentBlock::Text {
            text: marker,
            cache_control: None,
        };
        index + 1
    }
}

/// Rebuild only affected bodies. Mutating SharedContent in place would copy
/// every multi-megabyte base64 string just to throw it away on each request.
pub(crate) fn omit_oldest_images(
    messages: &mut [Message],
    mut count: usize,
    marker: impl Fn(&str) -> String,
) {
    for message in messages {
        if count == 0 {
            break;
        }
        if !message
            .content
            .iter()
            .any(|b| matches!(b, ContentBlock::Image { .. }))
        {
            continue;
        }
        let mut output = Vec::with_capacity(message.content.len());
        let mut blocks = message.content.iter().peekable();
        while let Some(block) = blocks.next() {
            if count > 0
                && let ContentBlock::Image { media_type, .. } = block
            {
                count -= 1;
                let text = marker(media_type);
                if let Some(ContentBlock::ToolResult { content, .. }) = output.last_mut() {
                    if append_image_note(content, &text, blocks.peek().copied()) {
                        blocks.next();
                    }
                } else {
                    output.push(ContentBlock::Text {
                        text,
                        cache_control: None,
                    });
                }
            } else {
                output.push(block.clone());
            }
        }
        message.content = output.into();
    }
}

/// Build a request-safe copy of `messages` when the selected provider/model
/// cannot accept image input. Replacing each image with a small textual marker
/// preserves message and tool-call ordering while ensuring no encoded image
/// data reaches a text-only provider. Returns `None` when no rewrite is needed
/// so vision-capable and image-free requests avoid cloning their history.
pub(crate) fn filter_unsupported_outbound_images(
    messages: &[Message],
    supports_image_input: bool,
) -> Option<Vec<Message>> {
    if supports_image_input
        || !messages
            .iter()
            .flat_map(|message| message.content.iter())
            .any(|block| matches!(block, ContentBlock::Image { .. }))
    {
        return None;
    }

    let mut filtered = messages.to_vec();
    omit_oldest_images(&mut filtered, usize::MAX, |media_type| {
        format!(
            "[Image omitted: this provider/model does not support image input; media_type={media_type}]"
        )
    });
    Some(filtered)
}

/// Max edge (px) allowed when a request carries more than this many images.
pub(crate) const MANY_IMAGE_THRESHOLD: usize = 20;
/// Per-image max edge when a request carries `> MANY_IMAGE_THRESHOLD` images.
const MANY_IMAGE_MAX_EDGE: u32 = 2000;
/// Per-image max edge when a request carries `<= MANY_IMAGE_THRESHOLD` images.
const FEW_IMAGE_MAX_EDGE: u32 = 8000;
/// Hard per-image base64 byte cap enforced by Anthropic's Messages API. Any
/// single image whose base64 string is larger than this is rejected outright.
const IMAGE_BASE64_BYTE_LIMIT: usize = 10 * 1024 * 1024;
/// Target base64 size we re-encode oversized images down to. Kept a little
/// under the hard limit so we always land safely inside the cap.
const IMAGE_BASE64_BYTE_TARGET: usize = 9 * 1024 * 1024;

/// Inspect `messages` and, if any `ContentBlock::Image` exceeds the per-image
/// edge limit implied by the total image count, or the per-image base64 byte
/// cap, return a clamped clone of the messages. Returns `None` when no
/// downscaling is required so the common path avoids cloning the (potentially
/// large) message vector.
pub(crate) fn clamp_outbound_images(messages: &[Message]) -> Option<Vec<Message>> {
    let image_count = messages
        .iter()
        .flat_map(|m| m.content.iter())
        .filter(|b| matches!(b, ContentBlock::Image { .. }))
        .count();
    if image_count == 0 {
        return None;
    }

    let max_edge = if image_count > MANY_IMAGE_THRESHOLD {
        MANY_IMAGE_MAX_EDGE
    } else {
        FEW_IMAGE_MAX_EDGE
    };

    // Cheap pre-scan: the base64 byte check is just a string length, the
    // dimension probe is header-only, and the media-type sniff only reads a
    // handful of magic bytes. Only do the expensive decode/clone when at least
    // one image actually exceeds a limit or carries a mismatched media type.
    let needs_change = messages
        .iter()
        .flat_map(|m| m.content.iter())
        .filter_map(|b| match b {
            ContentBlock::Image { media_type, data } => Some((media_type, data)),
            _ => None,
        })
        .any(|(media_type, data)| {
            data.len() > IMAGE_BASE64_BYTE_LIMIT
                || decoded_image_needs_change(media_type, data, max_edge)
        });
    if !needs_change {
        return None;
    }

    let mut clamped = messages.to_vec();
    let mut changed = false;
    for message in &mut clamped {
        let mut index = 0;
        while index < message.content.len() {
            if let ContentBlock::Image { media_type, data } = &mut message.content[index] {
                // Formats no provider accepts (BMP, ICO, TIFF, HEIC, ...) are
                // converted to PNG when possible and otherwise replaced by a
                // text marker. This only rewrites the request copy, so it also
                // un-sticks sessions whose history already holds such an image
                // (#1712).
                match ensure_provider_format(media_type, data) {
                    Ok(converted) => changed |= converted,
                    Err(reason) => {
                        let marker = format!("[Image omitted: {media_type} {reason}]");
                        index = omit_image_block(&mut message.content, index, marker);
                        changed = true;
                        continue;
                    }
                }
                // Correct a mismatched label first (e.g. JPEG bytes tagged as
                // `image/png`) so downstream re-encoding decisions and the wire
                // payload agree. Providers reject a request outright when the
                // declared media type disagrees with the image's magic bytes.
                if reconcile_media_type(media_type, data) {
                    changed = true;
                }
                if clamp_image_block(media_type, data, max_edge) {
                    changed = true;
                }
            }
            index += 1;
        }
    }

    changed.then_some(clamped)
}

/// True when the block cannot go on the wire as-is: the payload is not valid
/// base64, its bytes are not a provider-accepted format, or the declared
/// `media_type` disagrees with the magic bytes.
/// Decode once for both header checks. In-limit images previously allocated and
/// decoded their entire base64 payload twice even though only headers are read.
fn decoded_image_needs_change(media_type: &str, data_b64: &str, max_edge: u32) -> bool {
    let Some(bytes) = decode_b64(data_b64) else {
        return true;
    };
    if probe_dimensions(&bytes).is_none_or(|(w, h)| w > max_edge || h > max_edge) {
        return true;
    }
    match sniff_provider_media_type(&bytes) {
        Some(actual) => !media_type.eq_ignore_ascii_case(actual),
        None => true,
    }
}

#[cfg(test)]
#[allow(dead_code)] // Called by the isolated integration benchmark.
pub(super) fn preflight_probe(media: &str, data: Option<&str>, baseline: bool) -> bool {
    let Some(data) = data else { return false };
    data.len() > IMAGE_BASE64_BYTE_LIMIT
        || if baseline {
            image_exceeds_edge(data, 8000) || format_needs_fix(media, data)
        } else {
            decoded_image_needs_change(media, data, 8000)
        }
}

#[cfg(test)]
fn format_needs_fix(media_type: &str, data_b64: &str) -> bool {
    let Some(bytes) = decode_b64(data_b64) else {
        return true;
    };
    match sniff_provider_media_type(&bytes) {
        Some(actual) => !media_type.eq_ignore_ascii_case(actual),
        None => true,
    }
}

/// Make sure the payload is a provider-accepted format. Returns `Ok(true)` when
/// it was converted (to PNG), `Ok(false)` when it already was, and `Err` with a
/// reason when it cannot be sent at all.
fn ensure_provider_format(media_type: &mut String, data: &mut String) -> Result<bool, String> {
    let Some(bytes) = decode_b64(data) else {
        return Err("data is not valid base64, so it cannot be sent to the model".into());
    };
    if sniff_provider_media_type(&bytes).is_some() {
        return Ok(false);
    }
    let image = normalize_image_bytes(bytes)?;
    *media_type = image.media_type.to_string();
    *data = base64::engine::general_purpose::STANDARD.encode(&image.data);
    Ok(true)
}

/// Rewrite `media_type` to match the payload's magic bytes when they disagree.
/// Returns `true` only when the label was actually corrected.
fn reconcile_media_type(media_type: &mut String, data_b64: &str) -> bool {
    let Some(bytes) = decode_b64(data_b64) else {
        return false;
    };
    match sniff_provider_media_type(&bytes) {
        Some(actual) if !media_type.eq_ignore_ascii_case(actual) => {
            *media_type = actual.to_string();
            true
        }
        _ => false,
    }
}

/// Return true when the base64-encoded image's larger edge exceeds `max_edge`,
/// using a cheap header-only dimension probe. When the dimensions cannot be
/// determined cheaply, returns true so the full decode path can make the final
/// decision (and skip re-encoding if it turns out to be within limits).
fn image_exceeds_edge(data_b64: &str, max_edge: u32) -> bool {
    match decode_b64(data_b64) {
        Some(bytes) => match probe_dimensions(&bytes) {
            Some((w, h)) => w > max_edge || h > max_edge,
            // Unknown format/dimensions: let the decode path decide.
            None => true,
        },
        None => false,
    }
}

/// Clamp a single image block in place so it satisfies both the per-image edge
/// limit and the per-image base64 byte cap. Updates `media_type`/`data` and
/// returns `true` only when the image was actually rewritten; returns `false`
/// (leaving the block untouched) when no change is needed or the image cannot be
/// processed.
fn clamp_image_block(media_type: &mut String, data: &mut String, max_edge: u32) -> bool {
    let probe_exceeds_edge = image_exceeds_edge(data, max_edge);
    let exceeds_bytes = data.len() > IMAGE_BASE64_BYTE_LIMIT;
    if !probe_exceeds_edge && !exceeds_bytes {
        return false;
    }

    let Some(bytes) = decode_b64(data) else {
        return false;
    };
    let Ok(img) = image::load_from_memory(&bytes) else {
        return false;
    };

    let (w, h) = (img.width(), img.height());
    let exceeds_edge = w > max_edge || h > max_edge;
    // The header probe is conservative (it reports unknown formats as "too
    // large"); bail out cheaply once we know the real dimensions are fine and
    // the byte budget is satisfied.
    if !exceeds_edge && !exceeds_bytes {
        return false;
    }

    // Stage 1: clamp pixel dimensions. `resize` preserves aspect ratio.
    let img = if exceeds_edge {
        img.resize(max_edge, max_edge, image::imageops::FilterType::Lanczos3)
    } else {
        img
    };

    // Stage 2: enforce the byte budget. When the payload is too large we
    // re-encode as JPEG (far smaller than PNG for screenshots/photos) and
    // progressively downscale until it fits.
    if exceeds_bytes {
        if let Some(encoded) = encode_within_byte_budget(&img, IMAGE_BASE64_BYTE_TARGET) {
            *media_type = "image/jpeg".to_string();
            *data = encoded;
            return true;
        }
        return false;
    }

    // Edge-only clamp: re-encode in the original format at the reduced size.
    match encode_same_format(media_type, &img) {
        Some(encoded) => {
            *data = encoded;
            true
        }
        None => false,
    }
}

/// Re-encode `img` in the format implied by `media_type` (JPEG for
/// jpeg/jpg, PNG otherwise) and return the base64 payload.
fn encode_same_format(media_type: &str, img: &image::DynamicImage) -> Option<String> {
    let format = if media_type.eq_ignore_ascii_case("image/jpeg")
        || media_type.eq_ignore_ascii_case("image/jpg")
    {
        image::ImageFormat::Jpeg
    } else {
        image::ImageFormat::Png
    };

    let mut out = std::io::Cursor::new(Vec::new());
    if format == image::ImageFormat::Jpeg {
        // JPEG cannot encode an alpha channel; flatten to RGB first.
        image::DynamicImage::ImageRgb8(img.to_rgb8())
            .write_to(&mut out, format)
            .ok()?;
    } else {
        img.write_to(&mut out, format).ok()?;
    }
    Some(base64::engine::general_purpose::STANDARD.encode(out.into_inner()))
}

/// Encode `img` as JPEG, shrinking it until the resulting base64 payload is
/// `<= target_b64_bytes`. Returns `None` if it cannot be brought under budget.
fn encode_within_byte_budget(img: &image::DynamicImage, target_b64_bytes: usize) -> Option<String> {
    let mut current = img.clone();
    for _ in 0..10 {
        let raw = encode_jpeg(&current)?;
        if base64_len(raw.len()) <= target_b64_bytes {
            return Some(base64::engine::general_purpose::STANDARD.encode(raw));
        }

        // base64 length tracks encoded bytes, which scale roughly with pixel
        // area, so shrink each edge by ~sqrt(target / current). Clamp the ratio
        // so we always make progress without overshooting to a 1px thumbnail.
        let ratio = (target_b64_bytes as f64 / base64_len(raw.len()) as f64)
            .sqrt()
            .clamp(0.1, 0.9);
        let nw = ((current.width() as f64 * ratio).round() as u32).max(1);
        let nh = ((current.height() as f64 * ratio).round() as u32).max(1);
        if nw == current.width() && nh == current.height() {
            break;
        }
        current = current.resize(nw, nh, image::imageops::FilterType::Triangle);
    }

    // Final check at the smallest size reached.
    let raw = encode_jpeg(&current)?;
    (base64_len(raw.len()) <= target_b64_bytes)
        .then(|| base64::engine::general_purpose::STANDARD.encode(raw))
}

/// Encode an image as JPEG bytes (flattening any alpha channel to RGB).
fn encode_jpeg(img: &image::DynamicImage) -> Option<Vec<u8>> {
    let mut out = std::io::Cursor::new(Vec::new());
    image::DynamicImage::ImageRgb8(img.to_rgb8())
        .write_to(&mut out, image::ImageFormat::Jpeg)
        .ok()?;
    Some(out.into_inner())
}

/// Length of the standard base64 encoding (with padding) of `n` raw bytes.
fn base64_len(n: usize) -> usize {
    n.div_ceil(3) * 4
}

fn decode_b64(data_b64: &str) -> Option<Vec<u8>> {
    base64::engine::general_purpose::STANDARD
        .decode(data_b64.trim())
        .ok()
}

/// Cheap header-only dimension probe for PNG/JPEG/GIF, mirroring the probe used
/// when reading images. Returns `None` for unknown formats.
fn probe_dimensions(data: &[u8]) -> Option<(u32, u32)> {
    // PNG: signature + IHDR chunk.
    if data.len() > 24 && &data[0..8] == b"\x89PNG\r\n\x1a\n" {
        let width = u32::from_be_bytes([data[16], data[17], data[18], data[19]]);
        let height = u32::from_be_bytes([data[20], data[21], data[22], data[23]]);
        return Some((width, height));
    }

    // JPEG: scan for SOF0/SOF2 markers.
    if data.len() > 2 && data[0] == 0xFF && data[1] == 0xD8 {
        let mut i = 2;
        while i + 9 < data.len() {
            if data[i] != 0xFF {
                i += 1;
                continue;
            }
            let marker = data[i + 1];
            if marker == 0xC0 || marker == 0xC2 {
                let height = u16::from_be_bytes([data[i + 5], data[i + 6]]) as u32;
                let width = u16::from_be_bytes([data[i + 7], data[i + 8]]) as u32;
                return Some((width, height));
            }
            if i + 3 < data.len() {
                let len = u16::from_be_bytes([data[i + 2], data[i + 3]]) as usize;
                i += 2 + len;
            } else {
                break;
            }
        }
    }

    // GIF: header carries dimensions directly.
    if data.len() > 10 && (&data[0..6] == b"GIF87a" || &data[0..6] == b"GIF89a") {
        let width = u16::from_le_bytes([data[6], data[7]]) as u32;
        let height = u16::from_le_bytes([data[8], data[9]]) as u32;
        return Some((width, height));
    }

    None
}

#[cfg(test)]
#[path = "image_clamp/tests.rs"]
mod tests;
