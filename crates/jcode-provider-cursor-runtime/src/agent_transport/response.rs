// Purpose: Read incremental Connect frames and extract answer and reasoning deltas.
// Invariants: Wait for complete payloads, propagate gzip failures and distinguish the two nested text fields.
// Outbound module/file tree:
// crates/jcode-provider-cursor-runtime/src/agent_transport/response.rs
// ├── external: anyhow [runtime]
// └── external: flate2 [runtime]
// Inbound consuming file tree:
// crates/jcode-provider-cursor-runtime/src/agent_transport/response.rs
// ├── crates/jcode-provider-cursor-runtime/src/agent_transport.rs
// └── crates/jcode-provider-cursor-runtime/src/agent_transport/tests.rs
use anyhow::{Context, Result};
use flate2::read::GzDecoder;
use std::io::Read;

// --------------------------------------------------------------------------
// Response parsing
// --------------------------------------------------------------------------

/// Incrementally decode Connect frames from a byte buffer, returning
/// `(flag, payload, consumed)` for the next complete frame or `Ok(None)`.
/// Malformed compressed frames are rejected instead of being passed to the
/// protobuf parser as if they were valid uncompressed data.
pub(super) fn next_frame(buf: &[u8]) -> Result<Option<(u8, Vec<u8>, usize)>> {
    if buf.len() < 5 {
        return Ok(None);
    }
    let flag = buf[0];
    anyhow::ensure!(flag & !0x03 == 0, "Invalid Cursor agent frame flags");
    let len = u32::from_be_bytes([buf[1], buf[2], buf[3], buf[4]]) as usize;
    let end = len
        .checked_add(5)
        .context("Cursor agent frame length overflow")?;
    if buf.len() < end {
        return Ok(None);
    }
    let mut payload = buf[5..end].to_vec();
    if flag & 0x01 != 0 {
        // gzip-compressed payload
        let mut decoded = Vec::new();
        GzDecoder::new(&payload[..])
            .read_to_end(&mut decoded)
            .context("Invalid gzip payload in Cursor agent stream")?;
        payload = decoded;
    }
    Ok(Some((flag, payload, end)))
}

/// Minimal protobuf reader that extracts assistant text chunks from a response
/// message. Text answer chunks live at `f1.f1.f1` (string); reasoning chunks at
/// `f1.f4.f1` (string). We only surface the assistant answer to keep the stream
/// clean, matching the old provider's text-only behavior.
pub(super) struct PbField<'a> {
    pub(super) field: u64,
    pub(super) wire: u8,
    pub(super) data: &'a [u8],
}

pub(super) fn iter_fields(mut buf: &[u8]) -> impl Iterator<Item = PbField<'_>> {
    std::iter::from_fn(move || {
        if buf.is_empty() {
            return None;
        }
        let (tag, rest) = read_varint(buf)?;
        let field = tag >> 3;
        let wire = (tag & 7) as u8;
        buf = rest;
        match wire {
            0 => {
                let (_v, rest) = read_varint(buf)?;
                buf = rest;
                Some(PbField {
                    field,
                    wire,
                    data: &[],
                })
            }
            2 => {
                let (len, rest) = read_varint(buf)?;
                let len = len as usize;
                if rest.len() < len {
                    return None;
                }
                let data = &rest[..len];
                buf = &rest[len..];
                Some(PbField { field, wire, data })
            }
            5 => {
                if buf.len() < 4 {
                    return None;
                }
                buf = &buf[4..];
                Some(PbField {
                    field,
                    wire,
                    data: &[],
                })
            }
            1 => {
                if buf.len() < 8 {
                    return None;
                }
                buf = &buf[8..];
                Some(PbField {
                    field,
                    wire,
                    data: &[],
                })
            }
            _ => None,
        }
    })
}

fn read_varint(buf: &[u8]) -> Option<(u64, &[u8])> {
    let mut result = 0u64;
    let mut shift = 0u32;
    for (i, &byte) in buf.iter().enumerate() {
        result |= ((byte & 0x7f) as u64) << shift;
        if byte & 0x80 == 0 {
            return Some((result, &buf[i + 1..]));
        }
        shift += 7;
        if shift >= 64 {
            return None;
        }
    }
    None
}

/// Extract the assistant answer text delta from one response message payload.
///
/// The assistant-answer chunk shape is `f1 { f1 { f1: <str> } }`. We ignore
/// reasoning (`f1.f4`) so the emitted stream matches plain chat text.
pub(super) fn extract_answer_text(payload: &[u8]) -> Option<String> {
    for f1 in iter_fields(payload) {
        if f1.field != 1 || f1.wire != 2 {
            continue;
        }
        for f1_1 in iter_fields(f1.data) {
            if f1_1.field != 1 || f1_1.wire != 2 {
                continue;
            }
            for leaf in iter_fields(f1_1.data) {
                if leaf.field == 1
                    && leaf.wire == 2
                    && let Ok(s) = std::str::from_utf8(leaf.data)
                    && !s.is_empty()
                {
                    return Some(s.to_string());
                }
            }
        }
    }
    None
}

/// Extract reasoning delta (thinking text) from one response message payload.
/// The reasoning chunk shape is `f1 { f4 { f1: <str> } }`.
pub(crate) fn extract_thinking_text(payload: &[u8]) -> Option<String> {
    for f1 in iter_fields(payload) {
        if f1.field != 1 || f1.wire != 2 {
            continue;
        }
        for f4 in iter_fields(f1.data) {
            if f4.field != 4 || f4.wire != 2 {
                continue;
            }
            for leaf in iter_fields(f4.data) {
                if leaf.field == 1
                    && leaf.wire == 2
                    && let Ok(s) = std::str::from_utf8(leaf.data)
                    && !s.is_empty()
                {
                    return Some(s.to_string());
                }
            }
        }
    }
    None
}
