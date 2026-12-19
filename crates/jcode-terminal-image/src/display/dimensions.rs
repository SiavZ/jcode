// Purpose: Read PNG, JPEG, GIF and WebP dimensions and fit image aspect ratios to terminal cells.
// Invariants: Check header bounds before indexing and use bounded fallback sizes for unknown dimensions.
// Outbound module/file tree:
// crates/jcode-terminal-image/src/display/dimensions.rs
// └── none
// Inbound consuming file tree:
// crates/jcode-terminal-image/src/display/dimensions.rs
// ├── crates/jcode-terminal-image/src/display.rs
// └── crates/jcode-terminal-image/src/display/tests.rs
/// Get image dimensions from raw data
pub(super) fn get_image_dimensions(data: &[u8]) -> Option<(u32, u32)> {
    // PNG: check signature and parse IHDR chunk
    if data.len() > 24 && &data[0..8] == b"\x89PNG\r\n\x1a\n" {
        let width = u32::from_be_bytes([data[16], data[17], data[18], data[19]]);
        let height = u32::from_be_bytes([data[20], data[21], data[22], data[23]]);
        return Some((width, height));
    }

    // JPEG: look for SOF0/SOF2 markers
    if data.len() > 2 && data[0] == 0xFF && data[1] == 0xD8 {
        let mut i = 2;
        while i + 9 < data.len() {
            if data[i] != 0xFF {
                i += 1;
                continue;
            }
            let marker = data[i + 1];
            // SOF0 (baseline) or SOF2 (progressive)
            if marker == 0xC0 || marker == 0xC2 {
                let height = u16::from_be_bytes([data[i + 5], data[i + 6]]) as u32;
                let width = u16::from_be_bytes([data[i + 7], data[i + 8]]) as u32;
                return Some((width, height));
            }
            // Skip to next marker
            if i + 3 < data.len() {
                let len = u16::from_be_bytes([data[i + 2], data[i + 3]]) as usize;
                i += 2 + len;
            } else {
                break;
            }
        }
    }

    // GIF: parse header
    if data.len() > 10 && (&data[0..6] == b"GIF87a" || &data[0..6] == b"GIF89a") {
        let width = u16::from_le_bytes([data[6], data[7]]) as u32;
        let height = u16::from_le_bytes([data[8], data[9]]) as u32;
        return Some((width, height));
    }

    // WebP: parse RIFF header
    if data.len() > 30 && &data[0..4] == b"RIFF" && &data[8..12] == b"WEBP" {
        // VP8 chunk
        if &data[12..16] == b"VP8 " && data.len() > 30 {
            // VP8 bitstream starts at offset 23, dimensions at offset 26
            if data[23] == 0x9D && data[24] == 0x01 && data[25] == 0x2A {
                let width = (u16::from_le_bytes([data[26], data[27]]) & 0x3FFF) as u32;
                let height = (u16::from_le_bytes([data[28], data[29]]) & 0x3FFF) as u32;
                return Some((width, height));
            }
        }
        // VP8L (lossless)
        if &data[12..16] == b"VP8L" && data.len() > 25 {
            let bits = u32::from_le_bytes([data[21], data[22], data[23], data[24]]);
            let width = (bits & 0x3FFF) + 1;
            let height = ((bits >> 14) & 0x3FFF) + 1;
            return Some((width, height));
        }
    }

    None
}

/// Calculate display size maintaining aspect ratio
pub(super) fn calculate_display_size(
    img_width: u32,
    img_height: u32,
    max_cols: u16,
    max_rows: u16,
) -> (u16, u16) {
    if img_width == 0 || img_height == 0 {
        return (max_cols.min(40), max_rows.min(20));
    }

    // Terminal cells are typically ~2:1 aspect ratio (taller than wide)
    // So we need to account for that when calculating display size
    let cell_aspect = 2.0; // height/width ratio of a terminal cell

    let img_aspect = img_width as f64 / img_height as f64;
    let max_width = max_cols as f64;
    let max_height = max_rows as f64 * cell_aspect; // Convert rows to "width units"

    let (display_width, display_height) = if img_aspect > max_width / max_height {
        // Image is wider than available space
        (max_width, max_width / img_aspect)
    } else {
        // Image is taller than available space
        (max_height * img_aspect, max_height)
    };

    (
        (display_width as u16).max(10),
        (display_height / cell_aspect) as u16, // Convert back to rows
    )
}
