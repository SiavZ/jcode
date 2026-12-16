// Purpose: Manage OpenSSH child pipes, run remote scripts and lease a shared master to independent channels on Unix.
// Invariants: Only the final owner shuts down the master. The remote shared daemon survives channel shutdown.
// Outbound module/file tree:
// crates/jcode-sdk/src/ssh.rs
// ├── crates/jcode-sdk/src/errors.rs
// ├── crates/jcode-sdk/src/lib.rs
// ├── crates/jcode-sdk/src/shared_ssh_tests.rs
// ├── crates/jcode-sdk/src/ssh/options.rs
// ├── crates/jcode-sdk/src/ssh/tests.rs
// ├── crates/jcode-sdk/src/ssh_integration_tests.rs
// ├── crates/jcode-sys/src/lib.rs
// ├── external: OpenSSH [runtime]
// ├── external: libc [runtime]
// ├── external: std [runtime]
// └── external: tempfile [runtime]
// Inbound consuming file tree:
// crates/jcode-sdk/src/ssh.rs
// ├── crates/jcode-sdk/src/client.rs
// ├── crates/jcode-sdk/src/client/connect.rs
// ├── crates/jcode-sdk/src/lib.rs
// ├── crates/jcode-sdk/src/shared_ssh_tests.rs
// ├── crates/jcode-sdk/src/ssh/tests.rs
// └── crates/jcode-sdk/src/ssh_integration_tests.rs
//! System OpenSSH transport. Authentication and host aliases come from the user's SSH setup.

use crate::{ConnectOptions, Error, ErrorKind, Result, Transport};
use std::io::{BufRead, BufReader, Read, Write};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

mod options;
pub use options::SshConnectOptions;
pub(crate) use options::shell_quote;

impl SshConnectOptions {
    /// Run a POSIX shell script on the host with the same authentication,
    /// host-key pinning and hardening as the API connection.
    ///
    /// The script travels on stdin (`sh -s`), never in argv, so it may carry
    /// secrets. `$JCODE_BIN` names the configured remote binary. The process is
    /// killed when `timeout` elapses. Output is returned even on a non-zero exit.
    pub fn run_script(&self, script: &[u8], timeout: Duration) -> Result<std::process::Output> {
        let remote = format!(
            "PATH=\"$HOME/.local/bin:$HOME/.cargo/bin:$PATH\"; export PATH; JCODE_BIN={}; export JCODE_BIN; exec sh -s",
            shell_quote(&self.remote_binary)
        );
        let mut command = self.command_for(None, &remote)?;
        command
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        let mut child = command
            .spawn()
            .map_err(|e| Error::new(ErrorKind::Transport, format!("could not start ssh: {e}")))?;
        let mut stdin = child.stdin.take().expect("piped stdin");
        let script = script.to_vec();
        let writer = std::thread::spawn(move || {
            let _ = stdin.write_all(&script);
        });
        let read = |mut pipe: Box<dyn Read + Send>| {
            std::thread::spawn(move || {
                let mut bytes = Vec::new();
                let _ = pipe.by_ref().take(1024 * 1024).read_to_end(&mut bytes);
                bytes
            })
        };
        let stdout = read(Box::new(child.stdout.take().expect("piped stdout")));
        let stderr = read(Box::new(child.stderr.take().expect("piped stderr")));
        let deadline = std::time::Instant::now() + timeout;
        let status = loop {
            if let Some(status) = child
                .try_wait()
                .map_err(|e| Error::new(ErrorKind::Transport, format!("ssh wait failed: {e}")))?
            {
                break status;
            }
            if std::time::Instant::now() >= deadline {
                let _ = child.kill();
                let _ = child.wait();
                return Err(Error::new(ErrorKind::Timeout, "remote script timed out"));
            }
            std::thread::sleep(Duration::from_millis(50));
        };
        let _ = writer.join();
        Ok(std::process::Output {
            status,
            stdout: stdout.join().unwrap_or_default(),
            stderr: stderr.join().unwrap_or_default(),
        })
    }
}

/// An opt-in, run-scoped authenticated SSH connection shared by independent clients.
///
/// `new` validates options but performs no network I/O. Clones share one lazily
/// started foreground OpenSSH master. Each `connect` starts a separate remote
/// `jcode api --stdio` bridge, never a clone of an attached API connection.
/// Returned clients retain the master even if all public transport handles drop.
/// The final owner kills/reaps only its own master/process group and removes its
/// private 0700 temporary directory. No remote daemon is stopped.
///
/// Options and target identity are immutable per instance. SSH config is resolved
/// at first connection, not watched: replace this object when config/alias targets
/// change. A failed/dead master is not restarted and channels never fall back to
/// a fresh authenticated connection. Replace the owner explicitly to reconnect.
/// Server `MaxSessions` limits apply (commonly 10 channels per master). Failed
/// connection attempts are safe to retry with a new owner, but session creation
/// requests must never be retried automatically after an ambiguous disconnect.
///
/// This synchronous API has bounded startup, not an asynchronous cancellation
/// token. Run it on a blocking worker. Dropping an unstarted owner is immediate.
#[cfg(unix)]
#[derive(Clone)]
pub struct SharedSshTransport {
    inner: Arc<SharedSshInner>,
}

/// A non-owning pool entry. Idle entries cannot keep a VM's SSH connection alive.
#[cfg(unix)]
#[derive(Clone)]
pub struct WeakSharedSshTransport {
    inner: std::sync::Weak<SharedSshInner>,
}

#[cfg(unix)]
impl WeakSharedSshTransport {
    pub fn upgrade(&self) -> Option<SharedSshTransport> {
        self.inner
            .upgrade()
            .map(|inner| SharedSshTransport { inner })
    }
}

#[cfg(unix)]
struct SharedSshInner {
    options: SshConnectOptions,
    // Drop the process before the directory, even on setup errors.
    master: Mutex<Option<Result<Arc<SshProcess>>>>,
    directory: tempfile::TempDir,
}

#[cfg(unix)]
impl SharedSshTransport {
    pub fn downgrade(&self) -> WeakSharedSshTransport {
        WeakSharedSshTransport {
            inner: Arc::downgrade(&self.inner),
        }
    }

    pub fn new(options: SshConnectOptions) -> Result<Self> {
        use std::os::unix::fs::PermissionsExt;
        options.validate()?;
        let directory = tempfile::Builder::new()
            .prefix("jcode-ssh-")
            .tempdir()
            .map_err(|e| {
                Error::new(
                    ErrorKind::ConnectFailed,
                    format!("private SSH directory: {e}"),
                )
            })?;
        std::fs::set_permissions(directory.path(), std::fs::Permissions::from_mode(0o700))
            .map_err(|e| {
                Error::new(
                    ErrorKind::ConnectFailed,
                    format!("private SSH permissions: {e}"),
                )
            })?;
        if directory.path().join("master").as_os_str().len() >= 100 {
            return Err(Error::new(
                ErrorKind::InvalidOption,
                "temporary directory path is too long for an SSH control socket",
            ));
        }
        Ok(Self {
            inner: Arc::new(SharedSshInner {
                options,
                master: Mutex::new(None),
                directory,
            }),
        })
    }

    pub(crate) fn open_channel(
        &self,
        configure: impl Fn(Command) -> Command,
    ) -> Result<(SshTransport, SshConnectOptions)> {
        let deadline = std::time::Instant::now() + self.inner.options.connect_timeout;
        let socket = self.inner.directory.path().join("master");
        let timeout = || {
            Error::new(
                ErrorKind::StartupTimeout,
                "shared SSH startup and handshake timed out",
            )
        };
        // A timed acquisition prevents queued concurrent callers exceeding their
        // own budget while a single caller authenticates the initial master.
        let mut state = loop {
            match self.inner.master.try_lock() {
                Ok(state) => break state,
                Err(std::sync::TryLockError::Poisoned(_)) => {
                    return Err(Error::new(
                        ErrorKind::ConnectFailed,
                        "shared SSH setup was interrupted",
                    ));
                }
                Err(std::sync::TryLockError::WouldBlock) => {
                    if std::time::Instant::now() >= deadline {
                        return Err(timeout());
                    }
                    std::thread::sleep(Duration::from_millis(5));
                }
            }
        };
        if state.is_none() {
            *state = Some((|| {
                let transport = SshTransport::spawn_command(configure(
                    self.inner
                        .options
                        .command_with_control(Some((&socket, true)))?,
                ))?;
                let process = Arc::clone(&transport.process);
                drop(transport);
                loop {
                    if std::os::unix::net::UnixStream::connect(&socket).is_ok() {
                        return Ok(process);
                    }
                    let exited = process.stderr_done.lock().ok().is_some_and(|done| {
                        done.as_ref().is_some_and(|rx| {
                            !matches!(rx.try_recv(), Err(std::sync::mpsc::TryRecvError::Empty))
                        })
                    });
                    if exited || std::time::Instant::now() >= deadline {
                        process.shutdown();
                        return Err(Error::new(
                            if exited {
                                ErrorKind::ConnectFailed
                            } else {
                                ErrorKind::StartupTimeout
                            },
                            process.diagnostic(),
                        ));
                    }
                    std::thread::sleep(Duration::from_millis(5));
                }
            })());
        }
        state
            .as_ref()
            .expect("initialized master")
            .as_ref()
            .map_err(Clone::clone)?;
        drop(state);
        let remaining = deadline
            .checked_duration_since(std::time::Instant::now())
            .filter(|d| !d.is_zero())
            .ok_or_else(timeout)?;
        // Even if the socket disappears after setup, ProxyCommand=false ensures
        // OpenSSH cannot silently establish a second authenticated connection.
        let mut transport = SshTransport::spawn_command(configure(
            self.inner
                .options
                .command_with_control(Some((&socket, false)))?,
        ))?;
        let process = Arc::get_mut(&mut transport.process).expect("new SSH process");
        process.shared_owner = Mutex::new(Some(Arc::clone(&self.inner)));
        process.was_shared = true;
        let mut options = self.inner.options.clone();
        options.connect_timeout = remaining;
        Ok((transport, options))
    }
}

const STDERR_LIMIT: usize = 16 * 1024;

#[cfg(all(test, unix))]
#[path = "ssh_integration_tests.rs"]
mod integration_tests;

#[cfg(all(test, unix))]
#[path = "shared_ssh_tests.rs"]
mod shared_tests;

pub(crate) struct SshProcess {
    pub(crate) timed_out: AtomicBool,
    child: Mutex<Option<Child>>,
    status: Mutex<Option<std::process::ExitStatus>>,
    stderr: Arc<Mutex<Vec<u8>>>,
    stderr_done: Mutex<Option<std::sync::mpsc::Receiver<()>>>,
    // Session channels retain the master even after the public owner is dropped.
    #[cfg(unix)]
    shared_owner: Mutex<Option<Arc<SharedSshInner>>>,
    #[cfg(unix)]
    pub(crate) was_shared: bool,
}

impl SshProcess {
    #[cfg(unix)]
    pub(crate) fn shared_transport(&self) -> Option<SharedSshTransport> {
        self.shared_owner
            .lock()
            .ok()?
            .as_ref()
            .map(|inner| SharedSshTransport {
                inner: Arc::clone(inner),
            })
    }

    pub(crate) fn startup_deadline(
        self: &Arc<Self>,
        timeout: Duration,
    ) -> (std::sync::mpsc::Sender<()>, std::thread::JoinHandle<()>) {
        let (cancel, cancelled) = std::sync::mpsc::channel();
        let process = Arc::clone(self);
        let watchdog = std::thread::spawn(move || {
            if matches!(
                cancelled.recv_timeout(timeout),
                Err(std::sync::mpsc::RecvTimeoutError::Timeout)
            ) {
                process.timed_out.store(true, Ordering::Release);
                process.shutdown();
            }
        });
        (cancel, watchdog)
    }

    pub(crate) fn shutdown(&self) {
        if let Ok(mut child) = self.child.lock()
            && let Some(mut child) = child.take()
        {
            // A dedicated process group also closes ProxyCommand helpers.
            #[cfg(unix)]
            if let Err(error) = jcode_sys::kill_group(child.id() as i32, libc::SIGKILL)
                && error.raw_os_error() != Some(libc::ESRCH)
            {
                eprintln!("jcode SDK could not terminate the SSH process group: {error}");
            }
            let _ = child.kill();
            if let Ok(status) = child.wait()
                && let Ok(mut saved) = self.status.lock()
            {
                *saved = Some(status);
            }
        }
        // Retained EventStreams can outlive the last client. A closed channel
        // must not retain an otherwise idle authenticated master.
        #[cfg(unix)]
        if let Ok(mut owner) = self.shared_owner.lock() {
            owner.take();
        }
        // Usually EOF arrives immediately. Never hang cleanup on an inherited
        // stderr handle held by a configured external SSH helper.
        if let Ok(mut done) = self.stderr_done.lock()
            && let Some(done) = done.take()
        {
            let _ = done.recv_timeout(Duration::from_millis(100));
        }
    }

    pub(crate) fn diagnostic(&self) -> String {
        let detail = self
            .stderr
            .lock()
            .map(|bytes| String::from_utf8_lossy(&bytes).trim().to_string())
            .unwrap_or_default();
        let status = self
            .status
            .lock()
            .ok()
            .and_then(|s| *s)
            .map(|s| format!(" ({s})"))
            .unwrap_or_default();
        format!(
            "SSH harness connection closed{status}. Check SSH authentication and known_hosts, and that remote jcode supports `api --stdio`.{}",
            if detail.is_empty() {
                String::new()
            } else {
                format!(" SSH stderr: {detail}")
            }
        )
    }
}

impl Drop for SshProcess {
    fn drop(&mut self) {
        self.shutdown();
    }
}

pub(crate) struct SshTransport {
    pub(crate) process: Arc<SshProcess>,
    reader: Option<std::process::ChildStdout>,
    writer: Option<std::process::ChildStdin>,
}

impl SshTransport {
    pub(crate) fn spawn(options: &SshConnectOptions) -> Result<Self> {
        Self::spawn_command(options.command()?)
    }

    pub(crate) fn spawn_command(mut command: Command) -> Result<Self> {
        #[cfg(unix)]
        {
            use std::os::unix::process::CommandExt;
            command.process_group(0);
        }
        let mut child = command
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|error| {
                Error::new(
                    ErrorKind::ConnectFailed,
                    format!("could not start system ssh: {error}"),
                )
            })?;
        let reader = child.stdout.take();
        let writer = child.stdin.take();
        let mut stderr_pipe = child.stderr.take().expect("piped stderr");
        let stderr = Arc::new(Mutex::new(Vec::new()));
        let buffer = Arc::clone(&stderr);
        let (done_tx, done_rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let mut chunk = [0; 4096];
            loop {
                match stderr_pipe.read(&mut chunk) {
                    Ok(0) => break,
                    Ok(n) => {
                        if let Ok(mut bytes) = buffer.lock() {
                            bytes.extend_from_slice(&chunk[..n]);
                            if bytes.len() > STDERR_LIMIT {
                                let excess = bytes.len() - STDERR_LIMIT;
                                bytes.drain(..excess);
                            }
                        }
                    }
                    Err(error) if error.kind() == std::io::ErrorKind::Interrupted => continue,
                    Err(_) => break,
                }
            }
            let _ = done_tx.send(());
        });
        let process = Arc::new(SshProcess {
            timed_out: AtomicBool::new(false),
            child: Mutex::new(Some(child)),
            status: Mutex::new(None),
            stderr,
            stderr_done: Mutex::new(Some(done_rx)),
            #[cfg(unix)]
            shared_owner: Mutex::new(None),
            #[cfg(unix)]
            was_shared: false,
        });
        Ok(Self {
            process,
            reader,
            writer,
        })
    }
}

impl Transport for SshTransport {
    fn shutdown_handle(&self) -> Option<Arc<dyn Fn() + Send + Sync>> {
        let process = Arc::clone(&self.process);
        Some(Arc::new(move || process.shutdown()))
    }

    fn split(mut self: Box<Self>) -> Result<(Box<dyn BufRead + Send>, Box<dyn Write + Send>)> {
        Ok((
            Box::new(BufReader::new(self.reader.take().expect("SSH stdout"))),
            Box::new(self.writer.take().expect("SSH stdin")),
        ))
    }
}

#[cfg(all(test, unix))]
mod tests;
