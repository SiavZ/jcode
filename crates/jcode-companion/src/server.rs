// Purpose: Serve desktop requests, renew power leases and supervise optional login-session workers.
// Invariants: Check capabilities before dispatch, reject oversized requests and release owned power and socket state on shutdown.
// Outbound module/file tree:
// crates/jcode-companion/src/server.rs
// ├── crates/jcode-base/src/browser.rs
// ├── crates/jcode-base/src/companion_client.rs
// ├── crates/jcode-base/src/config.rs
// ├── crates/jcode-base/src/env.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/terminal_launch.rs
// ├── crates/jcode-companion/src/lid_override.rs
// ├── crates/jcode-companion/src/server/terminal.rs
// ├── crates/jcode-companion/src/server/tests.rs
// ├── crates/jcode-companion/src/voice.rs
// ├── crates/jcode-desktop-open/src/lib.rs
// ├── crates/jcode-desktop-open/src/target.rs
// ├── crates/jcode-transport/src/lib.rs
// ├── external: anyhow [runtime]
// ├── external: serde_json [runtime]
// ├── external: std [runtime]
// └── external: tokio [runtime]
// Inbound consuming file tree:
// crates/jcode-companion/src/server.rs
// ├── crates/jcode-companion/src/lib.rs
// └── crates/jcode-companion/src/server/tests.rs
//! Socket server and request handlers.

use crate::lid_override::LidOverride;
use anyhow::{Context, Result};
use jcode_base::companion_client::{
    CompanionRequest, CompanionResponse, PROTOCOL_VERSION, socket_path,
};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};

mod terminal;
use terminal::terminal_command_from_request;

/// The server re-reports activity every few seconds while a turn runs. If the
/// reports stop (server crashed or was killed), release the lid override
/// rather than holding it until the companion exits.
const POWER_LEASE: Duration = Duration::from_secs(30);
const BRIDGE_UPDATE_INTERVAL: Duration = Duration::from_secs(60 * 60);
const MAX_REQUEST_BYTES: usize = 64 * 1024;

#[derive(Debug, Clone)]
pub struct CompanionOptions {
    pub socket: PathBuf,
    /// Run the global push-to-talk listener (Linux).
    pub voice: bool,
    /// Periodically update an installed browser bridge.
    pub browser_updates: bool,
    /// Live waveform in the focused Jcode CLI during push-to-talk.
    pub voice_waveform: bool,
    /// Desktop notifications for push-to-talk state.
    pub voice_notifications: bool,
    /// Bare Fn hold talks to the always-on Jarvis session.
    pub jarvis_fn_key: bool,
    /// `"fn"` or `"rightshift"`.
    pub jarvis_key: String,
    /// Fn opens an always-on Jarvis when none is running.
    pub jarvis_fn_launch: bool,
    /// Handle `open` / `reveal` requests.
    pub open: bool,
    /// Handle `spawn_terminal` requests.
    pub spawn_terminal: bool,
    /// Handle `power_activity` (lid override).
    pub lid: bool,
}

impl CompanionOptions {
    /// Options from `[companion]` in the config file.
    pub fn from_config() -> Self {
        let config = &jcode_base::config::config().companion;
        Self {
            socket: socket_path(),
            voice: config.voice,
            browser_updates: config.browser_updates,
            voice_waveform: config.voice_waveform,
            voice_notifications: config.voice_notifications,
            jarvis_fn_key: config.jarvis_fn_key,
            jarvis_key: config.jarvis_key.clone(),
            jarvis_fn_launch: config.jarvis_fn_launch,
            open: config.open,
            spawn_terminal: config.spawn_terminal,
            lid: config.lid,
        }
    }

    /// Capabilities advertised in `status` for these options.
    pub fn capabilities(&self) -> Vec<String> {
        let mut capabilities = Vec::new();
        if self.open {
            capabilities.push("open".to_string());
            capabilities.push("reveal".to_string());
        }
        if self.spawn_terminal {
            capabilities.push("spawn_terminal".to_string());
        }
        if self.lid && cfg!(any(target_os = "macos", windows)) {
            capabilities.push("lid".to_string());
        }
        if self.voice && cfg!(target_os = "linux") {
            capabilities.push("voice".to_string());
        }
        capabilities
    }
}

impl Default for CompanionOptions {
    fn default() -> Self {
        Self {
            socket: socket_path(),
            voice: true,
            browser_updates: true,
            voice_waveform: true,
            voice_notifications: true,
            jarvis_fn_key: false,
            jarvis_key: "fn".to_string(),
            jarvis_fn_launch: true,
            open: true,
            spawn_terminal: true,
            lid: true,
        }
    }
}

type TerminalLauncher =
    dyn Fn(jcode_base::terminal_launch::TerminalCommand, PathBuf) -> Result<bool> + Send + Sync;

/// Shared state for request handlers.
pub struct Companion {
    lid: Mutex<LidState>,
    capabilities: Vec<String>,
    terminal_launcher: Arc<TerminalLauncher>,
}

struct LidState {
    lid: Option<LidOverride>,
    active_until: Option<Instant>,
}

impl Companion {
    fn new(capabilities: Vec<String>) -> Self {
        // A disabled lid feature must never touch the OS setting.
        let mut lid = if capabilities.iter().any(|c| c == "lid") {
            LidOverride::for_current_platform()
        } else {
            None
        };
        // Repair settings a crashed earlier owner left behind.
        if let Some(lid) = lid.as_mut() {
            lid.recover_stale();
        }
        Self {
            lid: Mutex::new(LidState {
                lid,
                active_until: None,
            }),
            capabilities,
            terminal_launcher: Arc::new(|command, cwd| {
                jcode_base::terminal_launch::spawn_command_in_new_terminal(&command, &cwd)
            }),
        }
    }

    fn has(&self, capability: &str) -> bool {
        self.capabilities.iter().any(|c| c == capability)
    }

    pub async fn handle(&self, request: CompanionRequest) -> CompanionResponse {
        // Disabled features answer as an error, so clients use their local
        // fallback (open, terminals) or skip the effect (lid).
        let required = match &request {
            CompanionRequest::Status => None,
            CompanionRequest::Open { .. } => Some("open"),
            CompanionRequest::Reveal { .. } => Some("reveal"),
            CompanionRequest::SpawnTerminal { .. }
            | CompanionRequest::SpawnTerminalWithRuntime { .. } => Some("spawn_terminal"),
            CompanionRequest::PowerActivity { .. } => {
                if cfg!(any(target_os = "macos", windows)) {
                    Some("lid")
                } else {
                    None
                }
            }
        };
        if let Some(capability) = required
            && !self.has(capability)
        {
            return CompanionResponse::error(format!(
                "{capability} {}",
                jcode_base::companion_client::DISABLED_SUFFIX
            ));
        }
        match request {
            CompanionRequest::Status => CompanionResponse {
                ok: true,
                message: format!("jcode companion {}", env!("CARGO_PKG_VERSION")),
                protocol: PROTOCOL_VERSION,
                capabilities: self.capabilities.clone(),
            },
            CompanionRequest::Open { target } => match open(&target).await {
                Ok(backend) => CompanionResponse::ok(backend),
                Err(error) => CompanionResponse::error(format!("{error:#}")),
            },
            CompanionRequest::Reveal { path } => {
                let kind = jcode_desktop_open::LocalTargetKind::of(&path);
                match jcode_desktop_open::reveal_target(&path, kind).await {
                    Ok((backend, _)) => CompanionResponse::ok(backend),
                    Err(error) => CompanionResponse::error(format!("{error:#}")),
                }
            }
            request @ (CompanionRequest::SpawnTerminal { .. }
            | CompanionRequest::SpawnTerminalWithRuntime { .. }) => {
                match terminal_command_from_request(request) {
                    Some((command, cwd)) => self.launch_terminal(command, cwd).await,
                    None => {
                        CompanionResponse::error("spawn request did not carry a launchable command")
                    }
                }
            }
            CompanionRequest::PowerActivity { active } => {
                self.set_power_active(active, Instant::now());
                CompanionResponse::ok(if active { "engaged" } else { "released" })
            }
        }
    }

    async fn launch_terminal(
        &self,
        command: jcode_base::terminal_launch::TerminalCommand,
        cwd: PathBuf,
    ) -> CompanionResponse {
        let terminal_launcher = self.terminal_launcher.clone();
        let spawn = tokio::task::spawn_blocking(move || terminal_launcher(command, cwd)).await;
        match spawn {
            Ok(Ok(true)) => CompanionResponse::ok("terminal"),
            Ok(Ok(false)) => CompanionResponse::error("no terminal emulator found"),
            Ok(Err(error)) => CompanionResponse::error(format!("{error:#}")),
            Err(error) => CompanionResponse::error(error.to_string()),
        }
    }

    fn set_power_active(&self, active: bool, now: Instant) {
        let mut state = self.lid.lock().unwrap_or_else(|p| p.into_inner());
        state.active_until = active.then(|| now + POWER_LEASE);
        if let Some(lid) = state.lid.as_mut() {
            lid.set_active(active);
        }
    }

    /// Release the override once the server stops renewing its lease.
    fn expire_power_lease(&self, now: Instant) {
        let mut state = self.lid.lock().unwrap_or_else(|p| p.into_inner());
        if state.active_until.is_some_and(|until| now >= until) {
            state.active_until = None;
            if let Some(lid) = state.lid.as_mut() {
                lid.set_active(false);
            }
            jcode_base::logging::info("companion: power lease expired, lid override released");
        }
    }

    fn release_power(&self) {
        let mut state = self.lid.lock().unwrap_or_else(|p| p.into_inner());
        state.active_until = None;
        if let Some(lid) = state.lid.as_mut() {
            lid.set_active(false);
        }
    }
}

async fn open(target: &str) -> Result<String> {
    let target = jcode_desktop_open::Target::parse(target)?;
    jcode_desktop_open::open_target(&target).await
}

struct Binding {
    listener: jcode_transport::Listener,
    #[cfg(unix)]
    identity: (u64, u64),
}

/// Serialize check/unlink and bind/identify across concurrent companions. The
/// lock is advisory, held only while changing the entry, never while serving.
#[cfg(unix)]
fn lock_socket_dir(path: &Path) -> Result<std::fs::File> {
    let dir = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let lock = std::fs::File::open(dir)?;
    lock.try_lock().context("companion socket directory busy")?;
    Ok(lock)
}

/// The listener fd and its filesystem entry can have different inodes. Track
/// the entry itself, without following a symlink installed in its place.
#[cfg(unix)]
fn socket_identity(path: &Path) -> std::io::Result<Option<(u64, u64)>> {
    use std::io::ErrorKind;
    use std::os::unix::fs::{FileTypeExt, MetadataExt};

    match std::fs::symlink_metadata(path) {
        Ok(meta) => Ok(meta
            .file_type()
            .is_socket()
            .then_some((meta.dev(), meta.ino()))),
        Err(e) if matches!(e.kind(), ErrorKind::NotFound | ErrorKind::NotADirectory) => Ok(None),
        Err(e) => Err(e),
    }
}

/// Run until SIGTERM/SIGINT or the Unix socket is removed or replaced. Fails
/// if another companion already owns the socket.
pub async fn run(options: CompanionOptions) -> Result<()> {
    // Terminal spawns from this process must use the local launcher, never
    // loop back into the companion socket.
    jcode_base::env::set_var("JCODE_COMPANION", "1");

    let binding = bind(&options.socket).await?;
    #[cfg(unix)]
    let listener = &binding.listener;
    // Windows named-pipe acceptance replaces the listening pipe instance.
    #[cfg(windows)]
    let mut listener = binding.listener;
    let capabilities = options.capabilities();
    let companion = Arc::new(Companion::new(capabilities));
    jcode_base::logging::info(&format!(
        "companion: listening on {}",
        options.socket.display()
    ));
    eprintln!("jcode companion listening on {}", options.socket.display());

    #[cfg(target_os = "linux")]
    if options.voice {
        crate::voice::spawn(crate::voice::VoiceIndicators {
            notifications: options.voice_notifications,
            waveform: options.voice_waveform,
            jarvis_fn_key: options.jarvis_fn_key,
            jarvis_key: crate::voice::jarvis_key_code(&options.jarvis_key),
            jarvis_fn_launch: options.jarvis_fn_launch,
        });
    }
    if options.browser_updates {
        tokio::spawn(browser_bridge_updates());
    }
    let maintenance = async {
        let mut tick = tokio::time::interval(Duration::from_secs(5));
        loop {
            tick.tick().await;
            companion.expire_power_lease(Instant::now());
            // Unlinking a Unix socket leaves accept() waiting forever. Only
            // exit on confirmed loss, not a transient error reading metadata.
            #[cfg(unix)]
            if socket_identity(&options.socket)
                .is_ok_and(|current| current != Some(binding.identity))
            {
                break;
            }
        }
    };

    let accept = {
        let companion = companion.clone();
        async move {
            loop {
                let (stream, _) = listener.accept().await?;
                let companion = companion.clone();
                tokio::spawn(async move {
                    if let Err(error) = serve(stream, &companion).await {
                        jcode_base::logging::warn(&format!("companion: connection: {error:#}"));
                    }
                });
            }
            #[allow(unreachable_code)]
            Ok::<(), anyhow::Error>(())
        }
    };

    let result = tokio::select! {
        result = accept => result,
        result = shutdown_signal() => result,
        _ = maintenance => Ok(()),
    };
    companion.release_power();
    // A signal or accept error can win the race with the next tick.
    #[cfg(unix)]
    if let Ok(_lock) = lock_socket_dir(&options.socket) {
        remove_if_same_socket(&options.socket, binding.identity)?;
    }
    result
}

#[cfg(unix)]
fn remove_if_same_socket(path: &Path, original: (u64, u64)) -> std::io::Result<()> {
    match socket_identity(path)? {
        Some(current) if current == original => std::fs::remove_file(path),
        _ => Ok(()),
    }
}

async fn bind(path: &Path) -> Result<Binding> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).with_context(|| {
            format!(
                "failed to create companion socket directory {}",
                parent.display()
            )
        })?;
    }
    #[cfg(unix)]
    let _lock = lock_socket_dir(path)?;
    #[cfg(unix)]
    if let Ok(original) = std::fs::symlink_metadata(path) {
        use std::os::unix::fs::{FileTypeExt, MetadataExt};
        anyhow::ensure!(
            original.file_type().is_socket(),
            "{} is not a socket",
            path.display()
        );
        // A successful connection proves liveness even when serving Status is slow.
        match tokio::time::timeout(
            Duration::from_millis(500),
            jcode_transport::Stream::connect(path),
        )
        .await
        {
            // The directory lock serializes stale cleanup so two starters cannot
            // both pass the inode check and unlink each other's replacement.
            Ok(Err(err)) if err.kind() == std::io::ErrorKind::ConnectionRefused => {
                remove_if_same_socket(path, (original.dev(), original.ino()))?;
            }
            Ok(Err(err)) if err.kind() == std::io::ErrorKind::NotFound => {}
            Ok(Err(err)) => return Err(err).context("failed to check companion socket"),
            _ => anyhow::bail!("jcode companion is already running ({})", path.display()),
        }
    }
    #[cfg(windows)]
    if jcode_transport::is_socket_path(path) {
        anyhow::bail!("jcode companion is already running ({})", path.display());
    }
    let listener = jcode_transport::Listener::bind(path)
        .with_context(|| format!("failed to bind {}", path.display()))?;
    Ok(Binding {
        listener,
        #[cfg(unix)]
        identity: socket_identity(path)?.context("companion socket disappeared at bind")?,
    })
}

async fn serve(stream: jcode_transport::Stream, companion: &Companion) -> Result<()> {
    let (read, mut write) = stream.into_split();
    let mut reader = BufReader::new(read);
    let mut line = String::new();
    loop {
        line.clear();
        let read = reader.read_line(&mut line).await?;
        if read == 0 {
            return Ok(());
        }
        if line.len() > MAX_REQUEST_BYTES {
            anyhow::bail!("request too large");
        }
        let response = match serde_json::from_str::<CompanionRequest>(line.trim()) {
            Ok(request) => companion.handle(request).await,
            Err(error) => CompanionResponse::error(format!("invalid request: {error}")),
        };
        let mut reply = serde_json::to_string(&response)?;
        reply.push('\n');
        write.write_all(reply.as_bytes()).await?;
    }
}

async fn shutdown_signal() -> Result<()> {
    #[cfg(unix)]
    {
        use tokio::signal::unix::{SignalKind, signal};
        let mut term = signal(SignalKind::terminate()).context("install SIGTERM handler")?;
        tokio::select! {
            received = term.recv() => received.context("SIGTERM signal stream closed")?,
            result = tokio::signal::ctrl_c() => result.context("wait for Ctrl-C")?,
        }
        Ok(())
    }
    #[cfg(not(unix))]
    {
        tokio::signal::ctrl_c().await.context("wait for Ctrl-C")
    }
}

/// Keep an installed browser bridge current. Previously the browser tool did
/// this inline before an action, adding a GitHub round trip to agent turns.
async fn browser_bridge_updates() {
    let mut tick = tokio::time::interval(BRIDGE_UPDATE_INTERVAL);
    loop {
        tick.tick().await;
        let Some(kind) = jcode_base::browser::saved_browser_preference() else {
            continue;
        };
        match jcode_base::browser::update_bridge_if_newer(kind, false).await {
            Ok(update) => {
                if let Some(note) = update.describe() {
                    jcode_base::logging::info(&format!("companion: {note}"));
                }
            }
            Err(error) => jcode_base::logging::warn(&format!(
                "companion: browser bridge update check failed: {error:#}"
            )),
        }
    }
}

#[cfg(test)]
mod tests;
