// Purpose: Discover named sockets, authenticate the peer executable and request a completed Desktop reload.
// Invariants: Reject ambiguous or foreign instances and distinguish legacy queue acknowledgement from completed reload.
// Outbound module/file tree:
// crates/jcode-app-core/src/tool/desktop_selfdev/host.rs
// ├── crates/jcode-env/src/overlay.rs
// ├── crates/jcode-env/src/unicode.rs
// ├── crates/jcode-sys/src/macos.rs
// ├── crates/jcode-sys/src/unix.rs
// ├── external: Jcode [runtime]
// ├── external: anyhow [runtime]
// └── external: tokio [runtime]
// Inbound consuming file tree:
// crates/jcode-app-core/src/tool/desktop_selfdev/host.rs
// ├── crates/jcode-app-core/src/tool/desktop_selfdev.rs
// └── crates/jcode-app-core/src/tool/desktop_selfdev_tests.rs
use anyhow::{Context, Result, bail};
use std::path::{Path, PathBuf};
use std::time::Duration;
use tokio::io::AsyncReadExt;

pub(super) fn reject_symlink_components(path: &Path) -> Result<()> {
    let mut current = PathBuf::new();
    for component in path.components() {
        current.push(component);
        match std::fs::symlink_metadata(&current) {
            Ok(meta) if meta.file_type().is_symlink() => {
                bail!("Refusing symlink path: {}", current.display())
            }
            Ok(_) => (),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => (),
            Err(e) => return Err(e.into()),
        }
    }
    Ok(())
}

/// Desktop hosts reachable through a fixed per-user socket name.
pub(super) const INSTANCES: &[&str] = &["main", "no-sidebar", "single-panel"];

pub(super) fn instance_socket_name(name: &str) -> &'static str {
    match name {
        "no-sidebar" => "jcode-desktop-no-sidebar.sock",
        "single-panel" => "jcode-desktop-single-panel.sock",
        _ => "jcode-desktop.sock",
    }
}

pub(super) fn select_instance(name: Option<&str>) -> Result<Option<PathBuf>> {
    let names: Vec<&'static str> = match name {
        None => INSTANCES.to_vec(),
        Some(name) => match INSTANCES.iter().find(|known| **known == name) {
            Some(known) => vec![*known],
            None => bail!("instance must be one of: {}", INSTANCES.join(", ")),
        },
    };
    let runtime = jcode_env::var_os("XDG_RUNTIME_DIR");
    let mut paths = Vec::new();
    for name in names {
        let filename = instance_socket_name(name);
        let path = if let Some(runtime) = &runtime {
            PathBuf::from(runtime).join(filename)
        } else {
            let user = jcode_env::var("USER").unwrap_or_else(|_| "user".into());
            if user.is_empty() || user.contains('/') || user.contains('\\') {
                bail!("Unsafe USER value for Desktop instance discovery");
            }
            std::env::temp_dir().join(format!("{user}-{filename}"))
        };
        // macOS commonly aliases /tmp and /var. Resolve the directory, never the socket.
        let parent = path.parent().context("Desktop socket has no parent")?;
        let parent = match parent.canonicalize() {
            Ok(parent) => parent,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
            Err(e) => return Err(e.into()),
        };
        let path = parent.join(path.file_name().context("Desktop socket has no filename")?);
        match std::fs::symlink_metadata(&path) {
            Ok(_) => paths.push((name, path)),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => (),
            Err(e) => return Err(e.into()),
        }
    }
    choose_instance(paths)
}

pub(super) fn choose_instance(mut paths: Vec<(&str, PathBuf)>) -> Result<Option<PathBuf>> {
    if paths.len() > 1 {
        let found = paths.iter().map(|(name, _)| *name).collect::<Vec<_>>();
        bail!(
            "Multiple Desktop instances exist ({}). Specify instance. No reload was sent.",
            found.join(", ")
        );
    }
    Ok(paths.pop().map(|(_, path)| path))
}

pub(super) struct Host {
    pub(super) path: PathBuf,
    pub(super) pid: u32,
    pub(super) profile: String,
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    pub(super) stream: tokio::net::UnixStream,
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
pub(super) async fn connect_host(root: &Path, path: &Path) -> Result<Host> {
    use std::os::unix::fs::{FileTypeExt, MetadataExt};
    reject_symlink_components(path)?;
    let meta = std::fs::symlink_metadata(path)?;
    let uid = jcode_sys::geteuid();
    if !meta.file_type().is_socket() || meta.uid() != uid || meta.mode() & 0o077 != 0 {
        bail!(
            "Refusing unsafe Desktop instance socket: {}",
            path.display()
        );
    }
    let stream = tokio::time::timeout(
        Duration::from_secs(3),
        tokio::net::UnixStream::connect(path),
    )
    .await??;
    let peer = stream.peer_cred()?;
    if peer.uid() != uid {
        bail!("Desktop socket peer belongs to another user");
    }
    let (pid, exe) = peer_process(&stream)?;
    let profile = host_profile(root, &exe)?;
    Ok(Host {
        path: path.into(),
        pid,
        profile,
        stream,
    })
}

#[cfg(target_os = "linux")]
fn peer_process(stream: &tokio::net::UnixStream) -> Result<(u32, PathBuf)> {
    use std::os::unix::ffi::{OsStrExt, OsStringExt};
    let pid = stream
        .peer_cred()?
        .pid()
        .filter(|pid| *pid > 0)
        .context("Desktop socket has no peer PID")? as u32;
    let exe = std::fs::read_link(format!("/proc/{pid}/exe"))?;
    // Cargo atomically replaces the host executable during a paired UI build.
    // The authenticated running host still belongs to that checkout afterward.
    let bytes = exe.as_os_str().as_bytes();
    let bytes = bytes.strip_suffix(b" (deleted)").unwrap_or(bytes);
    Ok((
        pid,
        PathBuf::from(std::ffi::OsString::from_vec(bytes.to_vec())),
    ))
}

#[cfg(target_os = "macos")]
fn peer_process(stream: &tokio::net::UnixStream) -> Result<(u32, PathBuf)> {
    let pid = jcode_sys::peer_pid(stream).context("Cannot authenticate Desktop peer PID")?;
    anyhow::ensure!(pid > 0, "Invalid Desktop peer PID");
    let path = jcode_sys::proc_pidpath(pid)?;
    Ok((pid as u32, path))
}

pub(super) fn host_profile(root: &Path, exe: &Path) -> Result<String> {
    // Reject installed binaries, other checkouts and ambiguous custom target directories.
    let relative = exe
        .strip_prefix(root.join("target"))
        .context("Desktop instance is not a build from this checkout's target directory")?;
    let parts = relative.components().collect::<Vec<_>>();
    if parts.len() != 2 || parts[1].as_os_str() != "jcode-desktop" {
        bail!(
            "Cannot safely determine the Desktop instance build profile: {}",
            exe.display()
        );
    }
    let profile = parts[0]
        .as_os_str()
        .to_str()
        .context("Non-UTF8 build profile")?;
    if profile.is_empty()
        || !profile
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
    {
        bail!("Invalid Desktop build profile");
    }
    Ok(profile.into())
}

#[cfg(not(any(target_os = "linux", target_os = "macos")))]
pub(super) async fn connect_host(_root: &Path, _path: &Path) -> Result<Host> {
    bail!(
        "Safe Desktop instance verification currently requires Linux or macOS peer process credentials"
    )
}

impl Host {
    /// Request a rebuild-and-reload and wait for completion via the `C` protocol.
    /// Returns `Ok(true)` when the host confirmed completion, `Ok(false)` when
    /// falling back to legacy fire-and-forget `R` on an older host, or `Err` if
    /// the rebuild/reload failed or timed out.
    pub(super) async fn reload(&mut self, root: &Path, timeout_secs: u64) -> Result<bool> {
        #[cfg(any(target_os = "linux", target_os = "macos"))]
        {
            use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
            let line = tokio::time::timeout(Duration::from_secs(timeout_secs), async {
                self.stream.write_all(b"C").await?;
                let mut reader = BufReader::new(&mut self.stream);
                let mut line = String::new();
                reader.read_line(&mut line).await?;
                Ok::<_, anyhow::Error>(line)
            })
            .await
            .context("Desktop reload completion timed out.")??;

            if line.is_empty() {
                // Older host closed the connection without replying to unknown 'C'.
                // Fall back to legacy 'R' on a fresh verified connection.
                let mut legacy = connect_host(root, &self.path).await?;
                tokio::time::timeout(Duration::from_secs(3), async {
                    legacy.stream.write_all(b"R").await?;
                    let mut response = [0; 3];
                    legacy.stream.read_exact(&mut response).await?;
                    if &response != b"ok\n" {
                        bail!("Invalid Desktop reload acknowledgement");
                    }
                    Ok::<_, anyhow::Error>(())
                })
                .await
                .context("Desktop reload acknowledgement timed out. Request may have been queued, do not blindly retry.")??;
                return Ok(false);
            }

            let trimmed = line.trim_end_matches(['\r', '\n']);
            if trimmed == "ok" {
                return Ok(true);
            }
            if let Some(err) = trimmed.strip_prefix("err:") {
                bail!("Desktop reload failed: {err}");
            }
            bail!("Invalid Desktop reload completion response: {trimmed}");
        }
        #[cfg(not(any(target_os = "linux", target_os = "macos")))]
        {
            bail!(
                "Desktop reload for {} with timeout {timeout_secs}s requires Linux or macOS instance verification",
                root.display()
            );
        }
    }
}
