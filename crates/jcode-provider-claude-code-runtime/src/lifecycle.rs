// Purpose: Reuse compatible children, apply model changes and resume or restart the selected account session.
// Invariants: Do not reuse incompatible permission or tool settings and preserve outstanding follow-up work.
// Outbound module/file tree:
// crates/jcode-provider-claude-code-runtime/src/lifecycle.rs
// ├── crates/jcode-base/src/lib.rs
// ├── crates/jcode-message-types/src/lib.rs
// ├── crates/jcode-provider-claude-code-runtime/src/control.rs
// ├── crates/jcode-provider-claude-code-runtime/src/exit.rs
// ├── crates/jcode-provider-claude-code-runtime/src/file_tool_routing.rs
// ├── crates/jcode-provider-claude-code-runtime/src/lib.rs
// ├── crates/jcode-provider-claude-code-runtime/src/probe.rs
// ├── crates/jcode-provider-claude-code-runtime/src/process.rs
// ├── crates/jcode-provider-claude-code-runtime/src/process/launch.rs
// ├── crates/jcode-provider-claude-code-runtime/src/settings.rs
// ├── crates/jcode-provider-claude-code-runtime/src/settings/launch_args.rs
// ├── crates/jcode-provider-core/src/lib.rs
// ├── external: anyhow [runtime]
// ├── external: serde_json [runtime]
// ├── external: std [runtime]
// └── external: uuid [runtime]
// Inbound consuming file tree:
// crates/jcode-provider-claude-code-runtime/src/lifecycle.rs
// ├── crates/jcode-provider-claude-code-runtime/src/lib.rs
// ├── crates/jcode-provider-claude-code-runtime/src/provider.rs
// └── crates/jcode-provider-claude-code-runtime/src/session_turn.rs
use super::*;
use jcode_message_types::StreamEvent;

/// A child launched in `default` mode asks jcode about every tool it did not
/// pre-approve, so jcode can apply the modes it decides itself without a
/// restart; `plan` and `auto` change what Claude Code does on its own. A
/// restart would lose a follow-up Claude Code started after the approving
/// client unbound.
pub(crate) fn serves_permission_mode(launched: &str, wanted: &str) -> bool {
    launched == wanted || launched == "default" && !matches!(wanted, "plan" | "auto")
}

/// The id a client stores. A restarted daemon knows nothing else of the
/// session, so it names the account and the login that can resume it.
pub(super) fn stored_session_id(child: &ChildHandle, session_id: &str) -> String {
    let login = login_of(child).map_or(String::new(), |login| format!("#{login}"));
    format!("{session_id}{login}@{}", child.launch.instance.id)
}

/// Publish the connection once and each new session before sending input.
pub(super) async fn publish_child(
    child: &ChildHandle,
    published: &mut Option<String>,
    out: &mpsc::Sender<Result<StreamEvent>>,
) -> bool {
    if published.is_none()
        && out
            .send(Ok(StreamEvent::ConnectionType {
                connection: "claude code cli (stream-json)".into(),
            }))
            .await
            .is_err()
    {
        return false;
    }
    let stored = stored_session_id(child, child.session_id());
    if published.as_ref() == Some(&stored) {
        return true;
    }
    *published = Some(stored.clone());
    out.send(Ok(StreamEvent::SessionId(stored))).await.is_ok()
}

/// The Claude session `stored` names, unless it is another account's or
/// login's. An imported id, or one of an earlier version, may name neither.
fn resumable_id(stored: &str, instance_id: &str, login: &Option<String>) -> Option<String> {
    let Some((id, account)) = stored.split_once('@') else {
        return Some(stored.to_string());
    };
    let (id, stored_login) = match id.split_once('#') {
        Some((id, login)) => (id, Some(login.to_string())),
        None => (id, None),
    };
    let same = stored_login.is_none() || same_login(&stored_login, login);
    (account == instance_id && same).then(|| id.to_string())
}

/// Names a saved login: its record, then a digest of the account's email. The
/// record outlives a refreshed token, but not a new login.
fn login_name(pin: &AccountPin) -> String {
    // A login without an email is identified by its token, which rotates.
    let email = pin.identity.as_deref().filter(|id| !id.starts_with("rt:"));
    let email = email.map(|email| jcode_base::artifacts::digest(email.as_bytes()));
    let email = email.as_deref().map_or("", |digest| &digest[..16]);
    format!("{}.{email}", pin.record_id.as_deref().unwrap_or(""))
}

/// The login `child` was started on. `None`: Claude Code keeps its own, and
/// jcode does not know whose it is.
fn login_of(child: &ChildHandle) -> Option<String> {
    child.account_pin.as_ref().map(login_name)
}

/// The login saved for `instance` now.
fn current_login(instance: &ClaudeCodeInstance) -> Result<Option<String>> {
    let label = instance.jcode_account.as_deref();
    let pin = label.map(jcode_base::auth::claude::pin_for_label);
    Ok(pin.transpose()?.as_ref().map(login_name))
}

/// Whether both are one person's logins. Their emails tell. If one has none,
/// only the same saved record is known to be.
fn same_login(a: &Option<String>, b: &Option<String>) -> bool {
    let (Some(a), Some(b)) = (a, b) else {
        return a.is_none() && b.is_none();
    };
    match (a.split_once('.'), b.split_once('.')) {
        (Some((_, email)), Some((_, other))) if !email.is_empty() && !other.is_empty() => {
            email == other
        }
        (Some((record, _)), Some((other, _))) => !record.is_empty() && record == other,
        _ => false,
    }
}

/// How often a turn launches the CLI again because it did not answer.
const UNANSWERED_LAUNCHES: usize = 2;

/// What a turn needs of its child.
pub(super) struct ChildRequest<'a> {
    pub tools: &'a [ToolDefinition],
    pub cwd: Option<PathBuf>,
    pub resume_hint: Option<&'a str>,
    pub append_system_prompt: &'a str,
    /// The turn only shows what the child holds and prompts nothing.
    pub adopts: bool,
}

/// When a new session may stand in for a stored one that does not start.
#[derive(Clone, Copy, PartialEq)]
pub(super) enum NewSession {
    Always,
    /// Not for a CLI that did not answer: that says nothing about the session.
    IfRefused,
}

impl ClaudeCodeProvider {
    /// Whether the next turn runs on the account and login of `child`.
    pub(super) fn keeps_login(&self, child: &ChildHandle) -> bool {
        let instance = self.active_instance();
        settings::same_account(&child.launch.instance, &instance)
            && current_login(&instance).is_ok_and(|login| same_login(&login_of(child), &login))
    }

    /// The user stopped a follow-up between two children: nothing goes on with
    /// it, as after a Stop that reached one.
    pub(super) fn end_follow_ups(&self, state: &mut SessionState) {
        let tokens = self.wake_tokens.lock();
        tokens.unwrap_or_else(|p| p.into_inner()).take_lost();
        if let Some(history) = &mut state.history {
            history.cancelled = true;
        }
    }

    /// The child for a turn. A launch that goes unanswered read no input, so
    /// while the turn has sent none either (`input_sent`) it is repeated a
    /// few times before a new session, or the error, ends it. `None`: the
    /// user stopped the turn meanwhile.
    pub(super) async fn launch_child(
        &self,
        state: &mut SessionState,
        request: &ChildRequest<'_>,
        input_sent: bool,
        out: &mpsc::Sender<Result<StreamEvent>>,
    ) -> Result<Option<Arc<ChildHandle>>> {
        let mut repeats = if input_sent { 0 } else { UNANSWERED_LAUNCHES };
        loop {
            let new_session = if repeats == 0 {
                NewSession::Always
            } else {
                NewSession::IfRefused
            };
            match self.ensure_child(state, request, new_session).await {
                Err(err) if repeats > 0 && err.is::<process::Unanswered>() => {
                    repeats -= 1;
                    jcode_base::logging::warn(&format!(
                        "Claude Code: launching again, nothing was sent yet: {err}"
                    ));
                    let status = StreamEvent::StatusDetail {
                        detail: "Claude Code did not answer in time, starting it again".into(),
                    };
                    if out.send(Ok(status)).await.is_err() {
                        return Ok(None);
                    }
                }
                launched => return launched.map(Some),
            }
        }
    }

    fn expose_mcp(&self, tools: &[ToolDefinition]) -> bool {
        self.settings().expose_jcode_tools
            && !control::exposed_tools_with_file_tools(
                tools,
                &file_tool_routing::host_file_tools(
                    tools,
                    self.host_tool_executor.load(Ordering::Acquire),
                ),
            )
            .is_empty()
    }

    /// Stop the live child (the Claude session stays resumable).
    pub async fn shutdown(&self) {
        let child = self.state.lock().await.child.take();
        if let Some(child) = child {
            self.retire_child(&child).await;
        }
    }

    /// Shut down a child being replaced. Output it held for a wake, or emits
    /// while shutting down, goes with it, so that wake's turn reports the loss
    /// instead of ending quietly. Forks share the child, so every live wake
    /// is this child's.
    pub(super) async fn retire_child(&self, child: &ChildHandle) {
        child.release_usage();
        *self.control_child.lock().unwrap_or_else(|p| p.into_inner()) = None;
        child.retire_wakes();
        child.shutdown().await;
    }

    /// The live child for this session, spawning (or respawning with
    /// `--resume`) when needed.
    pub(super) async fn ensure_child(
        &self,
        state: &mut SessionState,
        request: &ChildRequest<'_>,
        new_session: NewSession,
    ) -> Result<Arc<ChildHandle>> {
        let &ChildRequest {
            tools,
            ref cwd,
            resume_hint,
            append_system_prompt,
            adopts,
        } = request;
        if let Some(child) = &state.child
            && child.left_unread(adopts && !state.went_on)
        {
            state.outdated = true;
            return Ok(child.clone());
        }
        let plain_instance = self.active_instance();
        let instance = settings::with_account_token(plain_instance.clone()).await?;
        let login = current_login(&instance)?;
        let model = settings::normalize_model_id(&read(&self.model));
        let effort = read(&self.effort);
        let expose_mcp = self.expose_mcp(tools);
        let host_file_tools = file_tool_routing::host_file_tools(
            tools,
            self.host_tool_executor.load(Ordering::Acquire) && self.settings().expose_jcode_tools,
        );
        let settings = self.settings();
        let launch_args = instance
            .launch_args
            .as_deref()
            .map_or_else(Vec::new, settings::parse_launch_args);
        let binding = self.tool_approval_binding();
        let permission_mode = approval_permission_mode(
            &binding,
            settings::effective_permission_mode(&settings.permission_mode, &launch_args),
        );
        let mut session_context = self
            .session_context
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .clone();

        // The input boundary belongs to the request, never to the process.
        session_context.retained_messages = 0;
        if let Some(child) = state.child.take() {
            let launch = &child.launch;
            let same_home = settings::same_account(&launch.instance, &instance)
                && same_login(&login_of(&child), &login);
            // A token the live child has not received yet needs a restart.
            let same_token = child.account_token.lock().await.as_ref()
                == instance.env.get(settings::OAUTH_TOKEN_ENV);
            // Full access needs the native CLI mode, even on a previously supervised session.
            let mode = child.permission_mode();
            let mut serves_mode = if binding.full_access && permission_mode == "bypassPermissions" {
                mode == permission_mode
            } else {
                serves_permission_mode(&mode, permission_mode)
            };
            // It was launched for this mode and left it for a client that asks.
            if !serves_mode && launch.spec.permission_mode == permission_mode {
                serves_mode = child.set_permission_mode(permission_mode).await.is_ok();
            }
            let checks = [
                ("alive", child.is_alive()),
                ("account", same_home),
                ("token", same_token),
                ("mcp exposure", launch.spec.expose_mcp == expose_mcp),
                ("permission mode", serves_mode),
                (
                    "host file tools",
                    launch.spec.host_file_tools == host_file_tools,
                ),
                ("effort", launch.spec.effort == effort),
                ("cwd", launch.cwd == *cwd),
                (
                    "system prompt",
                    launch.append_system_prompt == append_system_prompt,
                ),
                (
                    "session context",
                    launch.spec.session_context == session_context,
                ),
            ];
            let mut failed: Vec<&str> = checks
                .iter()
                .filter(|(_, ok)| !ok)
                .map(|(name, _)| *name)
                .collect();
            // A follow-up Claude Code holds dies with its child. Serve it on
            // this child; the next turn finds nothing held and restarts. A
            // permission downgrade still restarts at once, and so does a
            // prompt: it must not run with the old settings.
            let keep_for_follow_up = adopts
                && child.is_alive()
                && same_home
                && child.self_turns().holds()
                && (serves_mode || (permission_mode != "plan" && mode != "bypassPermissions"));
            let mut reusable = failed.is_empty() || keep_for_follow_up;
            if reusable && child.model() != model {
                let request = serde_json::json!({"subtype": "set_model", "model": model});
                match child.control(request, Duration::from_secs(15)).await {
                    Ok(_) => child.set_model(&model),
                    Err(err) => {
                        jcode_base::logging::warn(&format!("Claude Code: set_model failed: {err}"));
                        failed.push("model");
                        reusable = keep_for_follow_up;
                    }
                }
            }
            if !failed.is_empty() {
                jcode_base::logging::info(&format!(
                    "Claude Code: {} the CLI, changed: {}",
                    if reusable {
                        "keeping its own follow-up on"
                    } else {
                        "restarting"
                    },
                    failed.join(", ")
                ));
            }
            if reusable {
                if !same_token {
                    // Kept for its follow-up on an older token: limits it
                    // reported are not known to be the current login's.
                    *self.rate_limits.lock().unwrap_or_else(|p| p.into_inner()) = None;
                }
                child.set_tools(tools);
                state.outdated = !failed.is_empty();
                state.child = Some(child.clone());
                *self.control_child.lock().unwrap_or_else(|p| p.into_inner()) =
                    Some(Arc::downgrade(&child));
                return Ok(child);
            }
            state.resume_id = Some(child.session_id().to_string());
            self.retire_child(&child).await;
        }
        // Also when no child is left to tell whose session it was.
        let same_account = state
            .resume_account
            .as_ref()
            .is_some_and(|(account, last)| {
                settings::same_account(account, &instance) && same_login(last, &login)
            });
        if state.resume_id.is_some() && !same_account {
            // Another account cannot resume this account's session.
            state.resume_id = None;
            state.seeded = false;
        }

        let hint = if state.hint_spent {
            None
        } else {
            resume_hint.and_then(|stored| resumable_id(stored, &instance.id, &login))
        };
        let resume = state
            .resume_id
            .clone()
            .or(hint)
            .filter(|id| uuid::Uuid::parse_str(id).is_ok());
        let make_launch = |session: SessionStart| LaunchConfig {
            binary: settings.resolved_binary(),
            instance: instance.clone(),
            spec: SpawnSpec {
                model: model.clone(),
                effort: effort.clone(),
                permission_mode: permission_mode.to_string(),
                setting_sources: settings.setting_sources.clone(),
                session,
                expose_mcp,
                host_file_tools: host_file_tools.clone(),
                launch_args: launch_args.clone(),
                session_context: session_context.clone(),
            },
            cwd: cwd.clone(),
            append_system_prompt: append_system_prompt.to_string(),
            jcode_session: self.jcode_session.clone(),
            wake_tokens: self.wake_tokens.clone(),
        };

        let child = match resume {
            Some(id) => {
                match process::spawn(make_launch(SessionStart::Resume(id.clone())), tools).await {
                    Ok(child) => {
                        state.seeded = true;
                        child
                    }
                    Err(err)
                        if new_session == NewSession::IfRefused
                            && err.is::<process::Unanswered>() =>
                    {
                        return Err(err);
                    }
                    Err(err) => {
                        jcode_base::logging::warn(&format!(
                            "Claude Code: could not resume session {id}, starting a new one: {err}"
                        ));
                        state.seeded = false;
                        process::spawn(
                            make_launch(SessionStart::New(uuid::Uuid::new_v4().to_string())),
                            tools,
                        )
                        .await?
                    }
                }
            }
            None => {
                state.seeded = false;
                process::spawn(
                    make_launch(SessionStart::New(uuid::Uuid::new_v4().to_string())),
                    tools,
                )
                .await?
            }
        };
        // Only now: had no launch answered, the next request needs the hint.
        state.hint_spent = true;
        state.outdated = false;
        let info = child.init.lock().unwrap_or_else(|p| p.into_inner()).clone();
        let usage_env: std::collections::BTreeMap<_, _> = instance
            .env
            .iter()
            .filter(|(key, _)| {
                key.starts_with("ANTHROPIC_")
                    || key.as_str() == "CLAUDE_CONFIG_DIR"
                    || (key.as_str() == settings::OAUTH_TOKEN_ENV && child.account_pin.is_none())
            })
            .collect();
        // Only RAM holds this scope; neither credentials nor login identity enter the wire report.
        let scope = serde_json::json!({"home":instance.resolved_home(), "env":usage_env, "pin":&child.account_pin,
            "email":&info.email, "organization":&info.organization, "plan":&info.subscription})
        .to_string();
        let usage_generation =
            jcode_provider_core::cli_usage::begin_cli_account_usage(&instance.id, &scope);
        child
            .usage_generation
            .store(usage_generation, Ordering::Release);
        if !child.is_alive() {
            child.release_usage();
        }
        *self.rate_limits.lock().unwrap_or_else(|p| p.into_inner()) = None;
        self.cache_models(&plain_instance, info.model_ids());
        self.pin.set_resolved_label(Some(instance.id.clone()));
        state.resume_id = Some(child.session_id().to_string());
        state.resume_account = Some((plain_instance, login_of(&child)));
        state.child = Some(child.clone());
        *self.control_child.lock().unwrap_or_else(|p| p.into_inner()) =
            Some(Arc::downgrade(&child));
        Ok(child)
    }
}
