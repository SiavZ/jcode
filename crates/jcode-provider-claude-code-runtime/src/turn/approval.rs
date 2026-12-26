// Purpose: Decide who approves the native calls of a turn, also when a client starts to answer while it runs.
// Invariants: Once a client is there, no call runs before its access is known, and a child that cannot be made to ask is stopped.
use crate::lifecycle::serves_permission_mode;
use crate::process::ChildHandle;
use anyhow::Result;
use jcode_message_types::StreamEvent;
use jcode_provider_core::{ToolApprovalBinding, ToolApprover};
use serde_json::json;
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex as StdMutex, MutexGuard};
use std::time::Duration;
use tokio::sync::{mpsc, watch};

/// Who approves native calls now.
pub(super) struct Approval {
    /// The mode jcode applies to what Claude Code asks.
    pub(super) mode: &'static str,
    /// Asks the attached client about native tools the CLI did not pre-approve.
    pub(super) approver: Option<ToolApprover>,
    /// The session's own mode, which decides when the client cannot answer.
    pub(super) own_mode: &'static str,
}

impl Default for Approval {
    /// Nobody does.
    fn default() -> Self {
        Self {
            mode: "default",
            approver: None,
            own_mode: "default",
        }
    }
}

/// The approvals of one turn, and of what Claude Code does on its own after it.
pub struct TurnApproval {
    /// `None` while a client that just came is asked its access.
    bound: watch::Receiver<Option<ToolApprovalBinding>>,
    configured: &'static str,
}

impl TurnApproval {
    /// `configured` is the mode the user set. `ensure_child` matched the child
    /// to the binding's one.
    pub(crate) fn new(
        child: &Arc<ChildHandle>,
        binding: ToolApprovalBinding,
        configured: &'static str,
    ) -> Self {
        let mut later = binding.later.clone();
        let (bind, bound) = watch::channel(Some(binding));
        let child_ref = Arc::downgrade(child);
        let wait = later.is_some().then(|| {
            tokio::spawn(async move {
                while let Some(client) = later.take() {
                    (client.arrives)().await;
                    bind.send_replace(None);
                    let Some(child) = child_ref.upgrade() else {
                        return;
                    };
                    child.start_asking().await;
                    drop(child);
                    let binding = (client.binding)().await;
                    // It may have left again.
                    later = binding.later.clone();
                    bind.send_replace(Some(binding));
                }
            })
            .abort_handle()
        });
        child.replace_approver_wait(wait);
        Self { bound, configured }
    }

    /// Waits for a client that just came, unless the turn's consumer closes.
    pub(super) async fn now(&self, out: &mpsc::Sender<Result<StreamEvent>>) -> Approval {
        let mut bound = self.bound.clone();
        let binding = tokio::select! {
            binding = bound.wait_for(Option::is_some) => match binding {
                Ok(binding) => binding.clone(),
                // The child is gone, and its calls with it.
                Err(_) => None,
            },
            _ = out.closed() => None,
        };
        let Some(binding) = binding else {
            return Approval::default();
        };
        Approval {
            mode: crate::approval_permission_mode(&binding, self.configured),
            own_mode: if binding.planning {
                "plan"
            } else {
                self.configured
            },
            approver: binding.approver,
        }
    }
}

fn lock<T>(mutex: &StdMutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|p| p.into_inner())
}

impl ChildHandle {
    pub(crate) fn permission_mode(&self) -> String {
        lock(&self.permission_mode).clone()
    }

    /// Claude Code applies it from its next call on, also inside a turn.
    pub(crate) async fn set_permission_mode(&self, mode: &str) -> Result<()> {
        let request = json!({"subtype": "set_permission_mode", "mode": mode});
        self.control(request, Duration::from_secs(15)).await?;
        *lock(&self.permission_mode) = mode.to_string();
        Ok(())
    }

    /// Have Claude Code ask before each call it did not pre-approve. One that
    /// cannot be told would go on unasked. `plan` runs no such call.
    async fn start_asking(&self) {
        let mode = self.permission_mode();
        if mode == "plan" || serves_permission_mode(&mode, "default") {
            return;
        }
        if let Err(error) = self.set_permission_mode("default").await {
            jcode_base::logging::warn(&format!(
                "Claude Code: stopped, it cannot be made to ask for approval: {error:#}"
            ));
            self.cannot_ask.store(true, Ordering::SeqCst);
            self.shutdown().await;
        }
    }

    /// The last turn's wait ends when the next turn binds, or with the child.
    pub(crate) fn replace_approver_wait(&self, wait: Option<tokio::task::AbortHandle>) {
        if let Some(earlier) = std::mem::replace(&mut *lock(&self.approver_wait), wait) {
            earlier.abort();
        }
    }
}
