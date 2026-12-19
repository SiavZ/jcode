// Purpose: Decode images under allocation limits and produce base64 JPEG thumbnails.
// Invariants: Return no image on codec failure and halve oversized encodings until they fit 256 KiB.
// Outbound module/file tree:
// crates/jcode-base/src/mobile_sync/thumbnail.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/mobile_sync.rs
// ├── crates/jcode-base/src/mobile_sync/thumbnail_half.rs
// ├── crates/jcode-base/src/mobile_sync/thumbnail_identity.rs
// ├── external: base64 [runtime]
// └── external: image [runtime]
// Inbound consuming file tree:
// crates/jcode-base/src/mobile_sync/thumbnail.rs
// ├── crates/jcode-base/src/mobile_sync.rs
// ├── crates/jcode-base/src/mobile_sync/thumbnail_pipeline_tests.rs
// ├── crates/jcode-base/src/mobile_sync/wire_payload.rs
// └── crates/jcode-base/src/mobile_sync_thumbnail_cache.rs
use super::WireImage;

#[path = "thumbnail_identity.rs"]
mod thumbnail_identity;

#[path = "thumbnail_half.rs"]
mod thumbnail_half;

pub(super) fn image_thumbnail(reader: impl std::io::BufRead + std::io::Seek) -> Option<WireImage> {
    use base64::Engine;
    let mut reader = match image::ImageReader::new(reader).with_guessed_format() {
        Ok(reader) => reader,
        Err(error) => {
            crate::logging::debug(&format!("Cannot identify mobile thumbnail format: {error}"));
            return None;
        }
    };
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(8192);
    limits.max_image_height = Some(8192);
    limits.max_alloc = Some(128 * 1024 * 1024);
    reader.limits(limits);
    let mut thumbnail = match reader.decode() {
        Ok(image) => thumbnail_identity::thumbnail_rgb(image),
        Err(error) => {
            crate::logging::debug(&format!("Cannot decode mobile thumbnail: {error}"));
            return None;
        }
    };
    loop {
        let mut bytes = Vec::new();
        if let Err(error) = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut bytes, 75)
            .encode_image(&thumbnail)
        {
            crate::logging::debug(&format!("Cannot encode mobile thumbnail: {error}"));
            return None;
        }
        if bytes.len() <= 256 * 1024 {
            return Some(WireImage {
                media_type: "image/jpeg".into(),
                data: base64::engine::general_purpose::STANDARD.encode(bytes),
            });
        }
        thumbnail = thumbnail_half::half(&thumbnail);
    }
}
