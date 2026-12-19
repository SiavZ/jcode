// Purpose: Distinguish context overflow, oversized requests and rejected images, then trim tool results or replace image blocks.
// Invariants: Exclude rate limits from context recovery. Inspect shared blocks before mutating them and retain the newest tool image during decay.
// Outbound module/file tree:
// crates/jcode-compaction-core/src/recovery.rs
// ├── crates/jcode-compaction-core/src/lib.rs
// ├── crates/jcode-message-types/src/lib.rs
// └── crates/jcode-message-types/src/shared_content.rs
// Inbound consuming file tree:
// crates/jcode-compaction-core/src/recovery.rs
// ├── crates/jcode-compaction-core/src/image_rejection_tests.rs
// ├── crates/jcode-compaction-core/src/lib.rs
// ├── crates/jcode-compaction-core/src/tests.rs
// └── crates/jcode-tui/src/tui/app/helpers.rs
use super::truncate_str_boundary;
use jcode_message_types::{ContentBlock, Message};

pub fn emergency_truncate_tool_results(messages: &mut [Message], max_chars: usize) -> usize {
    let mut truncated = 0;

    for msg in messages.iter_mut() {
        for index in 0..msg.content.len() {
            if !matches!(&msg.content[index], ContentBlock::ToolResult { content, .. } if content.len() > max_chars)
            {
                continue;
            }
            let block = &mut msg.content[index];
            match block {
                ContentBlock::ToolResult { content, .. } if content.len() > max_chars => {
                    *content = emergency_truncated_tool_result(content, max_chars);
                    truncated += 1;
                }
                _ => {}
            }
        }
    }

    truncated
}

pub fn emergency_truncate_large_payloads(
    messages: &mut [Message],
    max_tool_result_chars: usize,
    max_image_chars: usize,
) -> usize {
    let mut truncated = 0;

    for msg in messages.iter_mut() {
        for index in 0..msg.content.len() {
            let needs_truncation = match &msg.content[index] {
                ContentBlock::ToolResult { content, .. } => content.len() > max_tool_result_chars,
                ContentBlock::Image { data, .. } => data.len() > max_image_chars,
                _ => false,
            };
            if !needs_truncation {
                continue;
            }
            let block = &mut msg.content[index];
            match block {
                ContentBlock::ToolResult { content, .. }
                    if content.len() > max_tool_result_chars =>
                {
                    *content = emergency_truncated_tool_result(content, max_tool_result_chars);
                    truncated += 1;
                }
                ContentBlock::Image { media_type, data } if data.len() > max_image_chars => {
                    let original_len = data.len();
                    let media_type = media_type.clone();
                    *block = ContentBlock::Text {
                        text: format!(
                            "[Image omitted during emergency context recovery: media_type={media_type}, original_base64_chars={original_len}. Rely on adjacent browser/tool text, screenshots saved to disk, or re-open/re-screenshot if visual details are needed.]"
                        ),
                        cache_control: None,
                    };
                    truncated += 1;
                }
                _ => {}
            }
        }
    }

    truncated
}

/// Whether a provider error is a deterministic rejection of an inline image
/// (a 400 `invalid_request_error` naming an image block: unsupported
/// `media_type`, undecodable data, dimension or animation limits). The same
/// history would be rejected on every retry, so the agent strips images and
/// retries once instead of leaving the session permanently broken (#1712).
pub fn is_image_rejection_error(error: &str) -> bool {
    let lower = error.to_ascii_lowercase();
    if is_request_payload_too_large_error(&lower) {
        return false;
    }
    let names_image_block = lower.contains(".image.source")
        || lower.contains(".image.")
        || lower.contains("image.source")
        || lower.contains("could not process image")
        || lower.contains("invalid image")
        || lower.contains("does not represent a valid image")
        || lower.contains("unsupported image")
        || lower.contains("image_parse_error")
        || lower.contains("invalid_image");
    let is_client_rejection = lower.contains("invalid_request_error")
        || lower.contains("invalid_image")
        || lower.contains("image_parse_error")
        || contains_independent_status_code(&lower, "400");
    names_image_block && is_client_rejection
}

/// Replace every inline image with a short text note. Used after a provider
/// rejected an image so the retried request carries none. Returns the number
/// of images replaced.
pub fn strip_all_images_in_contents<C: AsRef<[ContentBlock]> + AsMut<[ContentBlock]>>(
    contents: &mut [&mut C],
) -> usize {
    let mut stripped = 0;
    for content in contents.iter_mut() {
        for index in 0..content.as_ref().len() {
            if !matches!(&content.as_ref()[index], ContentBlock::Image { .. }) {
                continue;
            }
            let block = &mut content.as_mut()[index];
            if let ContentBlock::Image { media_type, .. } = block {
                let media_type = media_type.clone();
                *block = ContentBlock::Text {
                    text: format!(
                        "[Image omitted: the provider rejected an image in this conversation (media_type={media_type}). Re-open or re-screenshot it in PNG/JPEG if visual details are needed.]"
                    ),
                    cache_control: None,
                };
                stripped += 1;
            }
        }
    }
    stripped
}

fn has_explicit_context_marker(lower: &str) -> bool {
    lower.contains("context length")
        || lower.contains("context_length_exceeded")
        || lower.contains("prompt_too_large")
        || lower.contains("context is too large")
        || lower.contains("context window")
        || lower.contains("maximum context")
        || lower.contains("max context")
        || lower.contains("prompt is too long")
        || lower.contains("input is too long")
}

fn has_rate_limit_marker(lower: &str) -> bool {
    [
        "rate limit",
        "rate_limit",
        "too many requests",
        "tokens per min",
        "tokens/min",
    ]
    .iter()
    .any(|marker| lower.contains(marker))
        || has_http_status(lower, "429")
}

// Match a leading status or the HTTP/API error wrappers used by providers,
// not incidental numbers such as "token limit exceeded by 413 tokens".
fn has_http_status(lower: &str, code: &str) -> bool {
    lower.match_indices(code).any(|(i, _)| {
        let prefix = lower[..i].trim_end();
        let suffix = &lower[i + code.len()..];
        (prefix.is_empty()
            || ["http", "api error", "api error (", "status", "status:"]
                .iter()
                .any(|p| prefix.ends_with(p)))
            && !suffix.starts_with(|c: char| c.is_ascii_alphanumeric())
    })
}

/// Whether token compaction is appropriate, rather than shrinking the serialized
/// body or waiting for a provider rate limit to reset.
pub fn is_context_limit_error(error: &str) -> bool {
    let lower = error.to_ascii_lowercase();
    if has_rate_limit_marker(&lower) {
        return false;
    }
    if has_explicit_context_marker(&lower) {
        return true;
    }
    if has_payload_size_marker(&lower) {
        return false;
    }
    lower.contains("token limit")
        || lower.contains("too many tokens")
        || lower.contains("length limit")
        || lower.contains("maximum tokens")
        || (lower.contains("exceeded") && lower.contains("tokens"))
}

/// Whether a provider error indicates the *serialized request body* was too
/// large (HTTP 413), as distinct from exceeding the model's token context
/// window. Anthropic surfaces this as `request_too_large` / "Request exceeds the
/// maximum size" / "413 Payload Too Large"; OpenAI and gateways use similar
/// wording. This failure mode is dominated by inline base64 images, which the
/// token-budget accounting deliberately undercounts, so it needs a dedicated
/// byte-size recovery rather than ordinary context compaction.
pub fn is_request_payload_too_large_error(error: &str) -> bool {
    let lower = error.to_ascii_lowercase();
    !has_explicit_context_marker(&lower)
        && !has_rate_limit_marker(&lower)
        && has_payload_size_marker(&lower)
}

fn has_payload_size_marker(lower: &str) -> bool {
    lower.contains("request_too_large")
        || lower.contains("request too large")
        || lower.contains("payload too large")
        || lower.contains("request entity too large")
        || lower.contains("request exceeds the maximum size")
        || lower.contains("exceeds the maximum size")
        || has_http_status(lower, "413")
        // Preserve status-only upstream errors without treating a count of 413
        // tokens as the HTTP status in an otherwise ordinary token-limit error.
        || (contains_independent_status_code(lower, "413") && !lower.contains("tokens"))
}

/// Whether `haystack` contains `code` as a standalone status code rather than as
/// a fragment of a longer number (so "413" matches but "4130"/"version 4131"
/// does not). Mirrors the failover classifier's guard.
fn contains_independent_status_code(haystack: &str, code: &str) -> bool {
    let bytes = haystack.as_bytes();
    haystack.match_indices(code).any(|(start, _)| {
        let before_ok = start == 0 || !bytes[start - 1].is_ascii_digit();
        let end = start + code.len();
        let after_ok = end == bytes.len() || !bytes[end].is_ascii_digit();
        before_ok && after_ok
    })
}

/// Strip oversized inline images from `messages`, oldest-first, until the total
/// remaining base64 image payload fits within `target_total_chars`.
///
/// Unlike [`emergency_truncate_large_payloads`] (which is driven by the token
/// budget and replaces *every* image past a tiny per-image cap), this is the
/// byte-size recovery path for HTTP 413 "request too large" errors: it preserves
/// as many of the most recent images as the request size budget allows and only
/// drops the older ones. Each stripped image is replaced with a text marker so
/// the model still knows an image existed and where to recover it from.
///
/// Returns the number of images that were replaced with text markers.
pub fn emergency_strip_large_images(messages: &mut [Message], target_total_chars: usize) -> usize {
    let mut contents: Vec<_> = messages.iter_mut().map(|m| &mut m.content).collect();
    strip_large_images_in_contents(&mut contents, target_total_chars)
}

/// Core of [`emergency_strip_large_images`], operating directly on a slice of
/// content-block vectors so it can be reused for both provider `Message`s and
/// the session's stored-message representation (which share `ContentBlock`).
pub fn strip_large_images_in_contents<C: AsRef<[ContentBlock]> + AsMut<[ContentBlock]>>(
    contents: &mut [&mut C],
    target_total_chars: usize,
) -> usize {
    // Collect (content_index, block_index, payload_len) for every inline image,
    // in transcript order (oldest first).
    let mut images: Vec<(usize, usize, usize)> = Vec::new();
    let mut total: usize = 0;
    for (ci, content) in contents.iter().enumerate() {
        for (bi, block) in content.as_ref().iter().enumerate() {
            if let ContentBlock::Image { data, .. } = block {
                images.push((ci, bi, data.len()));
                total = total.saturating_add(data.len());
            }
        }
    }

    if total <= target_total_chars {
        return 0;
    }

    let mut stripped = 0;
    // Drop oldest images first until we're under budget (always keep trying even
    // if a single huge recent image alone exceeds the budget — better to ship a
    // request the provider might still trim than to give up entirely).
    for (ci, bi, payload_len) in images {
        if total <= target_total_chars {
            break;
        }
        let block = &mut contents[ci].as_mut()[bi];
        if let ContentBlock::Image { media_type, data } = block {
            let original_len = data.len();
            let media_type = media_type.clone();
            *block = ContentBlock::Text {
                text: format!(
                    "[Image omitted during request-size recovery: media_type={media_type}, original_base64_chars={original_len}. The request body exceeded the provider size limit; older images were dropped. Rely on adjacent browser/tool text, screenshots saved to disk, or re-open/re-screenshot if visual details are needed.]"
                ),
                cache_control: None,
            };
            total = total.saturating_sub(payload_len);
            stripped += 1;
        }
    }

    stripped
}

/// Trigger on actual byte pressure, not image count, to preserve cached history.
pub const TOOL_IMAGE_DECAY_TRIGGER_CHARS: usize = 48 * 1024 * 1024;

/// After decay, the retained tool-result images fit within this many base64
/// characters, except that the newest image is always kept regardless of size.
pub const TOOL_IMAGE_DECAY_KEEP_CHARS: usize = 24 * 1024 * 1024;

/// Bound the inline image payload that tool results (screenshots from the
/// computer and browser tools) accumulate in a transcript.
///
/// Only images in messages that carry a `ToolResult` are considered, so images
/// the user pasted are untouched. Nothing happens until the tool images exceed
/// [`TOOL_IMAGE_DECAY_TRIGGER_CHARS`]. Older images outside the retained byte
/// budget ([`TOOL_IMAGE_DECAY_KEEP_CHARS`]) are replaced with a short text
/// marker. The newest image always survives so the model still sees the
/// screenshot it just asked for.
///
/// Returns the number of images replaced.
pub fn decay_old_tool_images_in_contents<C: AsRef<[ContentBlock]> + AsMut<[ContentBlock]>>(
    contents: &mut [&mut C],
) -> usize {
    let mut images: Vec<(usize, usize, usize)> = Vec::new();
    let mut total: usize = 0;
    for (ci, content) in contents.iter().enumerate() {
        if !content
            .as_ref()
            .iter()
            .any(|block| matches!(block, ContentBlock::ToolResult { .. }))
        {
            continue;
        }
        for (bi, block) in content.as_ref().iter().enumerate() {
            if let ContentBlock::Image { data, .. } = block {
                images.push((ci, bi, data.len()));
                total = total.saturating_add(data.len());
            }
        }
    }

    if total <= TOOL_IMAGE_DECAY_TRIGGER_CHARS {
        return 0;
    }

    let mut kept_any = false;
    let mut kept_chars = 0usize;
    let mut stripped = 0usize;
    for (ci, bi, payload_len) in images.into_iter().rev() {
        let keep =
            !kept_any || kept_chars.saturating_add(payload_len) <= TOOL_IMAGE_DECAY_KEEP_CHARS;
        if keep {
            kept_any = true;
            kept_chars = kept_chars.saturating_add(payload_len);
            continue;
        }
        let block = &mut contents[ci].as_mut()[bi];
        if let ContentBlock::Image { media_type, data } = block {
            let text = format!(
                "[Older tool screenshot omitted from history to bound transcript size: media_type={media_type}, original_base64_chars={}. Rely on adjacent tool text, or take a new screenshot if visual details are needed.]",
                data.len()
            );
            *block = ContentBlock::Text {
                text,
                cache_control: None,
            };
            stripped += 1;
        }
    }
    stripped
}

pub fn emergency_truncated_tool_result(content: &str, max_chars: usize) -> String {
    let original_len = content.len();
    let keep_head = max_chars / 2;
    let keep_tail = max_chars / 4;
    let head = truncate_str_boundary(content, keep_head);
    let tail = tail_str_boundary(content, keep_tail);
    let truncated_len = original_len.saturating_sub(head.len() + tail.len());
    format!(
        "{}\n\n... [{} chars truncated for context recovery] ...\n\n{}",
        head, truncated_len, tail,
    )
}

pub fn tail_str_boundary(value: &str, max_bytes: usize) -> &str {
    if value.len() <= max_bytes {
        return value;
    }
    let mut start = value.len().saturating_sub(max_bytes);
    while start < value.len() && !value.is_char_boundary(start) {
        start += 1;
    }
    &value[start..]
}
