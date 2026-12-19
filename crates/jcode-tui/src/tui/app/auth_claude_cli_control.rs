// Purpose: Queue capture, resume, apply and cancellation requests for a remote Claude CLI login.
// Invariants: Match daemon replies to the active request and original choice before launching or accepting a login.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/auth_claude_cli_control.rs
// ├── crates/jcode-base/src/auth/account_selectors.rs
// ├── crates/jcode-base/src/auth/claude_cli_completion.rs
// ├── crates/jcode-base/src/bus.rs
// ├── crates/jcode-base/src/bus/payloads.rs
// ├── crates/jcode-protocol/src/lib.rs
// ├── crates/jcode-tui/src/tui/app.rs
// ├── crates/jcode-tui/src/tui/app/auth/completion.rs
// ├── crates/jcode-tui/src/tui/app/auth_claude_cli.rs
// ├── crates/jcode-tui/src/tui/app/auth_types.rs
// ├── crates/jcode-tui/src/tui/app/conversation_state/notices.rs
// ├── crates/jcode-tui/src/tui/backend.rs
// ├── crates/jcode-tui/src/tui/backend/conversation.rs
// ├── external: anyhow [runtime]
// └── external: serde_json [runtime]
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/app/auth_claude_cli_control.rs
// ├── crates/jcode-tui/src/tui/app/auth_claude_cli.rs
// ├── crates/jcode-tui/src/tui/app/auth_claude_cli_tests.rs
// ├── crates/jcode-tui/src/tui/app/remote/reconnect/connect.rs
// ├── crates/jcode-tui/src/tui/app/remote/server_events_event_dispatch.rs
// └── crates/jcode-tui/src/tui/app/remote_followups.rs
//! Purpose: Apply a completed Claude login only after the daemon confirms this window’s original choice.
use super::*;
use crate::protocol::ServerEvent;
use anyhow::Context;

impl App {
    pub(in crate::tui::app) fn reconnect_claude_cli_login(&mut self) {
        self.claude_cli_controls.cancel_requests.clear();
        if let Some(PendingLogin::ClaudeCli { activation, .. }) = &mut self.pending_login
            && !matches!(activation, Activation::CaptureQueued)
        {
            *activation = Activation::ResumeQueued;
        }
    }
    pub(in crate::tui::app) fn claude_cli_activation_pending(&self) -> bool {
        matches!(
            self.pending_login,
            Some(PendingLogin::ClaudeCli {
                activation: Activation::CaptureQueued
                    | Activation::ResumeQueued
                    | Activation::Capturing(_)
                    | Activation::ApplyQueued
                    | Activation::Applying(_)
                    | Activation::HistoryQueued
                    | Activation::History(_),
                ..
            })
        )
    }
    pub(in crate::tui::app) fn fail_claude_cli_control(&mut self, message: String) {
        let Some(PendingLogin::ClaudeCli { flow, .. }) = &self.pending_login else {
            return;
        };
        let attempt = flow.attempt.clone();
        self.claude_cli_controls
            .cancellations
            .push_back(attempt.clone());
        self.handle_login_completed(LoginCompleted {
            provider: format!("claude_cli#{attempt}"),
            success: false,
            message,
        });
    }
    pub(in crate::tui::app) async fn send_pending_claude_cli_controls(
        &mut self,
        remote: &mut crate::tui::backend::RemoteConnection,
    ) -> anyhow::Result<()> {
        while let Some(attempt) = self.claude_cli_controls.cancellations.pop_front() {
            match remote
                .runtime_command("ssh_account", vec!["cli-cancel".into(), attempt.clone()])
                .await
            {
                Ok(id) => {
                    self.claude_cli_controls.cancel_requests.insert(id);
                }
                Err(error) => {
                    self.claude_cli_controls.cancellations.push_front(attempt);
                    return Err(error);
                }
            }
        }
        let (flow, activation) = match &self.pending_login {
            Some(PendingLogin::ClaudeCli {
                flow, activation, ..
            }) => (flow.clone(), *activation),
            _ => return Ok(()),
        };
        let next = match activation {
            Activation::CaptureQueued | Activation::ResumeQueued => {
                let session = self
                    .remote_session_id
                    .as_ref()
                    .context("Claude login requires the attached session")?;
                let request = crate::auth::account_selectors::StartupAccountRequest {
                    attempt: flow.attempt.clone(),
                    client_instance_id: self.remote_client_instance_id.clone(),
                    target_session_id: Some(session.clone()),
                    selectors: Vec::new(),
                    model: None,
                };
                let id = remote
                    .runtime_command(
                        "ssh_account",
                        vec![
                            if matches!(activation, Activation::ResumeQueued) {
                                "cli-resume"
                            } else {
                                "cli-capture"
                            }
                            .into(),
                            serde_json::to_string(&request)?,
                        ],
                    )
                    .await?;
                Activation::Capturing(id)
            }
            Activation::ApplyQueued => {
                let completed = flow
                    .result()?
                    .flatten()
                    .context("Claude sign-in has not reported success")?;
                crate::auth::claude_cli_completion::with_verified_receipt(
                    &flow.path,
                    &flow.attempt,
                    &completed.fingerprint,
                    || Ok(()),
                )?;
                let id = remote
                    .runtime_command(
                        "ssh_account",
                        vec![
                            "cli-apply".into(),
                            flow.attempt.clone(),
                            flow.path.to_string_lossy().into_owned(),
                            completed.fingerprint,
                        ],
                    )
                    .await?;
                Activation::Applying(id)
            }
            Activation::HistoryQueued => Activation::History(remote.request_history().await?),
            _ => return Ok(()),
        };
        if let Some(PendingLogin::ClaudeCli {
            flow: current,
            activation,
            ..
        }) = &mut self.pending_login
            && current.attempt == flow.attempt
        {
            *activation = next;
        }
        Ok(())
    }
    pub(in crate::tui::app) fn handle_claude_cli_control_event(
        &mut self,
        event: &ServerEvent,
    ) -> bool {
        if let ServerEvent::RuntimeCommandResult { id, .. } | ServerEvent::Error { id, .. } = event
            && self.claude_cli_controls.cancel_requests.remove(id)
        {
            return true;
        }
        let (flow, activation, session) = match &self.pending_login {
            Some(PendingLogin::ClaudeCli {
                flow,
                activation,
                captured_session,
                ..
            }) => (flow.clone(), *activation, captured_session.clone()),
            _ => return false,
        };
        let expected_id = match activation {
            Activation::Capturing(id) | Activation::Applying(id) | Activation::History(id) => id,
            _ => return false,
        };
        if let ServerEvent::Error { id, message, .. } = event
            && *id == expected_id
        {
            self.fail_claude_cli_control(format!(
                "Claude login account selection failed: {message}"
            ));
            return true;
        }
        if let ServerEvent::History { id, session_id, .. } = event
            && matches!(activation, Activation::History(_))
            && *id == expected_id
        {
            if session.as_deref() != Some(session_id.as_str()) {
                self.fail_claude_cli_control("Claude login refreshed a different session".into());
                return true;
            }
            if let Some(PendingLogin::ClaudeCli { activation, .. }) = &mut self.pending_login {
                *activation = Activation::Confirmed;
            }
            Bus::global().publish(BusEvent::LoginCompleted(LoginCompleted {
                provider: format!("claude_cli#{}", flow.attempt),
                success: true,
                message: "Claude Code login is ready in this window.".into(),
            }));
            return false;
        }
        let ServerEvent::RuntimeCommandResult {
            id, command, data, ..
        } = event
        else {
            return false;
        };
        if *id != expected_id {
            return false;
        }
        let result = (|| -> anyhow::Result<String> {
            anyhow::ensure!(
                command == "ssh_account"
                    && data["startup_account"]["attempt"].as_str() == Some(flow.attempt.as_str()),
                "Runtime returned an unrelated Claude login receipt"
            );
            let actual = data["startup_account"]["session_id"]
                .as_str()
                .filter(|value| !value.is_empty())
                .context("Runtime omitted the Claude login session")?;
            if let Some(expected) = &session {
                anyhow::ensure!(actual == expected, "Claude login session changed");
            }
            if matches!(activation, Activation::Applying(_)) {
                anyhow::ensure!(
                    data["startup_account"]["applied"] == true
                        && data["account_window"]["session_id"].as_str() == Some(actual),
                    "Runtime did not confirm Claude account selection"
                );
            }
            Ok(actual.to_owned())
        })();
        match result {
            Err(error) => self.fail_claude_cli_control(error.to_string()),
            Ok(session) => {
                let captured = matches!(activation, Activation::Capturing(_));
                let ready = match flow.result() {
                    Ok(result) => result.flatten().is_some(),
                    Err(error) => {
                        self.fail_claude_cli_control(error.to_string());
                        return true;
                    }
                };
                let mut launch = false;
                if let Some(PendingLogin::ClaudeCli {
                    activation,
                    captured_session,
                    launched,
                    ..
                }) = &mut self.pending_login
                {
                    *captured_session = Some(session);
                    *activation = if !captured || data["startup_account"]["applied"] == true {
                        Activation::HistoryQueued
                    } else if *launched && ready {
                        Activation::ApplyQueued
                    } else {
                        Activation::Waiting
                    };
                    if captured && !*launched {
                        *launched = true;
                        launch = true;
                    }
                }
                if launch {
                    self.launch_claude_cli_terminal(&flow);
                } else {
                    self.set_status_notice("Claude login: waiting for account confirmation");
                }
            }
        }
        true
    }
}
