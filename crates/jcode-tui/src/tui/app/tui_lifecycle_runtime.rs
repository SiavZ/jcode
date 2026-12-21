// Purpose: Create replay clients, update terminal identity and evaluate binary reloads and credential scope.
// Invariants: Keep replay inert and reload only a newer candidate with a recoverable session ID.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/tui_lifecycle_runtime.rs
// ├── crates/jcode-app-core/src/tool/mod.rs
// ├── crates/jcode-base/src/process_title.rs
// ├── crates/jcode-base/src/provider/models.rs
// ├── crates/jcode-base/src/session.rs
// ├── crates/jcode-base/src/todo/snapshot.rs
// ├── crates/jcode-build-support/src/launcher.rs
// ├── crates/jcode-build-support/src/paths.rs
// ├── crates/jcode-core/src/id.rs
// ├── crates/jcode-env/src/lib.rs
// ├── crates/jcode-logging/src/events.rs
// ├── crates/jcode-provider-core/src/provider.rs
// ├── crates/jcode-session-types/src/lib.rs
// ├── crates/jcode-tui/src/tui/app.rs
// ├── crates/jcode-tui/src/tui/app/binary_watch.rs
// ├── crates/jcode-tui/src/tui/app/runtime_types.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_messages.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_reload_input.rs
// ├── crates/jcode-tui/src/tui/app/terminal_title.rs
// ├── crates/jcode-tui/src/tui/app/tui_lifecycle_runtime_dev.rs
// ├── crates/jcode-tui/src/tui/app/tui_lifecycle_runtime_session.rs
// ├── crates/jcode-tui/src/tui/app/tui_lifecycle_startup.rs
// ├── crates/jcode-tui/src/tui/connection.rs
// └── crates/jcode-tui/src/tui/status_rows.rs
use super::*;
use crate::tui::connection_type_icon;
#[path = "tui_lifecycle_runtime_dev.rs"]
mod dev;
#[path = "tui_lifecycle_runtime_session.rs"]
mod session;
pub(super) use dev::handle_dev_command;

pub(super) fn active_runtime_provider_key() -> Option<String> {
    let Ok(value) = jcode_env::var("JCODE_RUNTIME_PROVIDER") else {
        return None;
    };
    let value = value.trim().to_ascii_lowercase();
    (!value.is_empty()).then_some(value)
}

/// Hot-exec resumes must not turn a client-only handoff into a shared daemon
/// reload. Older clients already export these markers, so this also protects
/// handoffs from binaries that predate this policy. Ordinary `--resume` and
/// fresh launches retain the configured behavior. Manual `/reload` is separate.
pub(super) fn remote_auto_server_reload(
    configured: bool,
    has_resume_target: bool,
    _resuming_handoff: bool,
    reload_fast_start: bool,
) -> bool {
    configured && !(has_resume_target && reload_fast_start)
}

impl App {
    /// Create an App instance for replay mode (playing back a saved session)
    pub fn new_for_replay(session: crate::session::Session) -> Self {
        Self::new_for_replay_with_title(session, true)
    }

    pub(crate) fn new_for_replay_silent(session: crate::session::Session) -> Self {
        Self::new_for_replay_with_title(session, false)
    }

    fn new_for_replay_with_title(session: crate::session::Session, set_title: bool) -> Self {
        let provider: Arc<dyn Provider> =
            Arc::new(InertRuntimeProvider::new(AppRuntimeMode::Replay));
        let registry = Registry::empty();
        let mut app = Self::new_minimal_with_session(provider, registry, session);
        app.is_remote = false;
        app.is_replay = true;
        app.runtime_mode = AppRuntimeMode::Replay;
        // The saved session supplies metadata only. Transcript state must enter
        // exclusively through historical events, never through today's startup.
        app.display_messages.clear();
        app.session.messages.clear();
        app.auto_poke_incomplete_todos = false;
        app.auto_poke_default_on = false;
        app.overnight_auto_poke = None;
        app.queued_messages.clear();
        app.queued_message_images.clear();
        app.queued_commands.clear();
        app.queued_command_attachments.clear();
        app.hidden_queued_system_messages.clear();
        app.status_notice = None;
        // Historical replay must never show today's on-disk todo state.
        app.pinned_todos_payload = None;
        let model_name = app.session.model.clone().unwrap_or_default();
        let session_name = app.session.short_name.clone().unwrap_or_default();

        // Set provider/model info so status widgets show correct values.
        // Never invent a model: a transcript without one shows "unknown".
        let effective_model = if model_name.is_empty() {
            "unknown".to_string()
        } else {
            model_name
        };
        app.remote_provider_model = Some(effective_model.clone());
        let recorded_provider = app
            .session
            .provider_key
            .clone()
            .filter(|key| !key.trim().is_empty());
        // Prefer the recorded provider; otherwise infer it from the model.
        let provider_name = recorded_provider.unwrap_or_else(|| {
            match crate::provider::provider_for_model(&effective_model) {
                Some("claude") => "anthropic",
                Some(other) => other,
                None => "unknown",
            }
            .to_string()
        });
        app.remote_provider_name = Some(provider_name);

        app.suppress_terminal_title_updates = !set_title;
        if set_title && !session_name.is_empty() {
            app.update_terminal_title();
        }
        app
    }

    /// Get the current session ID
    pub fn session_id(&self) -> &str {
        &self.session.id
    }

    pub(super) fn update_terminal_title(&self) {
        if self.suppress_terminal_title_updates {
            return;
        }
        if let Some(host) = crate::tui::ssh_remote_host() {
            let session = self
                .remote_session_id
                .as_deref()
                .or(self.resume_session_id.as_deref())
                .unwrap_or("connecting");
            self.set_terminal_title_base(session, format!("jcode SSH {host} {session}"));
            return;
        }
        let session_id = if self.is_remote {
            self.remote_session_id
                .as_deref()
                .unwrap_or(&self.session.id)
        } else {
            &self.session.id
        };
        let session_name = crate::id::extract_session_name(session_id)
            .map(|s| s.to_string())
            .unwrap_or_else(|| session_id.to_string());
        let session_icon = crate::id::session_icon(&session_name);
        // Keep the live terminal title aligned with /resume: an explicit rename
        // wins, then the model's current todo/goal title, then the generated title.
        let todo_title = self
            .session
            .custom_title
            .is_none()
            .then(|| crate::todo::load_session_title(session_id))
            .flatten();
        let display_title = self
            .session
            .custom_title
            .as_deref()
            .or(todo_title.as_deref())
            .or(self.session.title.as_deref());
        let is_canary = if self.is_remote {
            self.remote_is_canary.unwrap_or(self.session.is_canary)
        } else {
            self.session.is_canary
        };
        let server_name = self.remote_server_short_name.as_deref().unwrap_or("jcode");
        let icon = connection_type_icon(self.connection_type.as_deref()).unwrap_or(session_icon);
        let session_label = crate::process_title::terminal_session_label(&session_name, None);
        let fallback_label = if server_name.eq_ignore_ascii_case("jcode") {
            format!("jcode {session_label}")
        } else {
            format!("jcode/{} {session_label}", server_name.to_lowercase())
        };
        if server_name.eq_ignore_ascii_case("jcode") {
            crate::process_title::set_client_display_title(&session_name, is_canary);
        } else {
            crate::process_title::set_client_remote_display_title(
                server_name,
                &session_name,
                is_canary,
            );
        }
        let window_title = crate::process_title::terminal_window_title(
            icon,
            display_title,
            Some(&fallback_label),
            is_canary,
        );
        self.set_terminal_title_base(session_id, window_title);
    }

    /// Both SessionId and History can be the first message to identify the
    /// draft. Only a later switch invalidates reads started before attachment.
    pub(super) fn bind_remote_session(&mut self, session_id: &str) {
        self.leave_previous_remote_session(session_id);
        self.remote_session_id = Some(session_id.to_owned());
    }

    /// Switch cleanup that must read the previous ID. Remote event handlers run
    /// it before `set_remote_prompt_history_session`, which records the new ID.
    pub(super) fn leave_previous_remote_session(&mut self, session_id: &str) {
        self.jarvis_session_changed(session_id);
        self.cloud_environment_session_changed(session_id);
        if self.remote_session_id.as_deref() != Some(session_id) {
            self.remote_available_service_tiers = None;
            // A loop can be submitted before the first SessionId or History.
            // Only that initial attach may adopt a pending draft, never a switch.
            if let Some(target) = &mut self.pending_improve_mode_session {
                if self.remote_session_id.is_none() && self.resume_session_id.is_none() {
                    *target = session_id.to_owned();
                } else if target != session_id {
                    self.pending_improve_mode_session = None;
                }
            }
            if self.remote_session_id.is_some() {
                self.observation = Default::default();
                self.accept_startup_pastes = false;
                // A failed-turn offer cannot follow a switch, even if we
                // switch back. AwaitingHistory checks the actual attach ID.
                if !self.awaiting_local_history() {
                    self.local_resume = None;
                }
            }
        }
    }

    pub(super) fn reconnect_target_session_id(&self) -> Option<String> {
        self.remote_session_id
            .clone()
            .or_else(|| self.resume_session_id.clone())
    }

    /// Resolve the session id to resume across a client reload re-exec.
    ///
    /// Prefers the live `remote_session_id`, then the id captured from a
    /// History payload that was deferred for a version mismatch
    /// (`pending_reload_session_id`), then the resume target the client was
    /// launched with. Only when none of those is known do we fabricate a fresh
    /// `ses_*` id. Fabricating eagerly is what caused issue #328: the re-exec
    /// would `jcode --resume <bogus-id>` and crash with "No session found
    /// matching ..." after an auto-update, because the version-mismatch defer
    /// path returns before `remote_session_id` is ever assigned.
    pub(super) fn reload_handoff_session_id(&self) -> String {
        self.remote_session_id
            .clone()
            .or_else(|| self.pending_reload_session_id.clone())
            .or_else(|| self.resume_session_id.clone())
            .unwrap_or_else(|| {
                let fabricated = crate::id::new_id("ses");
                crate::logging::warn(&format!(
                    "Reload handoff has no known session id (remote_session_id, pending reload id, and resume target all empty); fabricating {} for re-exec",
                    fabricated
                ));
                fabricated
            })
    }

    pub fn runtime_mode(&self) -> AppRuntimeMode {
        self.runtime_mode
    }

    pub fn is_remote_client(&self) -> bool {
        self.runtime_mode == AppRuntimeMode::RemoteClient
    }

    pub fn is_replay_runtime(&self) -> bool {
        self.runtime_mode == AppRuntimeMode::Replay
    }

    pub(crate) fn uses_server_or_replay_metadata(&self) -> bool {
        matches!(
            self.runtime_mode,
            AppRuntimeMode::RemoteClient | AppRuntimeMode::Replay
        )
    }

    /// Check if the selected reload candidate is newer than startup.
    /// Candidate selection matches `/reload` so the `cli↑` badge and reload target stay aligned.
    pub(super) fn has_newer_binary(&self) -> bool {
        let Some(startup_mtime) = self.client_binary_mtime else {
            return false;
        };

        let is_selfdev_session = if self.is_remote {
            self.remote_is_canary.unwrap_or(self.session.is_canary)
        } else {
            self.session.is_canary
        };

        let Some((candidate, _label)) =
            crate::build::preferred_reload_candidate(is_selfdev_session)
        else {
            return false;
        };

        // The candidate may be a channel symlink to a release wrapper script;
        // compare the payload that actually runs (`client_binary_mtime` is the
        // running payload's mtime). Comparing the wrapper's mtime reported a
        // phantom "newer client" forever after release installs whose wrapper
        // was written after the payload, re-execing the client in a loop.
        std::fs::metadata(crate::build::resolve_binary_payload(&candidate))
            .ok()
            .and_then(|m| m.modified().ok())
            .is_some_and(|mtime| mtime > startup_mtime)
    }

    /// Event-driven hot reload for every client kind (local, attached, `--ssh`).
    /// Triggered by `binary_watch` when a build is published. Waits for an idle
    /// moment (no turn in flight, not mid-typing) and re-execs onto the newer
    /// binary with input preserved. Deferred attempts re-arm and retry on tick.
    pub(super) fn maybe_hot_reload_onto_new_binary(&mut self) -> bool {
        super::binary_watch::ensure_started();
        if !super::binary_watch::take_pending() {
            return false;
        }
        if self.is_replay_runtime() || self.reload_requested.is_some() || self.should_quit {
            return false;
        }
        const TYPING_QUIET: std::time::Duration = std::time::Duration::from_millis(1200);
        let typing = self
            .last_user_interaction
            .is_some_and(|at| at.elapsed() < TYPING_QUIET);
        if self.is_processing || typing {
            super::binary_watch::rearm();
            return false;
        }
        if !self.has_newer_binary() {
            return false;
        }
        let session_id = if self.is_remote {
            self.reload_handoff_session_id()
        } else {
            self.session.provider_session_id = self.provider_session_id.clone();
            self.session
                .set_status(crate::session::SessionStatus::Reloaded);
            if let Err(error) = self.session.save() {
                crate::logging::warn(&format!(
                    "Failed to save session during TUI lifecycle: {error}"
                ));
            }
            self.session.id.clone()
        };
        self.append_reload_message("Newer jcode build published; hot reloading client...");
        self.save_input_for_reload(&session_id);
        self.reload_requested = Some(session_id);
        self.should_quit = true;
        true
    }

    /// After an in-process server reload (e.g. `self-dev build-reload`), the
    /// server PID is unchanged and connected clients never disconnect, so they
    /// keep running their old binary and client-side changes never take effect.
    /// When this is a self-dev session, a newer client binary is on disk, and the
    /// client is idle, re-exec onto the new binary so TUI-side changes apply too.
    /// Returns true when a client reload was requested.
    pub(super) fn maybe_self_reload_after_server_reload(&mut self) -> bool {
        if !self.is_remote {
            return false;
        }
        let is_selfdev_session = self.remote_is_canary.unwrap_or(self.session.is_canary);
        if !is_selfdev_session {
            return false;
        }
        // Never interrupt an in-flight turn; the reconnect path will catch it later.
        if self.is_processing {
            return false;
        }
        if !self.has_newer_binary() {
            return false;
        }
        let session_id = self.reload_handoff_session_id();
        self.append_reload_message(
            "Server reloaded onto a newer build; reloading client binary to match...",
        );
        self.save_input_for_reload(&session_id);
        self.reload_requested = Some(session_id);
        self.should_quit = true;
        true
    }
}

/// Normalize provider labels to the credential family that can unblock a turn.
fn credential_family(provider: &str) -> String {
    let normalized = provider.trim().to_ascii_lowercase();
    // Login labels vary ("claude", "claude-api", "Anthropic API").
    if normalized.starts_with("anthropic") || normalized.starts_with("claude") {
        return "anthropic".to_string();
    }
    match normalized.as_str() {
        "openai" | "openai-api" | "openai-oauth" | "openai api" | "codex" | "chatgpt" => {
            "openai".to_string()
        }
        _ => normalized,
    }
}

/// Whether a credential change for `changed` can unblock a turn held on
/// `held`. An unscoped change (`None` or a catch-all such as an auto-import)
/// applies to every provider, as does a change when the held provider is
/// unknown.
pub(super) fn credential_change_applies_to(changed: Option<&str>, held: Option<&str>) -> bool {
    let (Some(changed), Some(held)) = (changed, held) else {
        return true;
    };
    let changed = credential_family(changed);
    if changed.is_empty() || matches!(changed.as_str(), "all" | "auth" | "auto-import") {
        return true;
    }
    let held = credential_family(held);
    // Only Claude and OpenAI names are reliably comparable. Other ids (e.g. an
    // OpenAI-compatible profile id vs its "OpenRouter" slot name) may not
    // match textually, so keep releasing for them rather than strand a hold.
    let known = |family: &str| matches!(family, "anthropic" | "openai");
    changed == held || (!known(&changed) && !known(&held))
}

#[cfg(test)]
mod credential_scope_tests {
    use super::credential_change_applies_to as applies;

    #[test]
    fn credentials_changed_scope_matches_provider_families() {
        assert!(applies(None, Some("Claude")));
        assert!(applies(Some("anthropic"), None));
        assert!(applies(Some("anthropic"), Some("Claude")));
        assert!(applies(Some("Anthropic API"), Some("claude")));
        assert!(applies(Some("claude-api"), Some("anthropic")));
        assert!(applies(Some("openai-api"), Some("OpenAI")));
        assert!(applies(Some("auto-import"), Some("Claude")));
        assert!(!applies(Some("openai"), Some("Claude")));
        assert!(!applies(Some("claude"), Some("OpenAI")));
        assert!(!applies(Some("gemini"), Some("Claude")));
        assert!(!applies(Some("anthropic"), Some("OpenRouter")));
        // Unknown ids are not reliably comparable, so they still release.
        assert!(applies(Some("deepseek"), Some("OpenRouter")));
    }
}
