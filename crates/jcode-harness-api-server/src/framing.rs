// Purpose: Bound line reads, release large buffers and flush JSON replies with negotiated usage keys.
// Invariants: Count retained bytes toward the 64 MiB limit and finish timing only after a correlated reply flushes.
// Outbound module/file tree:
// crates/jcode-harness-api-server/src/framing.rs
// ├── crates/jcode-harness-api-server/src/allocator.rs
// ├── crates/jcode-harness-api-server/src/timing.rs
// ├── crates/jcode-harness-api/src/events.rs
// ├── crates/jcode-harness-api/src/lib.rs
// ├── external: anyhow [runtime]
// ├── external: serde [runtime]
// ├── external: serde_json [runtime]
// ├── external: std [runtime]
// └── external: tokio [runtime]
// Inbound consuming file tree:
// crates/jcode-harness-api-server/src/framing.rs
// ├── crates/jcode-harness-api-server/src/connection.rs
// ├── crates/jcode-harness-api-server/src/fragmented_reply_tests.rs
// ├── crates/jcode-harness-api-server/src/framing_tests.rs
// ├── crates/jcode-harness-api-server/src/lib.rs
// ├── crates/jcode-harness-api-server/src/probes.rs
// ├── crates/jcode-harness-api-server/src/public_acceptance_tests.rs
// ├── crates/jcode-harness-api-server/src/runtime_command_compat_tests.rs
// ├── crates/jcode-harness-api-server/src/session_presence_tests.rs
// └── crates/jcode-harness-api-server/src/stdio_tests.rs
use crate::{allocator, timing};
use anyhow::Result;
use jcode_harness_api::{ApiEvent, ServerFrame};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt};

/// Frames above this size are transient (history, transcripts, file reads).
/// Their buffers are released instead of pinning that capacity for the rest
/// of the connection, and the allocator is asked to return the pages.
pub(super) const LARGE_FRAME_BYTES: usize = 256 * 1024;

pub(super) fn release_large_frame(buffer: &mut Vec<u8>) {
    if buffer.capacity() > LARGE_FRAME_BYTES {
        *buffer = Vec::new();
        allocator::trim();
    }
}

/// Largest single request frame accepted from an API client, in bytes.
///
/// `read_line` grows its buffer until it finds a newline, so a client that
/// never sends one makes the bridge allocate without bound: one connection can
/// exhaust the host's memory, and the bridge serves every client on the
/// machine. A 32 MiB aggregate PDF budget expands to ~43 MiB of base64,
/// so 64 MiB leaves room for metadata while retaining a finite frame bound.
pub(super) const MAX_FRAME_BYTES: u64 = 64 * 1024 * 1024;

/// Read one newline-delimited frame, refusing to buffer more than
/// `MAX_FRAME_BYTES`. Returns `Ok(0)` at end of stream, like `read_line`.
pub(super) async fn read_frame<R>(reader: &mut R, line: &mut String) -> std::io::Result<usize>
where
    R: tokio::io::AsyncBufRead + Unpin,
{
    line.clear();
    let mut limited = tokio::io::AsyncReadExt::take(reader, MAX_FRAME_BYTES);
    let read = limited.read_line(line).await?;
    // A full buffer with no terminator means the frame exceeded the cap (or is
    // exactly at it and unterminated); either way it cannot be trusted.
    if read as u64 == MAX_FRAME_BYTES && !line.ends_with('\n') {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            format!("frame exceeds {MAX_FRAME_BYTES} byte limit"),
        ));
    }
    Ok(read)
}

/// Cancellation-safe variant for the multiplexed client loop. Tokio guarantees
/// `read_until` retains bytes already appended to `frame` when another select
/// branch wins, unlike `read_line` with a temporary String.
pub(super) async fn read_frame_bytes<R>(
    reader: &mut R,
    frame: &mut Vec<u8>,
) -> std::io::Result<usize>
where
    R: tokio::io::AsyncBufRead + Unpin,
{
    // A cancelled read retains its prefix. Limit the remaining bytes, not
    // each invocation separately, or repeated cancellation defeats the cap.
    let remaining = MAX_FRAME_BYTES.saturating_sub(frame.len() as u64);
    let mut limited = tokio::io::AsyncReadExt::take(reader, remaining);
    limited.read_until(b'\n', frame).await?;
    if frame.len() as u64 >= MAX_FRAME_BYTES && !frame.ends_with(b"\n") {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            format!("frame exceeds {MAX_FRAME_BYTES} byte limit"),
        ));
    }
    Ok(frame.len())
}

/// Write a frame and, if it answers a timed request, log that request.
pub(super) async fn write_frame_timed<W>(
    writer: &mut W,
    frame: &ServerFrame,
    pending: &mut timing::Pending,
    source: &str,
    named_usage: bool,
) -> Result<()>
where
    W: AsyncWriteExt + Unpin,
{
    let mut line = if named_usage && matches!(frame.event, ApiEvent::TokenUsage { .. }) {
        let mut wire = serde_json::to_value(frame)?;
        if let Some(fields) = wire.as_object_mut() {
            for (old, new) in [("input", "input_tokens"), ("output", "output_tokens")] {
                if let Some(count) = fields.remove(old) {
                    fields.insert(new.into(), count);
                }
            }
        }
        serde_json::to_string(&wire)?
    } else {
        serde_json::to_string(frame)?
    };
    line.push('\n');
    writer.write_all(line.as_bytes()).await?;
    writer.flush().await?;
    if let Some(reply_to) = frame.reply_to {
        // Avoid a second serialization of large replies just for the name.
        // Missing event names remain empty timing labels, not request failures.
        let event = line
            .split_once("\"ev\":\"")
            .and_then(|(_, rest)| rest.split('"').next())
            .unwrap_or("");
        pending.finish(reply_to, event, line.len(), source);
    }
    Ok(())
}

pub(super) async fn write_json_line<W, T>(writer: &mut W, value: &T) -> Result<()>
where
    W: AsyncWriteExt + Unpin,
    T: ?Sized + serde::Serialize,
{
    let mut line = serde_json::to_string(value)?;
    line.push('\n');
    writer.write_all(line.as_bytes()).await?;
    writer.flush().await?;
    Ok(())
}
