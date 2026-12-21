// Purpose: Own the transport, correlate replies and manage cloned client handles and filtered subscriptions.
// Invariants: Requests use odd IDs and notifications use even IDs. The last client handle initiates shutdown.
// Outbound module/file tree:
// crates/jcode-sdk/src/client.rs
// ├── crates/jcode-harness-api/src/lib.rs
// ├── crates/jcode-sdk/src/client/connect.rs
// ├── crates/jcode-sdk/src/client/controls.rs
// ├── crates/jcode-sdk/src/client/events.rs
// ├── crates/jcode-sdk/src/client/reader.rs
// ├── crates/jcode-sdk/src/client/rewind.rs
// ├── crates/jcode-sdk/src/client/runtime.rs
// ├── crates/jcode-sdk/src/client/session_tools.rs
// ├── crates/jcode-sdk/src/client/sessions.rs
// ├── crates/jcode-sdk/src/client/turn.rs
// ├── crates/jcode-sdk/src/client/types.rs
// ├── crates/jcode-sdk/src/errors.rs
// ├── crates/jcode-sdk/src/launch.rs
// ├── crates/jcode-sdk/src/ssh.rs
// ├── crates/jcode-transport/src/lib.rs
// ├── external: serde_json [runtime]
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-sdk/src/client.rs
// ├── crates/jcode-sdk/src/client/connect.rs
// ├── crates/jcode-sdk/src/client/controls.rs
// ├── crates/jcode-sdk/src/client/events.rs
// ├── crates/jcode-sdk/src/client/global_session_workers.rs
// ├── crates/jcode-sdk/src/client/reader.rs
// ├── crates/jcode-sdk/src/client/rewind.rs
// ├── crates/jcode-sdk/src/client/runtime.rs
// ├── crates/jcode-sdk/src/client/session_tools.rs
// ├── crates/jcode-sdk/src/client/sessions.rs
// ├── crates/jcode-sdk/src/client/turn.rs
// ├── crates/jcode-sdk/src/lib.rs
// ├── crates/jcode-sdk/src/sdk_tests/parity.rs
// ├── crates/jcode-sdk/src/ssh/tests.rs
// └── crates/jcode-sdk/src/ssh_integration_tests.rs
//! Connected harness client: handshake, reply correlation, event streaming.
//!
//! `parity.rs` enforces matching TypeScript capabilities with idiomatic Rust types.
//!
//! Blocking, thread-based, and `Clone`. A desktop app has a UI thread that
//! must never block on a socket and a worker that reads it forever, so the
//! client is a handle both can hold: one reader thread owns the stream and
//! fans frames out to whoever asked for them.

mod reader;
use reader::spawn_reader;

use crate::errors::{Error, ErrorKind, Result};
use crate::launch::{LaunchOptions, LaunchedInstance, ensure_runtime, launch_instance};
use crate::ssh::{SshConnectOptions, SshProcess, SshTransport};
use jcode_harness_api::{
    API_VERSION_MAJOR, ApiEvent, ApiRequest, ClientFrame, HistoryMessage, ModelRouteInfo,
    PermissionDecision, ServerFrame, SessionInfo, SessionToolDefinition, TextMatch,
    ToolConfiguration, api_socket_path, read_frame, write_frame,
};
use std::cell::Cell;
use std::collections::HashMap;
use std::io::{BufRead, BufReader, Write};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::mpsc::{
    Receiver, RecvTimeoutError, Sender, SyncSender, TrySendError, channel, sync_channel,
};
use std::sync::{Arc, Condvar, Mutex};
use std::time::Duration;
mod rewind;

/// A duplex byte transport. Lets tests and future WebSockets plug in.
pub trait Transport: Send {
    /// A handle which interrupts both halves after `split`. Custom transports
    /// may omit this; native sockets provide it so Drop closes promptly.
    fn shutdown_handle(&self) -> Option<Arc<dyn Fn() + Send + Sync>> {
        None
    }

    fn split(self: Box<Self>) -> Result<(Box<dyn BufRead + Send>, Box<dyn Write + Send>)>;
}

/// A Unix-domain socket transport, the default.
type PlatformUnixStream = jcode_transport::SyncStream;

pub struct UnixTransport(PlatformUnixStream);

impl UnixTransport {
    pub fn connect(path: &std::path::Path) -> Result<Self> {
        // A bare `No such file or directory` names the syscall and hides the
        // cause: the bridge is not running. Connecting is the first thing
        // anyone does with this SDK, so say what to do about it.
        let stream = PlatformUnixStream::connect(path).map_err(|cause| {
            Error::new(
                ErrorKind::ConnectFailed,
                match cause.kind() {
                    std::io::ErrorKind::NotFound => format!(
                        "harness not running (no socket at {}). Start `jcode-harness-api-bridge` \
                         or connect with ensure_runtime.",
                        path.display()
                    ),
                    // Also seen briefly while the bridge restarts, so do not
                    // claim the socket is stale.
                    std::io::ErrorKind::ConnectionRefused => format!(
                        "harness refused the connection at {}. It may be restarting or stopped.",
                        path.display()
                    ),
                    std::io::ErrorKind::PermissionDenied => format!(
                        "permission denied on {}. The socket belongs to another user.",
                        path.display()
                    ),
                    _ => format!("could not connect to {}: {cause}", path.display()),
                },
            )
        })?;
        Ok(Self(stream))
    }
}

impl Transport for UnixTransport {
    fn shutdown_handle(&self) -> Option<Arc<dyn Fn() + Send + Sync>> {
        let stream = self.0.try_clone().ok()?;
        Some(Arc::new(move || {
            let _ = stream.shutdown(std::net::Shutdown::Both);
        }))
    }

    fn split(self: Box<Self>) -> Result<(Box<dyn BufRead + Send>, Box<dyn Write + Send>)> {
        let writer = self
            .0
            .try_clone()
            .map_err(|e| Error::new(ErrorKind::Transport, e.to_string()))?;
        Ok((Box::new(BufReader::new(self.0)), Box::new(writer)))
    }
}

/// A subscription to the event stream.
///
/// Streaming events are fanned out to every live subscription, so an app can
/// have one loop rendering the attached session while another waits for a
/// single acknowledgement without either stealing frames from the other.
pub struct EventStream {
    rx: Receiver<(u64, ApiEvent)>,
    lookahead: Cell<Option<(u64, ApiEvent)>>,
    id: u64,
    inner: Arc<Inner>,
}

/// One history reply and the unread events this subscription received before it.
/// These events may overlap the snapshot. Later events remain on the stream.
pub struct HistorySnapshot {
    pub messages: Vec<HistoryMessage>,
    pub images: Vec<jcode_harness_api::RenderedImage>,
    pub preceding: Vec<ApiEvent>,
}

impl EventStream {
    /// Block for the next event. `None` once the connection closes.
    pub fn next(&self) -> Option<ApiEvent> {
        self.lookahead
            .take()
            .or_else(|| self.rx.recv().ok())
            .map(|(_, event)| event)
    }

    /// Block for the next event, up to `timeout`.
    pub fn next_timeout(&self, timeout: Duration) -> Option<ApiEvent> {
        self.lookahead
            .take()
            .or_else(|| self.rx.recv_timeout(timeout).ok())
            .map(|(_, event)| event)
    }

    /// Bootstrap a transcript without a subscribe-after-history gap. Unlike
    /// draining until timeout, the reader's frame order gives a fixed boundary
    /// even if the next (possibly identical) prompt arrives immediately.
    /// A failed request leaves all unread events on the stream.
    pub fn history_snapshot(
        &self,
        client: &JcodeClient,
        session_id: &str,
    ) -> Result<HistorySnapshot> {
        if !Arc::ptr_eq(&self.inner, &client.inner) {
            return Err(Error::new(
                ErrorKind::InvalidOption,
                "history and events must use the same connection",
            ));
        }
        let (reply, boundary) = client.request_ordered(
            ApiRequest::GetHistory {
                session_id: session_id.to_owned(),
            },
            self.inner.request_timeout,
        )?;
        let (messages, images) = match reply.event {
            ApiEvent::History {
                session_id: id,
                messages,
                images,
            } if id == session_id => (messages, images),
            ApiEvent::Error { code, message } => {
                return Err(Error::new(ErrorKind::Harness(code), message));
            }
            other => return Err(unexpected("history for the requested session", &other)),
        };
        let mut preceding = Vec::new();
        while let Some((order, event)) = self.lookahead.take().or_else(|| self.rx.try_recv().ok()) {
            if order > boundary {
                self.lookahead.set(Some((order, event)));
                break;
            }
            preceding.push(event);
        }
        Ok(HistorySnapshot {
            messages,
            images,
            preceding,
        })
    }
}

impl Iterator for EventStream {
    type Item = ApiEvent;
    fn next(&mut self) -> Option<ApiEvent> {
        EventStream::next(self)
    }
}

impl Drop for EventStream {
    fn drop(&mut self) {
        if let Ok(mut subs) = self.inner.subscribers.lock() {
            subs.retain(|(id, _, _)| *id != self.id);
        }
    }
}

/// A live subscription: (id, session filter, sink).
type Subscriber = (u64, Option<String>, Sender<(u64, ApiEvent)>);

struct Inner {
    writer: Mutex<Box<dyn Write + Send>>,
    /// Requests waiting for their `reply_to` frame.
    pending: Mutex<HashMap<u64, Sender<(ServerFrame, u64)>>>,
    /// Live subscriptions: (id, session filter, sink).
    subscribers: Mutex<Vec<Subscriber>>,
    // Odd ids for requests, even for notifications, so late replies need no tombstones.
    next_id: AtomicU64,
    next_sub: AtomicU64,
    closed: AtomicBool,
    disconnect_reason: Mutex<Option<Error>>,
    request_timeout: Option<Duration>,
    socket_path: std::path::PathBuf,
    client_name: String,
    native_socket: bool,
    ssh_process: Option<Arc<SshProcess>>,
    shutdown: Option<Arc<dyn Fn() + Send + Sync>>,
    client_handles: AtomicUsize,
}

/// Connected harness client.
///
/// Replies are correlated by the `reply_to` id the server echoes; anything
/// without one is a stream event and goes to every subscriber.
pub struct JcodeClient {
    inner: Arc<Inner>,
    ssh_options: Option<SshConnectOptions>,
    instance: Option<Arc<LaunchedInstance>>,
    /// State directory of the private instance this client owns, if any.
    pub instance_home: Option<std::path::PathBuf>,
    /// Server identity from the handshake, e.g. "jcode-harness-api-bridge/0.1.0".
    pub server: String,
    /// Capability strings advertised by the server.
    pub capabilities: Vec<String>,
}

impl Clone for JcodeClient {
    fn clone(&self) -> Self {
        self.inner.client_handles.fetch_add(1, Ordering::Relaxed);
        Self {
            inner: Arc::clone(&self.inner),
            ssh_options: self.ssh_options.clone(),
            instance: self.instance.clone(),
            instance_home: self.instance_home.clone(),
            server: self.server.clone(),
            capabilities: self.capabilities.clone(),
        }
    }
}

impl Drop for JcodeClient {
    fn drop(&mut self) {
        if self.inner.client_handles.fetch_sub(1, Ordering::AcqRel) == 1
            && let Some(shutdown) = &self.inner.shutdown
        {
            shutdown();
        }
    }
}

impl JcodeClient {
    /// Retain this client's shared SSH master for reconnecting independent API
    /// channels. Returns None for isolated or already closed SSH channels.
    #[cfg(unix)]
    pub fn shared_ssh_transport(&self) -> Option<crate::SharedSshTransport> {
        self.inner
            .ssh_process
            .as_ref()
            .and_then(|process| process.shared_transport())
    }

    /// Connect to a remote shared harness using system SSH credentials/config.
    ///
    /// The remote must have `jcode api --stdio`. Dropping the last client clone
    /// kills and reaps SSH, but leaves the remote shared daemon running. This
    /// never launches a local runtime or falls back to local session data.
    pub fn connect_ssh(options: SshConnectOptions) -> Result<Self> {
        let transport = SshTransport::spawn(&options)?;
        Self::over_ssh(transport, options)
    }

    pub(crate) fn over_ssh(transport: SshTransport, options: SshConnectOptions) -> Result<Self> {
        let process = Arc::clone(&transport.process);
        // Also interrupts a blocked hello write, not just the reply wait.
        let (deadline, watchdog) = process.startup_deadline(options.connect_timeout);
        let connect = ConnectOptions {
            socket_path: None,
            client_name: options.client_name.clone(),
            supports_user_response: options.supports_user_response,
            supports_inline_html: options.supports_inline_html,
            request_timeout: options.request_timeout,
            ensure_runtime: false,
        };
        // A remote connection has no local socket path. Do not resolve the
        // user's local configuration just to manufacture one.
        let result = Self::over(
            Box::new(transport),
            &connect,
            std::path::PathBuf::new(),
            false,
            Some((options, Arc::clone(&process))),
        );
        let _ = deadline.send(());
        let _ = watchdog.join();
        let result = if process.timed_out.load(Ordering::Acquire) {
            Err(Error::new(
                ErrorKind::StartupTimeout,
                "SSH startup and handshake timed out",
            ))
        } else {
            result
        };
        result.map_err(|error| {
            process.shutdown();
            let message = if error.kind == ErrorKind::Disconnected {
                process.diagnostic()
            } else {
                format!("{}; {}", error.message, process.diagnostic())
            };
            Error::new(
                if error.kind == ErrorKind::Timeout || process.timed_out.load(Ordering::Acquire) {
                    ErrorKind::StartupTimeout
                } else {
                    error.kind
                },
                message,
            )
        })
    }

    /// The socket this client is talking to. Empty for SSH connections.
    pub fn socket_path(&self) -> &std::path::Path {
        &self.inner.socket_path
    }

    /// Whether the server advertises a capability.
    ///
    /// Capabilities are how a client learns what this particular server can do
    /// before depending on it. `permissions`, for instance, is absent from the
    /// current bridge: it never issues permission prompts, so a client that
    /// waits for one waits forever. Check rather than assume.
    pub fn supports(&self, capability: &str) -> bool {
        self.capabilities.iter().any(|c| c == capability)
    }

    /// Send a raw request and wait for its reply frame.
    pub fn request(&self, request: ApiRequest) -> Result<ServerFrame> {
        self.request_with_timeout(request, self.inner.request_timeout)
    }

    fn request_with_timeout(
        &self,
        request: ApiRequest,
        timeout: Option<Duration>,
    ) -> Result<ServerFrame> {
        self.request_ordered(request, timeout)
            .map(|(frame, _)| frame)
    }

    fn request_ordered(
        &self,
        request: ApiRequest,
        timeout: Option<Duration>,
    ) -> Result<(ServerFrame, u64)> {
        let (tx, rx) = channel();
        let id = self.inner.next_id.fetch_add(2, Ordering::Relaxed);
        self.inner.pending.lock().map_err(poisoned)?.insert(id, tx);
        if let Err(error) = self.write(ClientFrame::new(id, request.clone())) {
            self.inner.pending.lock().map_err(poisoned)?.remove(&id);
            return Err(error);
        }
        let received = match timeout {
            Some(timeout) => rx.recv_timeout(timeout).map_err(|error| match error {
                RecvTimeoutError::Timeout => Error::new(
                    ErrorKind::Timeout,
                    format!("no reply to {} within {timeout:?}", request_name(&request)),
                ),
                RecvTimeoutError::Disconnected => self.disconnect_error(),
            }),
            None => rx.recv().map_err(|_| self.disconnect_error()),
        };
        if received.is_err() {
            self.inner.pending.lock().map_err(poisoned)?.remove(&id);
        }
        received
    }

    /// Write a request without expecting a request-level reply.
    pub fn notify(&self, request: ApiRequest) -> Result<()> {
        let id = self.inner.next_id.fetch_add(2, Ordering::Relaxed) + 1;
        self.write(ClientFrame::new(id, request))
    }

    fn write(&self, frame: ClientFrame) -> Result<()> {
        if self.inner.closed.load(Ordering::Relaxed) {
            return Err(self.disconnect_error());
        }
        let mut writer = self.inner.writer.lock().map_err(poisoned)?;
        write_frame(&mut *writer, &frame).map_err(|error| {
            if let Some(process) = &self.inner.ssh_process {
                process.shutdown();
                Error::new(
                    ErrorKind::Disconnected,
                    format!("{error}; {}", process.diagnostic()),
                )
            } else {
                Error::from(error)
            }
        })
    }

    /// The terminal reader failure, once known. Malformed frames carry
    /// `ErrorKind::Protocol` so callers can stop retrying corrupt history.
    /// An ordinary EOF remains reconnectable (`ErrorKind::Disconnected`).
    pub fn disconnect_reason(&self) -> Option<Error> {
        // A poisoned lock still holds the recorded cause. Report it rather
        // than degrading to a generic disconnect.
        match self.inner.disconnect_reason.lock() {
            Ok(reason) => reason.clone(),
            Err(poisoned) => poisoned.into_inner().clone(),
        }
    }

    fn disconnect_error(&self) -> Error {
        if let Some(mut error) = self.disconnect_reason() {
            if let Some(process) = &self.inner.ssh_process {
                error.message = format!("{}; {}", error.message, process.diagnostic());
            }
            return error;
        }
        match &self.inner.ssh_process {
            Some(process) => Error::new(ErrorKind::Disconnected, process.diagnostic()),
            None => closed_error(),
        }
    }

    /// Send a request, failing when the server replies with an error frame.
    fn request_ok(&self, request: ApiRequest) -> Result<ServerFrame> {
        let frame = self.request(request)?;
        match frame.event {
            ApiEvent::Error { code, message } => Err(Error::new(ErrorKind::Harness(code), message)),
            _ => Ok(frame),
        }
    }

    /// Subscribe to stream events, optionally filtered to one session.
    ///
    /// Frames that arrive between reads are buffered, so a consumer that does
    /// slow work in the loop body does not silently drop deltas.
    pub fn events(&self, session_id: Option<&str>) -> EventStream {
        let (tx, rx) = channel();
        let id = self.inner.next_sub.fetch_add(1, Ordering::Relaxed);
        if let Ok(mut subs) = self.inner.subscribers.lock() {
            subs.push((id, session_id.map(str::to_string), tx));
        }
        EventStream {
            rx,
            lookahead: Cell::new(None),
            id,
            inner: Arc::clone(&self.inner),
        }
    }

    pub fn ping(&self) -> Result<()> {
        self.request_ok(ApiRequest::Ping).map(drop)
    }

    /// Whether the connection has been closed or lost.
    pub fn is_closed(&self) -> bool {
        self.inner.closed.load(Ordering::Relaxed)
    }
}

mod connect;
mod controls;
mod events;
mod runtime;
mod sessions;
mod turn;
pub use events::{GlobalEventStream, GlobalEventsOptions};
mod session_tools;
mod types;
pub use types::*;

fn closed_error() -> Error {
    Error::new(ErrorKind::Disconnected, "harness connection closed")
}

fn poisoned<T>(_: std::sync::PoisonError<T>) -> Error {
    Error::new(ErrorKind::Transport, "harness client state was poisoned")
}

fn unexpected(want: &str, got: &ApiEvent) -> Error {
    Error::new(
        ErrorKind::UnexpectedReply,
        format!("expected {want}, got {got:?}"),
    )
}

/// The wire name of a request, for error text.
fn request_name(request: &ApiRequest) -> String {
    serde_json::to_value(request)
        .ok()
        .and_then(|value| {
            value
                .get("req")
                .and_then(|r| r.as_str().map(str::to_string))
        })
        .unwrap_or_else(|| "request".to_string())
}
