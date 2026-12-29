// Purpose: Write lines to the CLI's stdin and end a write the CLI does not read.
// Invariants: A line cut short is the last one this CLI gets. It is shut down, and an attached turn learns why.
// Outbound module/file tree:
// crates/jcode-provider-claude-code-runtime/src/process/input.rs
// ├── crates/jcode-base/src/lib.rs
// ├── crates/jcode-provider-claude-code-runtime/src/process.rs
// ├── external: anyhow [runtime]
// ├── external: serde_json [runtime]
// ├── external: std [runtime]
// └── external: tokio [runtime]
// Inbound consuming file tree:
// crates/jcode-provider-claude-code-runtime/src/process/input.rs
// └── crates/jcode-provider-claude-code-runtime/src/process.rs
use super::*;

/// How long the CLI may take to read a line. One that stopped reading blocks
/// the write as soon as the pipe is full.
pub(crate) const WRITE_LIMIT: Duration = Duration::from_secs(60);
/// Why such a CLI was shut down.
pub(crate) const UNREAD: &str = "it stopped reading its input";
/// How often a write that waits looks for a Stop.
const STOP_POLL: Duration = Duration::from_millis(250);

impl ChildHandle {
    /// EOF can come from a live process. Never rearm a queued command on
    /// read failure, a synthetic exit, or a child that could still read it.
    pub(super) async fn confirm_drain(&self, mut clean: bool) {
        if clean && let Some(child) = self.child.lock().await.as_mut() {
            clean = matches!(
                tokio::time::timeout(Duration::from_millis(250), child.wait()).await,
                Ok(Ok(_))
            );
        }
        self.drained
            .store(clean, std::sync::atomic::Ordering::Release);
    }

    /// Write one JSON line to the child's stdin. A write the CLI does not read
    /// ends at its limit, or at a Stop after the grace an interrupt gets, and
    /// the CLI with it: the next line would join the half one in the pipe.
    pub async fn send(&self, value: &Value) -> Result<()> {
        self.send_within(value, WRITE_LIMIT).await
    }

    pub(super) async fn send_within(&self, value: &Value, limit: Duration) -> Result<()> {
        tokio::select! {
            biased;
            written = self.write(value) => return written,
            () = tokio::time::sleep(limit) => {}
            () = self.stopped() => {}
        }
        jcode_base::logging::warn(&format!("Claude Code: {UNREAD}; restarting the CLI"));
        // Its stdout can close first, and that exit is to say why too.
        lock(&self.stderr_tail).push_str(UNREAD);
        self.shutdown().await;
        // What it started can hold its stdout open.
        if let Some(turn) = lock(&self.turn_tx).as_ref()
            && turn.send(ChildEvent::Exited(self.stderr_tail())).is_err()
        {
            jcode_base::logging::debug("Claude Code turn already ended");
        }
        Err(anyhow!("Claude Code: {UNREAD}"))
    }

    /// Without a limit: a caller that gives up must shut the child down.
    pub(crate) async fn write(&self, value: &Value) -> Result<()> {
        let mut guard = self.stdin.lock().await;
        let stdin = guard.as_mut().context("Claude Code stdin is closed")?;
        let mut line = serde_json::to_string(value)?;
        line.push('\n');
        stdin
            .write_all(line.as_bytes())
            .await
            .context("write to Claude Code stdin")?;
        stdin.flush().await.context("flush Claude Code stdin")?;
        Ok(())
    }

    /// The user stopped the turn, and the CLI had its grace. The turn's sender
    /// is held only to look: held longer, it would keep the stream open.
    async fn stopped(&self) {
        let closed = || {
            let out = lock(&self.turn_out).clone();
            out.and_then(|out| out.upgrade())
                .is_some_and(|out| out.is_closed())
        };
        loop {
            tokio::time::sleep(STOP_POLL).await;
            if closed() {
                tokio::time::sleep(INTERRUPT_GRACE).await;
                if closed() {
                    return;
                }
            }
        }
    }
}
