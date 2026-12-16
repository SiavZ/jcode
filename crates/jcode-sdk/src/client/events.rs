// Purpose: Expose bounded event subscriptions spanning all discovered sessions.
// Invariants: Global shutdown wakes discovery and drops child clients outside the subscriber lock.
// Outbound module/file tree:
// crates/jcode-sdk/src/client/events.rs
// ├── crates/jcode-harness-api/src/lib.rs
// ├── crates/jcode-sdk/src/client.rs
// ├── crates/jcode-sdk/src/client/global_session_workers.rs
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-sdk/src/client/events.rs
// ├── crates/jcode-sdk/src/client.rs
// ├── crates/jcode-sdk/src/client/global_session_workers.rs
// └── crates/jcode-sdk/src/sdk_tests/parity.rs
use super::*;

#[path = "global_session_workers.rs"]
mod global_session_workers;
use global_session_workers::discover_global_sessions;

/// Discovery and buffering controls for [`JcodeClient::global_events`].
#[derive(Debug, Clone, Copy)]
pub struct GlobalEventsOptions {
    /// How often persisted sessions are rescanned. Zero performs one scan.
    pub discovery_interval: Duration,
    /// Maximum events waiting for the consumer before the stream fails loudly.
    pub max_buffered_events: usize,
}

impl Default for GlobalEventsOptions {
    fn default() -> Self {
        Self {
            discovery_interval: Duration::from_secs(1),
            max_buffered_events: 10_000,
        }
    }
}

struct GlobalEventControl {
    stopped: AtomicBool,
    terminal_error: Mutex<Option<Error>>,
    children: Mutex<HashMap<String, JcodeClient>>,
    tx: SyncSender<ApiEvent>,
    max_buffered_events: usize,
    wake_lock: Mutex<()>,
    wake: Condvar,
}

/// Events fanned in from every persisted and newly-created session.
///
/// Delivery begins when each per-session child attaches. Ordering is preserved
/// within a session; no total order across sessions is promised. Dropping this
/// stream cancels discovery and closes all child connections.
pub struct GlobalEventStream {
    rx: Receiver<ApiEvent>,
    control: Arc<GlobalEventControl>,
    discovery: Option<std::thread::JoinHandle<()>>,
}

impl GlobalEventStream {
    /// Block for the next event, returning the terminal stream error once.
    pub fn next(&self) -> Result<Option<ApiEvent>> {
        loop {
            if let Some(error) = take_global_error(&self.control) {
                return Err(error);
            }
            if self.control.stopped.load(Ordering::Acquire) {
                return Ok(None);
            }
            match self.rx.recv_timeout(Duration::from_millis(50)) {
                Ok(event) => {
                    if let Some(error) = take_global_error(&self.control) {
                        return Err(error);
                    }
                    if self.control.stopped.load(Ordering::Acquire) {
                        return Ok(None);
                    }
                    return Ok(Some(event));
                }
                Err(RecvTimeoutError::Timeout) => {
                    if self.control.stopped.load(Ordering::Acquire) {
                        if let Some(error) = take_global_error(&self.control) {
                            return Err(error);
                        }
                        return Ok(None);
                    }
                }
                Err(RecvTimeoutError::Disconnected) => return Ok(None),
            }
        }
    }

    /// Wait up to `timeout` for an event. `Ok(None)` means timeout or shutdown.
    pub fn next_timeout(&self, timeout: Duration) -> Result<Option<ApiEvent>> {
        if let Some(error) = take_global_error(&self.control) {
            return Err(error);
        }
        if self.control.stopped.load(Ordering::Acquire) {
            return Ok(None);
        }
        match self.rx.recv_timeout(timeout) {
            Ok(event) => {
                if let Some(error) = take_global_error(&self.control) {
                    Err(error)
                } else if self.control.stopped.load(Ordering::Acquire) {
                    Ok(None)
                } else {
                    Ok(Some(event))
                }
            }
            Err(RecvTimeoutError::Timeout) | Err(RecvTimeoutError::Disconnected) => {
                if let Some(error) = take_global_error(&self.control) {
                    Err(error)
                } else {
                    Ok(None)
                }
            }
        }
    }
}

impl Iterator for GlobalEventStream {
    type Item = Result<ApiEvent>;

    fn next(&mut self) -> Option<Self::Item> {
        GlobalEventStream::next(self).transpose()
    }
}

impl Drop for GlobalEventStream {
    fn drop(&mut self) {
        stop_global_stream(&self.control, None);
        if let Some(discovery) = self.discovery.take() {
            // Closing has no error channel. The worker reports failures through the stream.
            drop(discovery.join());
        }
    }
}

fn take_global_error(control: &GlobalEventControl) -> Option<Error> {
    match control.terminal_error.lock() {
        Ok(mut error) => error.take(),
        Err(_) => None,
    }
}

fn stop_global_stream(control: &GlobalEventControl, error: Option<Error>) {
    if let Some(error) = error
        && let Ok(mut terminal) = control.terminal_error.lock()
        && terminal.is_none()
    {
        *terminal = Some(error);
    }
    control.stopped.store(true, Ordering::Release);
    control.wake.notify_all();
    if let Ok(mut children) = control.children.lock() {
        let detached = std::mem::take(&mut *children);
        drop(children);
        drop(detached);
    }
}

impl JcodeClient {
    /// Stream events from all persisted and newly-created sessions.
    ///
    /// The bridge attaches one session per connection, so this discovers
    /// sessions repeatedly, owns one native child connection per session, and
    /// fans their events into a bounded queue. A disconnected child is removed
    /// and attached again by a later discovery pass.
    pub fn global_events(&self, options: GlobalEventsOptions) -> Result<GlobalEventStream> {
        if !self.inner.native_socket && self.ssh_options.is_none() {
            return Err(Error::new(
                ErrorKind::UnsupportedTransport,
                "global_events requires a native socket or SSH connection; custom transports cannot be cloned into per-session child connections",
            ));
        }
        if self.is_closed() {
            return Err(self.disconnect_error());
        }
        if options.max_buffered_events == 0 {
            return Err(Error::new(
                ErrorKind::InvalidOption,
                "max_buffered_events must be positive",
            ));
        }

        let (tx, rx) = sync_channel(options.max_buffered_events);
        let control = Arc::new(GlobalEventControl {
            stopped: AtomicBool::new(false),
            terminal_error: Mutex::new(None),
            children: Mutex::new(HashMap::new()),
            tx,
            max_buffered_events: options.max_buffered_events,
            wake_lock: Mutex::new(()),
            wake: Condvar::new(),
        });
        let parent = self.clone();
        let discovery_control = Arc::clone(&control);
        let discovery = std::thread::spawn(move || {
            discover_global_sessions(parent, discovery_control, options.discovery_interval);
        });
        Ok(GlobalEventStream {
            rx,
            control,
            discovery: Some(discovery),
        })
    }
}
