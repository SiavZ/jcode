// Purpose: Run configured dictation, resolve the focused target and deliver text or voice activity to its client.
// Invariants: Bound recorder execution and validate the session destination and delivery result.
// Outbound module/file tree:
// crates/jcode-voice/src/dictation.rs
// ├── crates/jcode-base/src/client_focus.rs
// ├── crates/jcode-base/src/config.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/platform.rs
// ├── crates/jcode-base/src/protocol.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-base/src/transport/mod.rs
// ├── crates/jcode-env/src/lib.rs
// ├── crates/jcode-voice/src/dictation/clients.rs
// ├── crates/jcode-voice/src/dictation/window.rs
// ├── crates/jcode-voice/src/dictation_tests.rs
// ├── external: Jcode-client [runtime]
// ├── external: anyhow [runtime]
// ├── external: dictation-command [runtime]
// ├── external: libc [runtime]
// ├── external: serde_json [runtime]
// ├── external: tempfile [test]
// └── external: tokio [runtime]
// Inbound consuming file tree:
// crates/jcode-voice/src/dictation.rs
// ├── crates/jcode-companion/src/voice.rs
// ├── crates/jcode-companion/src/voice/capture.rs
// ├── crates/jcode-voice/src/dictation_tests.rs
// └── crates/jcode-voice/src/lib.rs
use anyhow::{Context, Result};
use std::process::Stdio;
use tokio::time::{Duration, timeout};

mod clients;
#[cfg(test)]
use clients::{
    ClientCandidate, extract_session_short_name_from_window_title, normalize_session_short_name,
    parse_ppid, read_resumed_session_id, select_candidate,
};
use clients::{process_exe_name, resolve_session_for_window};
#[derive(Debug, Clone)]
pub struct DictationRun {
    pub text: String,
    pub mode: jcode_base::protocol::TranscriptMode,
}

pub async fn run_configured() -> Result<DictationRun> {
    let cfg = jcode_base::config::config().dictation.clone();
    let command = cfg.command.trim();
    if command.is_empty() {
        anyhow::bail!(
            "Dictation is not configured. Set `[dictation].command` in `~/.jcode/config.toml`."
        );
    }

    let text = run_command(command, cfg.timeout_secs).await?;
    Ok(DictationRun {
        text,
        mode: cfg.mode,
    })
}

// Keep the shell unreaped until its pipes close so its PID still identifies
// the recorder group even when a wrapper exits before its children.
struct Recorder(tokio::process::Child);

impl Recorder {
    fn stop(&mut self) {
        if let Some(pid) = self.0.id() {
            #[cfg(unix)]
            let signal = libc::SIGKILL;
            #[cfg(windows)]
            let signal = 0;
            if let Err(group_error) =
                jcode_base::platform::signal_detached_process_group(pid, signal)
                && let Err(error) = self.0.start_kill()
            {
                jcode_base::logging::warn(&format!(
                    "Cannot stop dictation group {pid}: {group_error}; child: {error}"
                ));
            }
        }
    }

    async fn output(&mut self) -> std::io::Result<std::process::Output> {
        use tokio::io::AsyncReadExt;
        let mut stdout = Vec::new();
        let mut stderr = Vec::new();
        let (Some(out), Some(err)) = (&mut self.0.stdout, &mut self.0.stderr) else {
            return Err(std::io::Error::other("missing dictation pipes"));
        };
        tokio::try_join!(out.read_to_end(&mut stdout), err.read_to_end(&mut stderr))?;
        Ok(std::process::Output {
            status: self.0.wait().await?,
            stdout,
            stderr,
        })
    }
}

impl Drop for Recorder {
    fn drop(&mut self) {
        self.stop();
    }
}

pub async fn run_command(command: &str, timeout_secs: u64) -> Result<String> {
    let mut cmd = shell_command(command);
    #[cfg(unix)]
    cmd.process_group(0);
    let mut child = Recorder(
        cmd.stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true)
            .spawn()
            .with_context(|| format!("failed to start `{command}`"))?,
    );

    let output = if timeout_secs == 0 {
        child.output().await
    } else {
        match timeout(Duration::from_secs(timeout_secs), child.output()).await {
            Ok(output) => output,
            Err(_) => {
                child.stop();
                child
                    .0
                    .wait()
                    .await
                    .context("failed to reap dictation command")?;
                anyhow::bail!("dictation command timed out after {timeout_secs}s");
            }
        }
    }
    .context("failed to wait for dictation command")?;

    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
        if stderr.is_empty() {
            anyhow::bail!("dictation command exited with {}", output.status);
        }
        anyhow::bail!(stderr);
    }

    let transcript = String::from_utf8_lossy(&output.stdout)
        .trim_end_matches(['\r', '\n'])
        .trim()
        .to_string();
    if transcript.is_empty() {
        anyhow::bail!("dictation command returned an empty transcript");
    }

    Ok(transcript)
}

pub fn type_text(text: &str) -> Result<()> {
    let status = jcode_env::command("wtype")
        .arg("--")
        .arg(text)
        .status()
        .context("failed to launch `wtype`")?;
    if !status.success() {
        anyhow::bail!("`wtype` exited with {}", status);
    }
    Ok(())
}

pub fn focused_jcode_session() -> Result<Option<String>> {
    let Some(window) = focused_window_niri()? else {
        return Ok(None);
    };
    Ok(resolve_session_for_window(&window))
}

/// Focused Jcode CLI (TUI) window metadata resolved from Niri.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FocusedCliWindow {
    pub session_id: String,
    pub window_id: Option<u64>,
    pub focus_timestamp: Option<(u64, u32)>,
}

/// Session of the Jcode CLI (TUI) client in the focused window, if the focused
/// window is a terminal running one. Jcode Desktop windows never match: their
/// own chats handle voice in-app.
///
/// Polled several times a second by the companion, so the full `/proc` walk
/// is cached per focused window until the title, focus timestamp, or client
/// focus registry changes, or 10s pass.
pub fn focused_cli_session() -> Result<Option<String>> {
    Ok(focused_cli_window()?.map(|window| window.session_id))
}

/// Focused Jcode CLI window and its Niri focus token, used by `jcode companion`
/// to detect fast focus round-trips between polls.
pub fn focused_cli_window() -> Result<Option<FocusedCliWindow>> {
    let Some(window) = focused_window_niri()? else {
        return Ok(None);
    };
    let registry_stamp = match (|| -> Result<std::time::SystemTime> {
        let dir = jcode_base::storage::jcode_dir()?;
        Ok(std::fs::metadata(dir.join("client_sessions"))?.modified()?)
    })() {
        Ok(stamp) => Some(stamp),
        Err(error) => {
            // A missing registry is normal until a CLI first registers.
            jcode_base::logging::debug(&format!(
                "Cannot read client registry timestamp: {error:#}"
            ));
            None
        }
    };
    let last_focused_stamp = jcode_base::client_focus::last_focused_session_modified();
    let focus_timestamp = window.focus_timestamp.map(|ts| (ts.secs, ts.nanos));
    let title_key = cache_title_key(window.title.as_deref());
    // Several windows/tabs can share one terminal PID (e.g. kitty single-instance),
    // and rewriting an existing client_sessions/<pid> file does not change the
    // directory mtime. Include window id, focus timestamp, stable title, and
    // last_focused_client_session mtime so tab/session/focus changes invalidate
    // the cache immediately.
    let key = (
        window.id,
        window.pid,
        focus_timestamp,
        title_key,
        registry_stamp,
        last_focused_stamp,
    );
    type FocusCacheKey = (
        Option<u64>,
        u32,
        Option<(u64, u32)>,
        Option<String>,
        Option<std::time::SystemTime>,
        Option<std::time::SystemTime>,
    );
    type FocusCacheEntry = (FocusCacheKey, std::time::Instant, Option<String>);
    static CACHE: std::sync::Mutex<Option<FocusCacheEntry>> = std::sync::Mutex::new(None);
    let mut cache = CACHE.lock().unwrap_or_else(|e| e.into_inner());
    let session = if let Some((cached_key, at, session)) = cache.as_ref()
        && *cached_key == key
        && at.elapsed() < std::time::Duration::from_secs(10)
    {
        session.clone()
    } else {
        let session = if window_is_desktop(&window) {
            None
        } else {
            resolve_session_for_window(&window)
        };
        *cache = Some((key, std::time::Instant::now(), session.clone()));
        session
    };
    Ok(session.map(|session_id| FocusedCliWindow {
        session_id,
        window_id: window.id,
        focus_timestamp,
    }))
}

/// Strip live metric suffixes (` · last ~18s`) from a terminal title so periodic
/// age ticks do not churn the focus cache while tab/session switches still do.
fn cache_title_key(title: Option<&str>) -> Option<String> {
    let title = title?.trim();
    let base = title.split(" · ").next().unwrap_or(title).trim();
    (!base.is_empty()).then(|| base.to_string())
}

fn window_is_desktop(window: &NiriFocusedWindow) -> bool {
    window
        ._app_id
        .as_deref()
        .is_some_and(|app_id| app_id.contains("jcode-desktop"))
        || window.pid == std::process::id()
        || process_exe_name(window.pid).is_some_and(|name| name.starts_with("jcode-desktop"))
}

/// Deliver `text` to a live TUI session exactly like `jcode transcript`, over
/// the shared server's debug socket. Blocking, bounded by `timeout`.
#[cfg(unix)]
pub fn send_transcript_blocking(
    text: &str,
    mode: jcode_base::protocol::TranscriptMode,
    session_id: Option<String>,
    timeout: std::time::Duration,
) -> Result<()> {
    use std::io::{BufRead, BufReader, Write};
    let path = debug_socket_path(session_id.as_deref());
    let mut stream = std::os::unix::net::UnixStream::connect(&path)
        .with_context(|| format!("failed to connect to {}", path.display()))?;
    stream.set_read_timeout(Some(timeout))?;
    stream.set_write_timeout(Some(timeout))?;
    let request = jcode_base::protocol::Request::Transcript {
        id: 1,
        text: text.to_string(),
        mode,
        session_id,
    };
    stream.write_all((serde_json::to_string(&request)? + "\n").as_bytes())?;
    let mut reader = BufReader::new(stream);
    let deadline = std::time::Instant::now() + timeout;
    let mut line = String::new();
    while std::time::Instant::now() < deadline {
        line.clear();
        if reader.read_line(&mut line)? == 0 {
            anyhow::bail!("jcode server closed the connection");
        }
        match serde_json::from_str::<jcode_base::protocol::ServerEvent>(line.trim()) {
            Ok(jcode_base::protocol::ServerEvent::Done { id: 1 }) => return Ok(()),
            Ok(jcode_base::protocol::ServerEvent::Error { id: 1, message, .. }) => {
                anyhow::bail!(message)
            }
            _ => {}
        }
    }
    anyhow::bail!("timed out waiting for the jcode server")
}

/// Report live push-to-talk state to a session's TUI (waveform, live text).
#[cfg(unix)]
pub fn send_voice_activity_blocking(
    session_id: &str,
    activity: jcode_base::protocol::VoiceActivity,
    timeout: std::time::Duration,
) -> Result<()> {
    use std::io::{BufRead, BufReader, Write};
    let path = debug_socket_path(Some(session_id));
    let mut stream = std::os::unix::net::UnixStream::connect(&path)
        .with_context(|| format!("failed to connect to {}", path.display()))?;
    stream.set_read_timeout(Some(timeout))?;
    stream.set_write_timeout(Some(timeout))?;
    let request = jcode_base::protocol::Request::VoiceActivity {
        id: 1,
        session_id: session_id.to_string(),
        activity,
    };
    stream.write_all((serde_json::to_string(&request)? + "\n").as_bytes())?;
    let mut line = String::new();
    BufReader::new(stream).read_line(&mut line)?;
    Ok(())
}

/// Prefer the targeted client’s registered daemon over the caller’s default.
pub fn debug_socket_path(session_id: Option<&str>) -> std::path::PathBuf {
    let main = session_id
        .and_then(jcode_base::client_focus::socket_for_session)
        .or_else(|| jcode_env::var_os("JCODE_SOCKET").map(std::path::PathBuf::from))
        .unwrap_or_else(|| jcode_base::storage::runtime_dir().join("jcode.sock"));
    jcode_base::transport::debug_socket_path(&main)
}

mod window;
#[cfg(all(test, unix))]
use window::focused_window_niri_socket_at;
use window::{NiriFocusedWindow, focused_window_niri};

#[cfg(all(test, unix))]
mod socket_tests {
    use super::focused_window_niri_socket_at;

    fn query(reply: &'static str) -> anyhow::Result<Option<super::NiriFocusedWindow>> {
        use std::io::{BufRead, BufReader, Write};
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("niri.sock");
        let listener = std::os::unix::net::UnixListener::bind(&path).unwrap();
        let server = std::thread::spawn(move || {
            let (mut socket, _) = listener.accept().unwrap();
            let mut request = String::new();
            BufReader::new(socket.try_clone().unwrap())
                .read_line(&mut request)
                .unwrap();
            assert_eq!(request, "\"FocusedWindow\"\n");
            socket.write_all(reply.as_bytes()).unwrap();
        });
        let result = focused_window_niri_socket_at(path.as_os_str());
        server.join().unwrap();
        result
    }

    #[test]
    fn socket_no_focus_is_success_not_fallback() {
        assert!(
            query("{\"Ok\":{\"FocusedWindow\":null}}\n")
                .unwrap()
                .is_none()
        );
    }

    #[test]
    fn malformed_reply_preserves_error_context() {
        let error = query("not json\n").unwrap_err();
        assert!(error.to_string().contains("parse niri focused window"));
    }

    #[test]
    fn missing_socket_preserves_error_context() {
        let dir = tempfile::tempdir().unwrap();
        let error =
            focused_window_niri_socket_at(dir.path().join("missing").as_os_str()).unwrap_err();
        assert!(error.to_string().contains("connect niri socket"));
    }
}

fn shell_command(command: &str) -> tokio::process::Command {
    #[cfg(windows)]
    {
        let mut cmd = jcode_env::tokio_command("cmd");
        cmd.arg("/C").arg(command);
        cmd
    }

    #[cfg(not(windows))]
    {
        let mut cmd = jcode_env::tokio_command("sh");
        cmd.arg("-lc").arg(command);
        cmd
    }
}

#[cfg(test)]
#[path = "dictation_tests.rs"]
mod dictation_tests;
