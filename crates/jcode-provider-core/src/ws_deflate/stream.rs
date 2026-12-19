// Purpose: Adapt asynchronous WebSocket bytes to negotiated compression and sample outbound upload speed.
// Invariants: Declined negotiation passes bytes through unchanged. Inbound context persists across messages while outbound compression uses fresh state and preserves masks.
// Outbound module/file tree:
// crates/jcode-provider-core/src/ws_deflate/stream.rs
// ├── crates/jcode-logging/src/lib.rs
// ├── crates/jcode-provider-core/src/request_compression.rs
// ├── crates/jcode-provider-core/src/ws_deflate.rs
// ├── external: std [runtime]
// └── external: tokio [runtime]
// Inbound consuming file tree:
// crates/jcode-provider-core/src/ws_deflate/stream.rs
// ├── crates/jcode-provider-core/src/ws_deflate.rs
// └── crates/jcode-provider-core/src/ws_deflate_tests.rs
use super::*;
use std::pin::Pin;
use std::task::{Context, Poll, ready};
use std::time::Instant;

use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};

use crate::request_compression::{
    CompressionMode, STREAM_MIN_SAMPLE_BYTES, STREAM_SAMPLE_SKIP_BYTES,
    record_external_uplink_sample, should_compress_stream_message,
};

struct UploadSample {
    total: usize,
    written: usize,
    clock: Option<(usize, Instant)>,
}

/// A transport wrapper adding client-side `permessage-deflate`. Construct with
/// [`DeflateStream::new`] around the (TLS) socket before the WebSocket
/// handshake, and offer [`PERMESSAGE_DEFLATE_OFFER`] in the request.
pub struct DeflateStream<S> {
    inner: S,
    mode: CompressionMode,
    negotiation: Negotiation,
    // Read side.
    read_raw: Vec<u8>,
    read_out: Vec<u8>,
    read_out_pos: usize,
    inbound_message_compressed: bool,
    inbound_message_size: usize,
    inflater: Inflater,
    read_eof: bool,
    // Write side.
    write_handshake_done: bool,
    write_in: Vec<u8>,
    write_out: Vec<u8>,
    write_out_pos: usize,
    outbound_fragmented: bool,
    sample: Option<UploadSample>,
}

impl<S> DeflateStream<S> {
    pub fn new(inner: S, mode: CompressionMode) -> Self {
        Self {
            inner,
            mode,
            negotiation: Negotiation::Handshake,
            read_raw: Vec::new(),
            read_out: Vec::new(),
            read_out_pos: 0,
            inbound_message_compressed: false,
            inbound_message_size: 0,
            inflater: Inflater::new(),
            read_eof: false,
            write_handshake_done: false,
            write_in: Vec::new(),
            write_out: Vec::new(),
            write_out_pos: 0,
            outbound_fragmented: false,
            sample: None,
        }
    }

    /// Whether the server accepted `permessage-deflate`.
    pub fn deflate_negotiated(&self) -> bool {
        matches!(self.negotiation, Negotiation::Accepted { .. })
    }

    pub fn get_ref(&self) -> &S {
        &self.inner
    }

    pub fn get_mut(&mut self) -> &mut S {
        &mut self.inner
    }

    fn push_read_out(&mut self, bytes: &[u8]) {
        if self.read_out_pos == self.read_out.len() {
            self.read_out.clear();
            self.read_out_pos = 0;
        }
        self.read_out.extend_from_slice(bytes);
    }

    /// Move as much of `read_raw` as possible into `read_out`, rewriting
    /// compressed frames.
    fn process_read(&mut self) -> io::Result<()> {
        if self.negotiation == Negotiation::Handshake {
            match find_header_end(&self.read_raw) {
                Some(end) => {
                    let head: Vec<u8> = self.read_raw.drain(..end).collect();
                    self.negotiation = negotiation_from_response(&head);
                    self.push_read_out(&head);
                }
                None if self.read_raw.len() > MAX_HANDSHAKE_BYTES => {
                    // Not an HTTP upgrade we understand: never touch frames.
                    self.negotiation = Negotiation::Declined;
                }
                None => return Ok(()),
            }
        }
        if !self.deflate_negotiated() {
            let raw = std::mem::take(&mut self.read_raw);
            self.push_read_out(&raw);
            return Ok(());
        }
        let mut cursor = 0usize;
        while let Some(header) = parse_frame_header(&self.read_raw[cursor..])? {
            let frame_len = header.header_len + header.payload_len;
            if self.read_raw.len() - cursor < frame_len {
                break;
            }
            let frame = cursor..cursor + frame_len;
            cursor += frame_len;
            let is_data = matches!(header.opcode, 0x0..=0x2);
            if header.opcode != 0x0 && is_data {
                self.inbound_message_compressed = header.rsv1;
                self.inbound_message_size = 0;
            }
            if !is_data || !self.inbound_message_compressed || header.mask.is_some() {
                let bytes = self.read_raw[frame].to_vec();
                self.push_read_out(&bytes);
                continue;
            }
            let payload_start = frame.start + header.header_len;
            let mut payload = self.read_raw[payload_start..frame.end].to_vec();
            if header.fin {
                payload.extend_from_slice(&DEFLATE_TAIL);
            }
            let mut inflated = Vec::new();
            let budget = MAX_INFLATED_MESSAGE.saturating_sub(self.inbound_message_size);
            self.inflater.inflate(&payload, &mut inflated, budget)?;
            self.inbound_message_size += inflated.len();
            let b0 = self.read_raw[frame.start] & !0x40;
            let mut rewritten = Vec::with_capacity(inflated.len() + 10);
            write_frame_header(&mut rewritten, b0, None, inflated.len());
            rewritten.extend_from_slice(&inflated);
            self.push_read_out(&rewritten);
            if header.fin {
                self.inbound_message_compressed = false;
            }
        }
        self.read_raw.drain(..cursor);
        Ok(())
    }

    /// Accept bytes from tungstenite into the outbound pipeline.
    fn accept_write(&mut self, buf: &[u8]) -> io::Result<()> {
        if !self.write_handshake_done {
            self.write_in.extend_from_slice(buf);
            match find_header_end(&self.write_in) {
                Some(end) => {
                    let head: Vec<u8> = self.write_in.drain(..end).collect();
                    self.write_out.extend_from_slice(&head);
                    self.write_handshake_done = true;
                }
                None if self.write_in.len() > MAX_HANDSHAKE_BYTES => {
                    let raw = std::mem::take(&mut self.write_in);
                    self.write_out.extend_from_slice(&raw);
                    self.write_handshake_done = true;
                    return Ok(());
                }
                None => return Ok(()),
            }
        } else {
            self.write_in.extend_from_slice(buf);
        }
        let may_compress = matches!(
            self.negotiation,
            Negotiation::Accepted {
                may_compress_outbound: true
            }
        );
        let mut cursor = 0usize;
        while let Some(header) = parse_frame_header(&self.write_in[cursor..])? {
            let frame_len = header.header_len + header.payload_len;
            if self.write_in.len() - cursor < frame_len {
                break;
            }
            let frame = cursor..cursor + frame_len;
            cursor += frame_len;
            let whole_data_frame = header.fin
                && !header.rsv1
                && matches!(header.opcode, 0x1 | 0x2)
                && !self.outbound_fragmented;
            if matches!(header.opcode, 0x1 | 0x2) && !header.fin {
                self.outbound_fragmented = true;
            } else if header.opcode == 0x0 && header.fin {
                self.outbound_fragmented = false;
            }
            let compress = may_compress
                && whole_data_frame
                && should_compress_stream_message(header.payload_len, self.mode);
            let wire_start = self.write_out.len();
            if compress {
                let payload_start = frame.start + header.header_len;
                let mut payload = self.write_in[payload_start..frame.end].to_vec();
                if let Some(key) = header.mask {
                    apply_mask(&mut payload, key);
                }
                let started = Instant::now();
                let mut compressed = deflate_message(&payload)?;
                if compressed.len() < payload.len() {
                    if let Some(key) = header.mask {
                        apply_mask(&mut compressed, key);
                    }
                    let b0 = self.write_in[frame.start] | 0x40;
                    write_frame_header(&mut self.write_out, b0, header.mask, compressed.len());
                    self.write_out.extend_from_slice(&compressed);
                    jcode_logging::info(&format!(
                        "request_compression: websocket permessage-deflate raw={}B wire={}B encode={}ms",
                        payload.len(),
                        compressed.len(),
                        started.elapsed().as_millis()
                    ));
                } else {
                    let bytes = self.write_in[frame].to_vec();
                    self.write_out.extend_from_slice(&bytes);
                }
            } else {
                let bytes = self.write_in[frame].to_vec();
                self.write_out.extend_from_slice(&bytes);
            }
            let wire_len = self.write_out.len() - wire_start;
            if self.mode != CompressionMode::Off
                && whole_data_frame
                && wire_len >= STREAM_MIN_SAMPLE_BYTES
                && self.sample.is_none()
            {
                self.sample = Some(UploadSample {
                    total: self.write_out.len() - self.write_out_pos,
                    written: 0,
                    clock: None,
                });
            }
        }
        self.write_in.drain(..cursor);
        Ok(())
    }
}

impl<S: AsyncWrite + Unpin> DeflateStream<S> {
    fn poll_drain(&mut self, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        while self.write_out_pos < self.write_out.len() {
            let n = ready!(
                Pin::new(&mut self.inner).poll_write(cx, &self.write_out[self.write_out_pos..])
            )?;
            if n == 0 {
                return Poll::Ready(Err(io::ErrorKind::WriteZero.into()));
            }
            self.write_out_pos += n;
            if let Some(sample) = self.sample.as_mut() {
                sample.written += n;
                if sample.clock.is_none() && sample.written >= STREAM_SAMPLE_SKIP_BYTES {
                    sample.clock = Some((sample.written, Instant::now()));
                }
                if sample.written >= sample.total {
                    if let Some((from, at)) = sample.clock {
                        record_external_uplink_sample(sample.written - from, at.elapsed());
                    }
                    self.sample = None;
                }
            }
        }
        self.write_out.clear();
        self.write_out_pos = 0;
        Poll::Ready(Ok(()))
    }
}

impl<S: AsyncRead + Unpin> AsyncRead for DeflateStream<S> {
    fn poll_read(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        let this = self.get_mut();
        loop {
            if this.read_out_pos < this.read_out.len() {
                let available = &this.read_out[this.read_out_pos..];
                let n = available.len().min(buf.remaining());
                buf.put_slice(&available[..n]);
                this.read_out_pos += n;
                return Poll::Ready(Ok(()));
            }
            if this.read_eof {
                // Surface any trailing partial bytes so tungstenite reports
                // the truncation itself.
                if !this.read_raw.is_empty() {
                    let raw = std::mem::take(&mut this.read_raw);
                    this.push_read_out(&raw);
                    continue;
                }
                return Poll::Ready(Ok(()));
            }
            let mut chunk = vec![0u8; READ_CHUNK];
            let mut read_buf = ReadBuf::new(&mut chunk);
            ready!(Pin::new(&mut this.inner).poll_read(cx, &mut read_buf))?;
            let filled = read_buf.filled().len();
            if filled == 0 {
                this.read_eof = true;
                continue;
            }
            this.read_raw.extend_from_slice(&chunk[..filled]);
            this.process_read()?;
        }
    }
}

impl<S: AsyncWrite + Unpin> AsyncWrite for DeflateStream<S> {
    fn poll_write(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<io::Result<usize>> {
        let this = self.get_mut();
        // Backpressure: never queue more than one batch ahead of the socket.
        ready!(this.poll_drain(cx))?;
        this.accept_write(buf)?;
        // Opportunistically start sending; completion is driven by flush.
        if let Poll::Ready(Err(err)) = this.poll_drain(cx) {
            return Poll::Ready(Err(err));
        }
        Poll::Ready(Ok(buf.len()))
    }

    fn poll_flush(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        let this = self.get_mut();
        ready!(this.poll_drain(cx))?;
        Pin::new(&mut this.inner).poll_flush(cx)
    }

    fn poll_shutdown(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        let this = self.get_mut();
        ready!(this.poll_drain(cx))?;
        Pin::new(&mut this.inner).poll_shutdown(cx)
    }
}
