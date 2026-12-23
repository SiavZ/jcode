// Purpose: Encode resized images in the requested format or shrink JPEG output to fit a base64 byte budget.
// Invariants: Flatten alpha for JPEG, count base64 padding and return no payload if the final attempt still exceeds the target.
// Outbound module/file tree:
// crates/jcode-base/src/provider/image_clamp/encode.rs
// ├── external: base64 [runtime]
// ├── external: image [runtime]
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-base/src/provider/image_clamp/encode.rs
// └── crates/jcode-base/src/provider/image_clamp.rs
use base64::Engine as _;

/// Re-encode `img` in the format implied by `media_type` (JPEG for
/// jpeg/jpg, PNG otherwise) and return the base64 payload.
pub(super) fn encode_same_format(media_type: &str, img: &image::DynamicImage) -> Option<String> {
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
pub(super) fn encode_within_byte_budget(
    img: &image::DynamicImage,
    target_b64_bytes: usize,
) -> Option<String> {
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
