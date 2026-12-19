// Purpose: Parse permessage-deflate negotiation and frame headers and implement bounded RFC 7692 compression and inflation.
// Invariants: Only an accepted HTTP upgrade enables negotiation. A small client window disallows outbound compression and oversized frames or stalled inflation fail.
// Outbound module/file tree:
// crates/jcode-provider-core/src/ws_deflate.rs
// ├── crates/jcode-provider-core/src/ws_deflate/stream.rs
// ├── crates/jcode-provider-core/src/ws_deflate_tests.rs
// ├── external: flate2 [runtime]
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-provider-core/src/ws_deflate.rs
// ├── crates/jcode-provider-core/src/lib.rs
// ├── crates/jcode-provider-core/src/ws_deflate/stream.rs
// ├── crates/jcode-provider-core/src/ws_deflate_tests.rs
// └── crates/jcode-provider-openai-runtime/src/openai_ws_connect.rs
//! Client-side WebSocket `permessage-deflate` (RFC 7692) as a byte-stream layer.
//!
//! tungstenite (every release through 0.30) has no extension hook and rejects
//! any frame with RSV1 set, so compression cannot be enabled through its API.
//! [`DeflateStream`] sits between the TLS stream and tungstenite instead:
//!
//! - It watches the HTTP upgrade response and enables itself only when the
//!   server answered `Sec-WebSocket-Extensions: permessage-deflate`. Without
//!   that answer it is a transparent pass-through.
//! - Outbound: whole, unfragmented text/binary frames that the compression
//!   policy selects are unmasked, raw-deflated (fresh context per message, which
//!   is always valid for the sender), re-masked, and sent with RSV1 set.
//! - Inbound: RSV1 messages are inflated with one persistent decompressor
//!   (servers may use context takeover) and handed to tungstenite as ordinary
//!   frames with RSV1 cleared.
//!
//! tungstenite therefore only ever sees uncompressed frames.

use std::io;
use std::io::Write;

mod stream;
pub use stream::DeflateStream;

/// Header value a client sends to offer the extension.
pub const PERMESSAGE_DEFLATE_OFFER: &str = "permessage-deflate; client_max_window_bits";

const DEFLATE_TAIL: [u8; 4] = [0x00, 0x00, 0xff, 0xff];
/// Refuse to inflate a single message beyond this (decompression bomb guard),
/// matching tungstenite's default max message size.
const MAX_INFLATED_MESSAGE: usize = 64 << 20;
/// Largest HTTP upgrade response we are willing to buffer.
const MAX_HANDSHAKE_BYTES: usize = 64 * 1024;
const READ_CHUNK: usize = 64 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Negotiation {
    /// Still inside the HTTP upgrade exchange.
    Handshake,
    /// Server declined (or never offered): transparent pass-through.
    Declined,
    /// Server accepted. `may_compress_outbound` is false when it constrained
    /// our window below 15 bits, which the default flate2 backend cannot honour.
    Accepted { may_compress_outbound: bool },
}

/// Result of parsing a server's `Sec-WebSocket-Extensions` response header.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DeflateAgreement {
    pub accepted: bool,
    pub may_compress_outbound: bool,
}

/// Parse the extension header values of a `101 Switching Protocols` response.
pub fn parse_extension_response<'a>(values: impl IntoIterator<Item = &'a str>) -> DeflateAgreement {
    let mut agreement = DeflateAgreement {
        accepted: false,
        may_compress_outbound: false,
    };
    for value in values {
        for offer in value.split(',') {
            let mut parts = offer.split(';').map(str::trim);
            if !parts
                .next()
                .is_some_and(|name| name.eq_ignore_ascii_case("permessage-deflate"))
            {
                continue;
            }
            let mut may_compress = true;
            for param in parts {
                let (key, val) = match param.split_once('=') {
                    Some((k, v)) => (k.trim(), Some(v.trim().trim_matches('"'))),
                    None => (param, None),
                };
                if key.eq_ignore_ascii_case("client_max_window_bits")
                    && val
                        .and_then(|v| v.parse::<u8>().ok())
                        .is_some_and(|bits| bits < 15)
                {
                    may_compress = false;
                }
            }
            agreement = DeflateAgreement {
                accepted: true,
                may_compress_outbound: may_compress,
            };
            return agreement;
        }
    }
    agreement
}

fn find_header_end(buf: &[u8]) -> Option<usize> {
    buf.windows(4).position(|w| w == b"\r\n\r\n").map(|i| i + 4)
}

fn negotiation_from_response(head: &[u8]) -> Negotiation {
    let text = String::from_utf8_lossy(head);
    let mut lines = text.split("\r\n");
    let switching = lines
        .next()
        .is_some_and(|status| status.split_whitespace().nth(1) == Some("101"));
    if !switching {
        return Negotiation::Declined;
    }
    let values: Vec<&str> = lines
        .filter_map(|line| line.split_once(':'))
        .filter(|(name, _)| name.trim().eq_ignore_ascii_case("sec-websocket-extensions"))
        .map(|(_, value)| value.trim())
        .collect();
    let agreement = parse_extension_response(values);
    if agreement.accepted {
        Negotiation::Accepted {
            may_compress_outbound: agreement.may_compress_outbound,
        }
    } else {
        Negotiation::Declined
    }
}

/// Parsed frame header. `header_len` includes extended length and mask key.
#[derive(Debug, Clone, Copy)]
struct FrameHeader {
    fin: bool,
    rsv1: bool,
    opcode: u8,
    mask: Option<[u8; 4]>,
    header_len: usize,
    payload_len: usize,
}

fn parse_frame_header(buf: &[u8]) -> io::Result<Option<FrameHeader>> {
    if buf.len() < 2 {
        return Ok(None);
    }
    let b0 = buf[0];
    let b1 = buf[1];
    let masked = b1 & 0x80 != 0;
    let (payload_len, mut offset) = match b1 & 0x7f {
        126 => {
            if buf.len() < 4 {
                return Ok(None);
            }
            (u16::from_be_bytes([buf[2], buf[3]]) as u64, 4)
        }
        127 => {
            if buf.len() < 10 {
                return Ok(None);
            }
            let mut len = [0u8; 8];
            len.copy_from_slice(&buf[2..10]);
            (u64::from_be_bytes(len), 10)
        }
        n => (n as u64, 2),
    };
    let payload_len = usize::try_from(payload_len)
        .ok()
        .filter(|len| *len <= MAX_INFLATED_MESSAGE)
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "websocket frame too large"))?;
    let mask = if masked {
        if buf.len() < offset + 4 {
            return Ok(None);
        }
        let key = [
            buf[offset],
            buf[offset + 1],
            buf[offset + 2],
            buf[offset + 3],
        ];
        offset += 4;
        Some(key)
    } else {
        None
    };
    Ok(Some(FrameHeader {
        fin: b0 & 0x80 != 0,
        rsv1: b0 & 0x40 != 0,
        opcode: b0 & 0x0f,
        mask,
        header_len: offset,
        payload_len,
    }))
}

fn write_frame_header(out: &mut Vec<u8>, b0: u8, mask: Option<[u8; 4]>, len: usize) {
    out.push(b0);
    let mask_bit = if mask.is_some() { 0x80 } else { 0 };
    if len < 126 {
        out.push(mask_bit | len as u8);
    } else if len <= u16::MAX as usize {
        out.push(mask_bit | 126);
        out.extend_from_slice(&(len as u16).to_be_bytes());
    } else {
        out.push(mask_bit | 127);
        out.extend_from_slice(&(len as u64).to_be_bytes());
    }
    if let Some(key) = mask {
        out.extend_from_slice(&key);
    }
}

fn apply_mask(data: &mut [u8], key: [u8; 4]) {
    for (i, byte) in data.iter_mut().enumerate() {
        *byte ^= key[i & 3];
    }
}

/// Raw-deflate one message with a fresh context and a sync flush, stripping
/// the trailing empty block as RFC 7692 section 7.2.1 requires.
pub fn deflate_message(payload: &[u8]) -> io::Result<Vec<u8>> {
    let mut encoder = flate2::write::DeflateEncoder::new(
        Vec::with_capacity(payload.len() / 2 + 16),
        flate2::Compression::fast(),
    );
    encoder.write_all(payload)?;
    encoder.flush()?;
    let mut out = std::mem::take(encoder.get_mut());
    if out.ends_with(&DEFLATE_TAIL) {
        out.truncate(out.len() - DEFLATE_TAIL.len());
    }
    Ok(out)
}

struct Inflater {
    decompress: flate2::Decompress,
}

impl Inflater {
    fn new() -> Self {
        Self {
            decompress: flate2::Decompress::new(false),
        }
    }

    /// Inflate `input` (one frame's payload, with the RFC 7692 tail appended on
    /// the final frame) into `out`, failing if `out` would exceed `budget`.
    fn inflate(&mut self, input: &[u8], out: &mut Vec<u8>, budget: usize) -> io::Result<()> {
        let mut consumed = 0usize;
        loop {
            out.reserve(READ_CHUNK);
            let before_in = self.decompress.total_in();
            let before_out = out.len();
            self.decompress
                .decompress_vec(&input[consumed..], out, flate2::FlushDecompress::Sync)
                .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
            let used = (self.decompress.total_in() - before_in) as usize;
            consumed += used;
            if out.len() > budget {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "inflated websocket message exceeds size limit",
                ));
            }
            let spare_left = out.len() < out.capacity();
            // All input consumed and the decoder stopped with room to spare:
            // everything it can emit for this input has been emitted.
            if consumed >= input.len() && spare_left {
                return Ok(());
            }
            if used == 0 && out.len() == before_out && spare_left {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "permessage-deflate stream made no progress",
                ));
            }
        }
    }
}

#[cfg(test)]
#[path = "ws_deflate_tests.rs"]
mod tests;
