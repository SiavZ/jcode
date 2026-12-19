// Purpose: Own the Chrome child, multiplex DevTools replies and manage attached page targets.
// Invariants: Keep communication on private pipes, correlate replies by command ID and release pending callers on disconnect.
// Outbound module/file tree:
// crates/jcode-base/src/provider/chatgpt_web_instance/process.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/provider/chatgpt_web_instance/chrome.rs
// ├── crates/jcode-env/src/lib.rs
// ├── crates/jcode-sys/src/lib.rs
// ├── external: Chrome [runtime]
// ├── external: anyhow [runtime]
// ├── external: serde_json [runtime]
// ├── external: std [runtime]
// └── external: tokio [runtime]
// Inbound consuming file tree:
// crates/jcode-base/src/provider/chatgpt_web_instance/process.rs
// ├── crates/jcode-base/src/provider/chatgpt_web.rs
// ├── crates/jcode-base/src/provider/chatgpt_web_instance.rs
// └── crates/jcode-base/src/provider/chatgpt_web_instance/session.rs
use super::*;

const COMMAND_TIMEOUT: Duration = Duration::from_secs(60);
type Pending = Arc<std::sync::Mutex<HashMap<u64, oneshot::Sender<Result<Value>>>>>;

/// DevTools protocol client over Chrome's `--remote-debugging-pipe` (fd 3 in,
/// fd 4 out, NUL-delimited JSON). No port is opened, so other local programs
/// cannot reach the signed-in session, and Chrome exits when jcode exits.
pub struct Cdp {
    outgoing: tokio::sync::mpsc::UnboundedSender<Vec<u8>>,
    pending: Pending,
    next_id: AtomicU64,
    closed: Arc<AtomicBool>,
}

impl Cdp {
    pub(super) fn spawn_io<W, R>(mut writer: W, reader: R) -> Self
    where
        W: tokio::io::AsyncWrite + Unpin + Send + 'static,
        R: tokio::io::AsyncRead + Unpin + Send + 'static,
    {
        use tokio::io::{AsyncBufReadExt, AsyncWriteExt};
        let (outgoing, mut outgoing_rx) = tokio::sync::mpsc::unbounded_channel::<Vec<u8>>();
        let pending: Pending = Default::default();
        let closed = Arc::new(AtomicBool::new(false));
        tokio::spawn(async move {
            while let Some(mut frame) = outgoing_rx.recv().await {
                frame.push(0);
                if writer.write_all(&frame).await.is_err() || writer.flush().await.is_err() {
                    break;
                }
            }
        });
        let reader_pending = Arc::clone(&pending);
        let reader_closed = Arc::clone(&closed);
        tokio::spawn(async move {
            let mut reader = tokio::io::BufReader::new(reader);
            let mut frame = Vec::new();
            loop {
                frame.clear();
                match reader.read_until(0, &mut frame).await {
                    Ok(0) | Err(_) => break,
                    Ok(_) => {}
                }
                if frame.last() == Some(&0) {
                    frame.pop();
                }
                let Ok(value) = serde_json::from_slice::<Value>(&frame) else {
                    continue;
                };
                let Some(id) = value.get("id").and_then(Value::as_u64) else {
                    continue;
                };
                let reply = reader_pending
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .remove(&id);
                if let Some(reply) = reply {
                    let result = match value.get("error") {
                        Some(error) => Err(anyhow::anyhow!("DevTools error: {error}")),
                        None => Ok(value.get("result").cloned().unwrap_or(Value::Null)),
                    };
                    let _ = reply.send(result);
                }
            }
            reader_closed.store(true, Ordering::SeqCst);
            for (_, reply) in reader_pending
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .drain()
            {
                let _ = reply.send(Err(anyhow::anyhow!(
                    "jcode's private ChatGPT browser closed its DevTools connection"
                )));
            }
        });
        Self {
            outgoing,
            pending,
            next_id: AtomicU64::new(1),
            closed,
        }
    }

    pub fn is_closed(&self) -> bool {
        self.closed.load(Ordering::SeqCst)
    }

    pub async fn send(&self, method: &str, params: Value, session: Option<&str>) -> Result<Value> {
        self.send_with_timeout(method, params, session, COMMAND_TIMEOUT)
            .await
    }

    async fn send_with_timeout(
        &self,
        method: &str,
        params: Value,
        session: Option<&str>,
        timeout: Duration,
    ) -> Result<Value> {
        anyhow::ensure!(
            !self.is_closed(),
            "jcode's private ChatGPT browser is not running"
        );
        let id = self.next_id.fetch_add(1, Ordering::SeqCst);
        let (reply, response) = oneshot::channel();
        self.pending
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(id, reply);
        let mut message = json!({"id": id, "method": method, "params": params});
        if let Some(session) = session {
            message["sessionId"] = json!(session);
        }
        if self
            .outgoing
            .send(message.to_string().into_bytes())
            .is_err()
        {
            self.pending
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .remove(&id);
            anyhow::bail!("jcode's private ChatGPT browser is not running");
        }
        match tokio::time::timeout(timeout, response).await {
            Ok(Ok(result)) => result.with_context(|| format!("DevTools {method} failed")),
            Ok(Err(_)) => anyhow::bail!("DevTools {method} lost its reply"),
            Err(_) => {
                self.pending
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .remove(&id);
                anyhow::bail!("DevTools {method} timed out")
            }
        }
    }
}

/// A running private Chrome process with its DevTools connection.
pub struct Instance {
    child: tokio::process::Child,
    pub cdp: Cdp,
    pub headless: bool,
    _lock: ProfileLock,
}

impl Instance {
    #[cfg(unix)]
    pub(super) async fn launch(chrome: &Path, profile: &Path, headless: bool) -> Result<Self> {
        use std::os::unix::io::{AsRawFd, OwnedFd};
        let lock = ProfileLock::acquire(profile).await?;
        std::fs::create_dir_all(profile)
            .with_context(|| format!("Failed to create {}", profile.display()))?;
        {
            use std::os::unix::fs::PermissionsExt;
            let owner_only = std::fs::Permissions::from_mode(0o700);
            let _ = std::fs::set_permissions(profile, owner_only.clone());
            if let Some(parent) = profile.parent() {
                let _ = std::fs::set_permissions(parent, owner_only);
            }
        }
        // Chrome reads commands on fd 3 and writes replies on fd 4.
        // std::io::pipe is close-on-exec on every Unix; macOS has no pipe2.
        let pipe = || -> Result<(OwnedFd, OwnedFd)> {
            let (reader, writer) = std::io::pipe().context("Failed to create a DevTools pipe")?;
            Ok((reader.into(), writer.into()))
        };
        let (to_chrome_read, to_chrome_write) = pipe()?;
        let (from_chrome_read, from_chrome_write) = pipe()?;
        let child_in = to_chrome_read.as_raw_fd();
        let child_out = from_chrome_write.as_raw_fd();
        let user_agent = if headless {
            // Prints and exits without opening a browser.
            let version = jcode_env::tokio_command(chrome)
                .arg("--version")
                .kill_on_drop(true)
                .output();
            let user_agent = tokio::time::timeout(Duration::from_secs(10), version)
                .await
                .ok()
                .and_then(Result::ok)
                .and_then(|output| desktop_user_agent(&String::from_utf8_lossy(&output.stdout)));
            if user_agent.is_none() {
                crate::logging::warn(&format!(
                    "Could not read the version of {}; ChatGPT may block the headless browser",
                    chrome.display()
                ));
            }
            user_agent
        } else {
            None
        };
        let mut command = jcode_env::tokio_command(chrome);
        command
            .args(chrome_args(profile, headless, user_agent.as_deref()))
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .kill_on_drop(true);
        // SAFETY: only async-signal-safe dup2 calls run between fork and exec.
        unsafe {
            command.pre_exec(move || {
                jcode_sys::dup2_raw(child_in, 3)?;
                jcode_sys::dup2_raw(child_out, 4)
            });
        }
        let child = command
            .spawn()
            .with_context(|| format!("Failed to start {}", chrome.display()))?;
        drop(to_chrome_read);
        drop(from_chrome_write);
        let writer = tokio::net::unix::pipe::Sender::from_owned_fd(to_chrome_write)
            .context("Failed to attach the DevTools command pipe")?;
        let reader = tokio::net::unix::pipe::Receiver::from_owned_fd(from_chrome_read)
            .context("Failed to attach the DevTools reply pipe")?;
        let mut instance = Self {
            child,
            cdp: Cdp::spawn_io(writer, reader),
            headless,
            _lock: lock,
        };
        match instance
            .cdp
            .send_with_timeout(
                "Browser.getVersion",
                json!({}),
                None,
                Duration::from_secs(30),
            )
            .await
        {
            Ok(_) => Ok(instance),
            Err(error) => {
                let status = instance.child.try_wait().ok().flatten();
                let _ = instance.child.kill().await;
                Err(error.context(match status {
                    Some(status) => {
                        format!("{} exited during startup ({status})", chrome.display())
                    }
                    None => format!("{} did not answer on its DevTools pipe", chrome.display()),
                }))
            }
        }
    }

    #[cfg(not(unix))]
    pub(super) async fn launch(_chrome: &Path, _profile: &Path, _headless: bool) -> Result<Self> {
        anyhow::bail!(
            "ChatGPT web models currently need Linux, macOS or WSL2. Native Windows is not supported yet"
        )
    }

    pub(super) async fn shutdown(mut self) {
        let _ = tokio::time::timeout(
            Duration::from_secs(5),
            self.cdp.send("Browser.close", json!({}), None),
        )
        .await;
        if tokio::time::timeout(Duration::from_secs(5), self.child.wait())
            .await
            .is_err()
        {
            let _ = self.child.kill().await;
        }
    }

    pub async fn open_page(&self, url: &str) -> Result<Page> {
        let target = self
            .cdp
            .send("Target.createTarget", json!({"url": url}), None)
            .await?;
        let target_id = target
            .get("targetId")
            .and_then(Value::as_str)
            .context("Private browser did not return a target id")?
            .to_string();
        let attached = self
            .cdp
            .send(
                "Target.attachToTarget",
                json!({"targetId": target_id, "flatten": true}),
                None,
            )
            .await;
        let Some(session_id) = attached
            .as_ref()
            .ok()
            .and_then(|value| value.get("sessionId"))
            .and_then(Value::as_str)
            .map(str::to_string)
        else {
            let _ = self
                .cdp
                .send("Target.closeTarget", json!({"targetId": target_id}), None)
                .await;
            attached?;
            anyhow::bail!("Private browser did not return a page session");
        };
        let page = Page {
            target_id,
            session_id,
        };
        // Headless pages never lose focus to the user. Make it explicit so
        // focus-dependent UI such as menus behaves like a foreground tab.
        let _ = self
            .cdp
            .send("Page.bringToFront", json!({}), Some(&page.session_id))
            .await;
        let _ = self
            .cdp
            .send(
                "Emulation.setFocusEmulationEnabled",
                json!({"enabled": true}),
                Some(&page.session_id),
            )
            .await;
        Ok(page)
    }

    pub async fn close_page(&self, page: &Page) -> Result<()> {
        self.cdp
            .send(
                "Target.closeTarget",
                json!({"targetId": page.target_id}),
                None,
            )
            .await
            .map(|_| ())
    }

    /// Evaluates an expression in the page main world. DevTools evaluation is
    /// not subject to the page CSP. Thrown errors and rejected promises
    /// surface with the page's message.
    pub async fn evaluate(&self, page: &Page, expression: &str) -> Result<Value> {
        let response = self
            .cdp
            .send(
                "Runtime.evaluate",
                json!({"expression": expression, "awaitPromise": true, "returnByValue": true, "userGesture": true}),
                Some(&page.session_id),
            )
            .await?;
        if let Some(details) = response.get("exceptionDetails") {
            let message = details
                .pointer("/exception/description")
                .and_then(Value::as_str)
                .or_else(|| details.get("text").and_then(Value::as_str))
                .unwrap_or("unknown page error");
            anyhow::bail!(
                "Evaluate error: {}",
                message.lines().next().unwrap_or(message)
            );
        }
        Ok(response
            .pointer("/result/value")
            .cloned()
            .unwrap_or(Value::Null))
    }
}

/// An owned page in the private instance.
pub struct Page {
    pub target_id: String,
    pub session_id: String,
}
