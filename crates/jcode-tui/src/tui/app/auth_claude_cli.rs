// Purpose: Launch a correlated terminal login and apply the completed receipt to the selected route.
// Invariants: Check the original route and credential expectations before applying a local login.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/auth_claude_cli.rs
// ├── crates/jcode-app-core/src/session_accounts.rs
// ├── crates/jcode-base/src/auth/claude.rs
// ├── crates/jcode-base/src/auth/claude_cli_completion.rs
// ├── crates/jcode-base/src/bus.rs
// ├── crates/jcode-base/src/bus/payloads.rs
// ├── crates/jcode-base/src/provider/mod.rs
// ├── crates/jcode-base/src/terminal_launch.rs
// ├── crates/jcode-env/src/lib.rs
// ├── crates/jcode-provider-core/src/lib.rs
// ├── crates/jcode-tui-messages/src/message.rs
// ├── crates/jcode-tui/src/tui/app.rs
// ├── crates/jcode-tui/src/tui/app/auth.rs
// ├── crates/jcode-tui/src/tui/app/auth_claude_cli_control.rs
// ├── crates/jcode-tui/src/tui/app/auth_claude_cli_tests.rs
// ├── crates/jcode-tui/src/tui/app/auth_types.rs
// ├── crates/jcode-tui/src/tui/app/conversation_state/notices.rs
// ├── crates/jcode-tui/src/tui/app/model_context.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_messages.rs
// ├── crates/jcode-tui/src/tui/connection.rs
// ├── external: anyhow [runtime]
// └── external: tokio [runtime]
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/app/auth_claude_cli.rs
// ├── crates/jcode-tui/src/tui/app/auth.rs
// ├── crates/jcode-tui/src/tui/app/auth/completion.rs
// ├── crates/jcode-tui/src/tui/app/auth/login_input.rs
// ├── crates/jcode-tui/src/tui/app/auth_claude_cli_control.rs
// └── crates/jcode-tui/src/tui/app/auth_claude_cli_tests.rs
use super::*;
use crate::auth::claude_cli_completion::{CompletedLogin, LoginFlow};
use std::sync::atomic::{AtomicBool, Ordering};

#[path = "auth_claude_cli_control.rs"]
mod control;

pub(crate) use super::auth_types::{Activation, Controls, Route};

impl App {
    fn cli_route(&self) -> Route {
        Route {
            provider: if self.is_remote {
                self.remote_provider_name
                    .clone()
                    .unwrap_or_else(|| self.provider.name().into())
            } else {
                self.provider.name().into()
            },
            model: if self.is_remote {
                self.remote_provider_model
                    .clone()
                    .unwrap_or_else(|| self.provider.model())
            } else {
                self.provider.model()
            },
            credential: if self.is_remote {
                self.remote_resolved_credential
            } else {
                self.provider.active_explicit_credential()
            },
            pin: if self.is_remote {
                self.session.account_pins.get("claude").cloned()
            } else {
                self.provider
                    .account_pin(jcode_provider_core::AccountProviderKind::Claude)
            },
            revision: self.claude_cli_controls.revision,
        }
    }

    pub(in crate::tui::app) fn start_claude_code_cli_login(&mut self) {
        if crate::tui::is_ssh_remote() {
            self.push_display_message(DisplayMessage::error("Claude Code CLI login must run on the remote host. SSH into that host and run `jcode login --provider claude --claude-code` there."));
            return;
        }
        let flow = match LoginFlow::new() {
            Ok(flow) => Arc::new(flow),
            Err(error) => {
                self.push_display_message(DisplayMessage::error(format!(
                    "Cannot start Claude Code login: {error}"
                )));
                return;
            }
        };
        let cancelled = Arc::new(AtomicBool::new(false));
        let weak_flow = Arc::downgrade(&flow);
        let weak_cancel = Arc::downgrade(&cancelled);
        let attempt = flow.attempt.clone();
        self.begin_pending_login(PendingLogin::ClaudeCli {
            flow: flow.clone(),
            cancelled,
            expected_override: crate::auth::claude::get_active_account_override(),
            expected_route: self.cli_route(),
            captured_session: None,
            launched: !self.is_remote,
            activation: if self.is_remote {
                Activation::CaptureQueued
            } else {
                Activation::Waiting
            },
        });
        if let Ok(runtime) = tokio::runtime::Handle::try_current() {
            runtime.spawn(async move {
                let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(600);
                loop {
                    if weak_cancel
                        .upgrade()
                        .is_none_or(|cancelled| cancelled.load(Ordering::Acquire))
                    {
                        return;
                    }
                    let Some(flow) = weak_flow.upgrade() else {
                        return;
                    };
                    let result = flow.result();
                    drop(flow);
                    let ready = match result {
                        Ok(Some(completed)) => Some((
                            completed.is_some(),
                            "Claude Code sign-in command completed.".into(),
                        )),
                        Err(error) => Some((false, error.to_string())),
                        Ok(None) if tokio::time::Instant::now() >= deadline => Some((
                            false,
                            "Claude Code sign-in timed out. Retry /login or choose Jcode OAuth."
                                .into(),
                        )),
                        Ok(None) => None,
                    };
                    if let Some((success, message)) = ready {
                        Bus::global().publish(BusEvent::LoginCompleted(LoginCompleted {
                            provider: format!("claude_cli#{attempt}"),
                            success,
                            message,
                        }));
                        return;
                    }
                    tokio::time::sleep(std::time::Duration::from_millis(200)).await;
                }
            });
        }
        if self.is_remote {
            self.set_status_notice("Claude login: waiting for this window's account receipt");
        } else {
            self.launch_claude_cli_terminal(&flow);
        }
    }

    fn launch_claude_cli_terminal(&mut self, flow: &LoginFlow) {
        let args = vec![
            "login".into(),
            "--provider".into(),
            "claude".into(),
            "--claude-code".into(),
            "--claude-code-completion".into(),
            flow.path.to_string_lossy().into_owned(),
        ];
        let mut parts = vec!["jcode".into()];
        parts.extend(args.iter().cloned());
        let command = crate::terminal_launch::shell_command(&parts);
        if [
            "CLAUDE_CONFIG_DIR",
            "JCODE_HOME",
            "JCODE_GLOBAL_HOME",
            "XDG_CONFIG_HOME",
        ]
        .iter()
        .any(|name| jcode_env::var_os(name).is_some_and(|value| !value.is_empty()))
        {
            self.push_display_message(DisplayMessage::system(format!("This session uses explicit home or configuration settings. Open a terminal with the same environment settings, then run:\n\n  {command}\n\nReturn here after sign-in and press Enter; /cancel stops waiting.")));
            return;
        }
        let opened = if cfg!(test) {
            Ok(false)
        } else {
            std::env::current_exe().and_then(|exe| {
                let cwd = std::env::current_dir()?;
                let invocation = crate::terminal_launch::TerminalCommand::new(exe, args)
                    .title("jcode · Claude Code login");
                crate::terminal_launch::spawn_command_in_new_terminal(&invocation, &cwd)
                    .map_err(std::io::Error::other)
            })
        };
        let message = match opened {
            Ok(true) => "Opened Claude Code login in a new terminal. Complete sign-in and approve credential reuse there; /cancel stops waiting.".into(),
            Ok(false) => format!("No new terminal was available. Run this on the Jcode host, then return and press Enter:\n\n  {command}"),
            Err(error) => format!("Could not open a terminal ({error}). Run this on the Jcode host:\n\n  {command}"),
        };
        self.push_display_message(DisplayMessage::system(message));
        self.set_status_notice("Claude Code CLI login: complete in terminal");
    }

    fn activate_local_cli_login(
        &mut self,
        completed: &CompletedLogin,
        expected_override: Option<&str>,
        expected: &Route,
    ) -> anyhow::Result<()> {
        anyhow::ensure!(
            self.cli_route() == *expected,
            "Model or account selection changed while sign-in was running; select the completed login manually"
        );
        let previous = crate::auth::claude::get_active_account_override();
        crate::auth::claude_cli_completion::apply(completed, expected_override)?;
        let result = (|| -> anyhow::Result<()> {
            if matches!(
                expected.provider.to_ascii_lowercase().as_str(),
                "claude" | "anthropic"
            ) && expected.credential != Some(jcode_provider_core::ResolvedCredential::ApiKey)
            {
                let candidate = self.provider.fork();
                let pin = completed
                    .saved_account
                    .as_deref()
                    .map(crate::auth::claude::pin_for_label)
                    .transpose()?;
                let route = crate::provider::RouteSelection {
                    model: expected.model.clone(),
                    runtime_key: jcode_provider_core::RuntimeKey::ClaudeOAuth,
                    api_method: completed
                        .saved_account
                        .as_ref()
                        .map(|label| format!("claude-oauth@{label}"))
                        .unwrap_or_else(|| "claude-oauth".into()),
                    provider_label: "Claude".into(),
                    detail: String::new(),
                };
                candidate.set_route_selection(&route)?;
                let mut session = self.session.clone();
                crate::session_accounts::apply_manual_pin(
                    candidate.as_ref(),
                    &mut session,
                    jcode_provider_core::AccountProviderKind::Claude,
                    pin,
                )?;
                self.provider = candidate;
                self.session = session;
                self.finalize_model_switch(&route.routed_model_spec());
            }
            Ok(())
        })();
        if result.is_err() {
            crate::auth::claude::set_active_account_override(previous);
        }
        result
    }

    pub(in crate::tui::app) fn accept_claude_cli_completion(
        &mut self,
        login: &mut LoginCompleted,
    ) -> bool {
        let Some(attempt) = login.provider.strip_prefix("claude_cli#") else {
            return !matches!(self.pending_login, Some(PendingLogin::ClaudeCli { .. }));
        };
        let (flow, expected_override, expected, activation) = match &self.pending_login {
            Some(PendingLogin::ClaudeCli {
                flow,
                cancelled,
                expected_override,
                expected_route,
                activation,
                ..
            }) if flow.attempt == attempt && !cancelled.load(Ordering::Acquire) => (
                flow.clone(),
                expected_override.clone(),
                expected_route.clone(),
                *activation,
            ),
            _ => return false,
        };
        if login.success {
            if self.is_remote && !matches!(activation, Activation::Confirmed) {
                if matches!(activation, Activation::Waiting)
                    && let Some(PendingLogin::ClaudeCli { activation, .. }) =
                        &mut self.pending_login
                {
                    *activation = Activation::ApplyQueued;
                }
                return false;
            }
            let result = (|| -> anyhow::Result<()> {
                let completed = flow
                    .result()?
                    .flatten()
                    .ok_or_else(|| anyhow::anyhow!("Claude sign-in has not reported success"))?;
                crate::auth::claude_cli_completion::with_verified_receipt(
                    &flow.path,
                    &flow.attempt,
                    &completed.fingerprint,
                    || {
                        if self.is_remote {
                            Ok(())
                        } else {
                            self.activate_local_cli_login(
                                &completed,
                                expected_override.as_deref(),
                                &expected,
                            )
                        }
                    },
                )
            })();
            if let Err(error) = result {
                login.success = false;
                login.message = error.to_string();
            }
        }
        login.provider = "claude".into();
        true
    }
}

#[cfg(test)]
#[path = "auth_claude_cli_tests.rs"]
mod tests;
