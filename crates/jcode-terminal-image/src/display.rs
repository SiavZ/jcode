// Purpose: Detect Kitty, iTerm2 or Sixel and emit the selected protocol to terminal stdout.
// Invariants: Check terminal support before reading the image, require iTerm2 opt-in and propagate file and output errors.
// Outbound module/file tree:
// crates/jcode-terminal-image/src/display.rs
// ├── crates/jcode-env/src/lib.rs
// ├── crates/jcode-terminal-image/src/display/dimensions.rs
// ├── crates/jcode-terminal-image/src/display/tests.rs
// ├── external: ImageMagick convert [runtime]
// ├── external: base64 [runtime]
// ├── external: crossterm [runtime]
// ├── external: std::fs [runtime]
// └── external: std::io [runtime]
// Inbound consuming file tree:
// crates/jcode-terminal-image/src/display.rs
// ├── crates/jcode-terminal-image/src/display/tests.rs
// └── crates/jcode-terminal-image/src/lib.rs
//! Terminal image display support
//!
//! Supports Kitty graphics protocol (Kitty, Ghostty, Handterm), iTerm2 inline images,
//! and Sixel graphics (xterm, foot, mlterm, WezTerm).
//! Falls back to a simple placeholder if no image protocol is available.

use base64::{Engine, engine::general_purpose::STANDARD as BASE64};
use std::io::{self, IsTerminal, Write};
use std::path::Path;
use std::sync::LazyLock;

/// Cache whether ImageMagick is available for Sixel conversion
static HAS_IMAGEMAGICK: LazyLock<bool> = LazyLock::new(|| {
    jcode_env::command("convert")
        .arg("--version")
        .output()
        .map(|o| o.status.success())
        .unwrap_or(false)
});

/// Terminal image protocol support
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum ImageProtocol {
    /// Kitty graphics protocol (most feature-rich)
    Kitty,
    /// iTerm2 inline images
    ITerm2,
    /// Sixel graphics (xterm, foot, mlterm, WezTerm)
    Sixel,
    /// No image support
    None,
}

impl ImageProtocol {
    /// Detect the best available image protocol for the current terminal
    pub fn detect() -> Self {
        // Check for Kitty first (most capable)
        if jcode_env::var("KITTY_WINDOW_ID").is_ok() {
            return Self::Kitty;
        }

        // Check TERM for Kitty-compatible terminals.
        if let Ok(term) = jcode_env::var("TERM")
            && is_kitty_terminal_name(&term)
        {
            return Self::Kitty;
        }

        // Check TERM_PROGRAM for Kitty-compatible terminals.
        if let Ok(term_program) = jcode_env::var("TERM_PROGRAM") {
            if is_kitty_terminal_name(&term_program) {
                return Self::Kitty;
            }
            if term_program == "iTerm.app" {
                return iterm2_protocol();
            }
            // WezTerm supports Sixel
            if term_program == "WezTerm" {
                return Self::Sixel;
            }
        }

        // Check LC_TERMINAL for iTerm2
        if let Ok(lc_terminal) = jcode_env::var("LC_TERMINAL")
            && lc_terminal == "iTerm2"
        {
            return iterm2_protocol();
        }

        // Check for Sixel-capable terminals
        if Self::detect_sixel() {
            return Self::Sixel;
        }

        Self::None
    }

    /// Detect if terminal supports Sixel graphics
    fn detect_sixel() -> bool {
        // Only enable Sixel if we have ImageMagick to do the conversion
        if !*HAS_IMAGEMAGICK {
            return false;
        }

        if let Ok(term) = jcode_env::var("TERM") {
            let term_lower = term.to_lowercase();
            // Known Sixel-capable terminals
            if term_lower.contains("xterm")
                || term_lower.contains("foot")
                || term_lower.contains("mlterm")
                || term_lower.contains("yaft")
                || term_lower.contains("mintty")
                || term_lower.contains("contour")
            {
                return true;
            }
        }

        // Check TERM_PROGRAM for other Sixel terminals
        if let Ok(prog) = jcode_env::var("TERM_PROGRAM")
            && (prog == "mintty" || prog == "contour")
        {
            return true;
        }

        false
    }

    /// Check if image display is supported
    pub fn is_supported(&self) -> bool {
        *self != Self::None
    }
}

/// Terminal multiplexer escape wrapping, mirroring ratatui-image's
/// `Parser::escape_tmux`. tmux swallows unknown OSC/APC sequences unless they
/// are wrapped in its passthrough form with doubled escapes, which silently
/// drops image payloads (or leaks them as garbage text) inside tmux.
fn escape_tmux(is_tmux: bool) -> (&'static str, &'static str, &'static str) {
    if is_tmux {
        ("\x1bPtmux;", "\x1b\x1b", "\x1b\\")
    } else {
        ("", "\x1b", "")
    }
}

fn in_tmux() -> bool {
    jcode_env::var("TMUX").is_ok_and(|v| !v.trim().is_empty())
        || jcode_env::var("TERM").is_ok_and(|t| t.starts_with("tmux"))
}

/// iTerm2's inline-image protocol corrupts jcode's TUI output in real iTerm2,
/// so image display is disabled there unless the user opts back in with
/// `JCODE_ITERM2_IMAGES=1`.
fn iterm2_images_enabled() -> bool {
    matches!(
        jcode_env::var("JCODE_ITERM2_IMAGES")
            .unwrap_or_default()
            .trim()
            .to_ascii_lowercase()
            .as_str(),
        "1" | "true" | "yes" | "on"
    )
}

fn iterm2_protocol() -> ImageProtocol {
    if iterm2_images_enabled() {
        ImageProtocol::ITerm2
    } else {
        ImageProtocol::None
    }
}

fn is_kitty_terminal_name(value: &str) -> bool {
    let value = value.to_ascii_lowercase();
    value.contains("kitty")
        || value.contains("ghostty")
        || value.contains("handterm")
        || value == "jcode-desktop"
}

/// Display parameters for terminal images
#[derive(Debug, Clone)]
pub struct ImageDisplayParams {
    /// Maximum width in terminal columns
    pub max_cols: u16,
    /// Maximum height in terminal rows
    pub max_rows: u16,
}

impl Default for ImageDisplayParams {
    fn default() -> Self {
        Self {
            max_cols: 80,
            max_rows: 24,
        }
    }
}

impl ImageDisplayParams {
    /// Create display params based on terminal size
    pub fn from_terminal() -> Self {
        let (cols, rows) = crossterm::terminal::size().unwrap_or((120, 40));

        // Use about 2/3 of terminal width, capped at 100 columns
        // Use about 1/2 of terminal height, capped at 30 rows
        Self {
            max_cols: (cols * 2 / 3).clamp(40, 100),
            max_rows: (rows / 2).clamp(10, 30),
        }
    }
}

/// Display an image in the terminal
///
/// Returns Ok(true) if the image was displayed, Ok(false) if not supported,
/// or an error if something went wrong.
pub fn display_image(path: &Path, params: &ImageDisplayParams) -> io::Result<bool> {
    let protocol = ImageProtocol::detect();

    // Protocol environment variables such as TERM are often inherited by
    // headless commands whose stdout is redirected to an NDJSON file. Trying
    // to render in that case is both incorrect and can deadlock when the
    // caller already holds stdout's lock for the duration of the command.
    if !can_display_to_stdout(protocol, io::stdout().is_terminal()) {
        return Ok(false);
    }

    // Read the image file
    let data = std::fs::read(path)?;

    // Get image dimensions to calculate aspect ratio
    let (img_width, img_height) = get_image_dimensions(&data).unwrap_or((0, 0));

    match protocol {
        ImageProtocol::Kitty => display_kitty(&data, params, img_width, img_height),
        ImageProtocol::ITerm2 => display_iterm2(&data, path, params, img_width, img_height),
        ImageProtocol::Sixel => display_sixel(path, params, img_width, img_height),
        ImageProtocol::None => Ok(false),
    }
}

fn can_display_to_stdout(protocol: ImageProtocol, stdout_is_terminal: bool) -> bool {
    stdout_is_terminal && protocol.is_supported()
}

mod dimensions;
use dimensions::{calculate_display_size, get_image_dimensions};

/// Display image using Kitty graphics protocol
fn display_kitty(
    data: &[u8],
    params: &ImageDisplayParams,
    img_width: u32,
    img_height: u32,
) -> io::Result<bool> {
    let (cols, rows) =
        calculate_display_size(img_width, img_height, params.max_cols, params.max_rows);

    // Encode image data as base64
    let encoded = BASE64.encode(data);

    let mut stdout = io::stdout().lock();

    // Kitty graphics protocol:
    // \x1b_G<key>=<value>,...;<payload>\x1b\\
    //
    // Keys:
    //   a=T - action: transmit and display
    //   f=100 - format: auto-detect
    //   c=<cols> - display width in cells
    //   r=<rows> - display height in cells
    //   m=1 - more data follows (chunked)
    //   m=0 - final chunk

    // Send in chunks (max 4096 bytes per chunk for safety)
    const CHUNK_SIZE: usize = 4096;
    let chunks: Vec<&str> = encoded
        .as_bytes()
        .chunks(CHUNK_SIZE)
        .map(|c| std::str::from_utf8(c).unwrap_or(""))
        .collect();

    for (i, chunk) in chunks.iter().enumerate() {
        let is_first = i == 0;
        let is_last = i == chunks.len() - 1;
        let more = if is_last { 0 } else { 1 };

        if is_first {
            // First chunk includes all parameters
            write!(
                stdout,
                "\x1b_Ga=T,f=100,c={},r={},m={};{}\x1b\\",
                cols, rows, more, chunk
            )?;
        } else {
            // Subsequent chunks only have m flag
            write!(stdout, "\x1b_Gm={};{}\x1b\\", more, chunk)?;
        }
    }

    // Newline after image
    writeln!(stdout)?;
    stdout.flush()?;

    Ok(true)
}

/// Display image using iTerm2 inline image protocol
fn display_iterm2(
    data: &[u8],
    path: &Path,
    params: &ImageDisplayParams,
    img_width: u32,
    img_height: u32,
) -> io::Result<bool> {
    let (cols, rows) =
        calculate_display_size(img_width, img_height, params.max_cols, params.max_rows);

    // Encode image data as base64
    let encoded = BASE64.encode(data);

    let filename = path
        .file_name()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_else(|| "image".to_string());
    let filename_b64 = BASE64.encode(filename.as_bytes());

    let payload = iterm2_payload(&filename_b64, data.len(), cols, rows, &encoded, in_tmux());

    let mut stdout = io::stdout().lock();
    stdout.write_all(payload.as_bytes())?;
    // Newline after image
    writeln!(stdout)?;
    stdout.flush()?;

    Ok(true)
}

/// Build the iTerm2 inline-image escape sequence.
///
/// iTerm2 inline image protocol:
/// `ESC ]1337;File=name=<b64>;size=<n>;inline=1;width=<cols>;height=<rows>;preserveAspectRatio=1:<b64data> BEL`
///
/// Both `width` and `height` must be given in cells. With only `width`, iTerm2
/// derives the row count from the image's pixel aspect ratio, so it consumes a
/// different number of rows than we reserved and the surrounding output gets
/// pushed around or overwritten. Inside tmux the whole sequence also needs
/// passthrough wrapping, or tmux drops it.
fn iterm2_payload(
    filename_b64: &str,
    byte_len: usize,
    cols: u16,
    rows: u16,
    encoded: &str,
    is_tmux: bool,
) -> String {
    let (start, escape, end) = escape_tmux(is_tmux);
    format!(
        "{start}{escape}]1337;File=name={filename_b64};size={byte_len};inline=1;\
         width={cols};height={rows};preserveAspectRatio=1:{encoded}\x07{end}"
    )
}

/// Display image using Sixel graphics protocol
///
/// Uses ImageMagick's `convert` command to generate Sixel output.
/// This is the same approach used by image.nvim and other terminal image tools.
fn display_sixel(
    path: &Path,
    params: &ImageDisplayParams,
    img_width: u32,
    img_height: u32,
) -> io::Result<bool> {
    if !*HAS_IMAGEMAGICK {
        return Ok(false);
    }

    let (cols, rows) =
        calculate_display_size(img_width, img_height, params.max_cols, params.max_rows);

    // Calculate pixel dimensions based on typical terminal cell size
    // Assuming ~8px wide x 16px tall cells (common default)
    let pixel_width = (cols as u32) * 8;
    let pixel_height = (rows as u32) * 16;

    // Use ImageMagick to convert to Sixel
    // -geometry: resize to fit
    // -colors 256: limit palette for Sixel
    // sixel:-: output Sixel to stdout
    let output = jcode_env::command("convert")
        .arg(path)
        .arg("-geometry")
        .arg(format!("{}x{}>", pixel_width, pixel_height))
        .arg("-colors")
        .arg("256")
        .arg("sixel:-")
        .output()?;

    if !output.status.success() {
        return Ok(false);
    }

    let mut stdout = io::stdout().lock();
    stdout.write_all(&output.stdout)?;
    writeln!(stdout)?;
    stdout.flush()?;

    Ok(true)
}

#[cfg(test)]
mod tests;
