// Purpose: Offer F2 local continuation of a hosted session and hand this window's draft to the replacement client.
// Invariants: Only the replacement client reads the draft. A pending turn, retry or queued input blocks the switch, and one window holds the reservation.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/serverless_recovery.rs
// ├── crates/jcode-app-core/src/agent.rs
// ├── crates/jcode-app-core/src/network_retry/classification.rs
// ├── crates/jcode-app-core/src/serverless_client/in_flight.rs
// ├── crates/jcode-base/src/prompt/sections.rs
// ├── crates/jcode-base/src/session/record.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-logging/src/sink.rs
// ├── crates/jcode-provider-core/src/account_routing.rs
// ├── crates/jcode-provider-core/src/auth_mode.rs
// ├── crates/jcode-provider-core/src/selection/identity.rs
// ├── crates/jcode-serverless/src/gateway.rs
// ├── crates/jcode-storage/src/lib.rs
// ├── crates/jcode-storage/src/persistence.rs
// ├── crates/jcode-tui-messages/src/message.rs
// ├── crates/jcode-tui/src/tui/app.rs
// ├── crates/jcode-tui/src/tui/app/cache_fingerprints.rs
// ├── crates/jcode-tui/src/tui/app/commands_cloud/handoff.rs
// ├── crates/jcode-tui/src/tui/app/conversation_state/notices.rs
// ├── crates/jcode-tui/src/tui/app/input.rs
// ├── crates/jcode-tui/src/tui/app/input/auto_poke.rs
// ├── crates/jcode-tui/src/tui/app/input/redraw.rs
// ├── crates/jcode-tui/src/tui/app/input_images.rs
// ├── crates/jcode-tui/src/tui/app/input_images/draft_types.rs
// ├── crates/jcode-tui/src/tui/app/navigation/chat.rs
// ├── crates/jcode-tui/src/tui/app/retry_policy.rs
// ├── crates/jcode-tui/src/tui/app/serverless_recovery/continuation.rs
// ├── crates/jcode-tui/src/tui/app/serverless_serving.rs
// ├── crates/jcode-tui/src/tui/app/state_ui.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_messages.rs
// ├── crates/jcode-tui/src/tui/connection.rs
// ├── external: anyhow [runtime]
// ├── external: crossterm [runtime]
// ├── external: serde [runtime]
// └── external: std [runtime]
//! F2 continues a saved conversation, never a potentially committed request.
//! Only the replacement client reads this window's draft. Neither ordinary
//! reloads nor another window attaching to the same session may submit it.

use super::*;
use crate::serverless_client::HostedTurnKey;
use serde::{Deserialize, Serialize};

mod continuation;

#[derive(Serialize, Deserialize)]
pub(super) struct Target {
    session: String,
    key: HostedTurnKey,
    prompt: Option<u64>,
    restored_input: Option<u64>,
    model: Option<String>,
    method: Option<String>,
}

pub(super) enum LocalResume {
    Offered(Target),
    Blocked(String, &'static str),
    AwaitingHistory(Target, std::fs::File),
    Ready(Target, std::fs::File),
    Running {
        session: String,
        _reservation: std::fs::File,
    },
    // Suppress delayed was_interrupted / reload directives from this same
    // bootstrap. An actual Reloading event starts a new recovery generation.
    Settled(String),
}

#[derive(Serialize, Deserialize)]
struct Draft {
    target: Target,
    input: String,
    cursor: usize,
    images: Vec<(String, String)>,
    /// Only owned spans claim an image (fork 44a05e5f73); old files have none.
    #[serde(default)]
    image_markers: super::input_images::InputImageMarkers,
}

fn draft_path(session: &str, owner: u32) -> Result<PathBuf> {
    anyhow::ensure!(crate::serverless::gateway::valid_session_id(session));
    Ok(crate::storage::jcode_dir()?.join(format!("local-resume-{owner}-{session}.json")))
}

fn prompt_identity(text: &str) -> u64 {
    stable_hash_str(
        text.trim_end_matches(crate::prompt::SWARM_USER_MESSAGE_REMINDER)
            .trim(),
    )
}

impl Target {
    fn matches_saved_method(&self, saved: Option<&str>) -> bool {
        use jcode_provider_core::AuthRoute;
        let Some(expected) = self.method.as_deref() else {
            return true;
        };
        let Some(saved) = saved else {
            return false;
        };
        if expected == saved {
            return true;
        }
        // A named pin is provider-specific and case-sensitive. An unpinned
        // OAuth route can become more specific when the daemon saves it.
        let saved_base = match saved.split_once('@') {
            Some((base, _)) if jcode_provider_core::oauth_account_label(saved).is_some() => base,
            Some(_) => return false,
            None => saved,
        };
        AuthRoute::parse_explicit_credential_prefix(expected).is_some_and(|route| {
            AuthRoute::parse_explicit_credential_prefix(saved_base) == Some(route)
        })
    }

    fn matches_model(&self, model: &str) -> bool {
        self.model.as_deref().is_none_or(|saved| {
            saved == model || saved.strip_suffix(model).is_some_and(|p| p.ends_with(':'))
        })
    }

    fn matches_route(&self, app: &App, provider: &str, model: &str) -> bool {
        if provider.is_empty()
            || model.is_empty()
            || provider.to_ascii_lowercase().contains("serverless")
            || !self.matches_model(model)
            || crate::tui::serverless_runtime_label().is_some()
            || crate::tui::is_ssh_remote()
        {
            return false;
        }
        let Some(method) = self.method.as_deref() else {
            return true;
        };
        if let Some(label) = jcode_provider_core::oauth_account_label(method)
            && app.remote_provider_oauth_account_label.as_deref() != Some(label)
        {
            return false;
        }
        let base = method.split('@').next().unwrap_or(method);
        if let Some(route) = jcode_provider_core::AuthRoute::parse_explicit_credential_prefix(base)
        {
            return Some(route.resolved_credential()) == app.remote_resolved_credential
                && jcode_provider_core::parse_provider_hint(provider)
                    == Some(route.active_provider());
        }
        jcode_provider_core::parse_provider_hint(base).is_none_or(|expected| {
            jcode_provider_core::parse_provider_hint(provider) == Some(expected)
                || provider.eq_ignore_ascii_case(jcode_provider_core::provider_label(expected))
        })
    }
}

impl App {
    fn composer_fingerprint(&self) -> u64 {
        use std::hash::{Hash, Hasher};
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        self.input.hash(&mut hasher);
        self.pending_images.hash(&mut hasher);
        hasher.finish()
    }

    fn hosted_window(&self) -> bool {
        self.is_remote
            && !self.is_replay
            && !crate::tui::is_ssh_remote()
            && self.is_serverless_session()
    }

    fn local_resume_blocker(&self) -> Option<&'static str> {
        if self.should_quit
            || self.cloud_handoff_blocks_work()
            || self.pending_server_reload
            || self.cloud_recovery_context.is_some()
        {
            Some("Another session switch or reload is in progress.")
        } else if self.is_processing
            || self.current_message_id.is_some()
            || self.remote_turn_fence.diagnostic_identity().is_some()
            || self.remote_resume_activity.is_some()
        {
            Some("A turn is still running. Wait for it to finish before switching.")
        } else if self.rate_limit_pending_message.is_some()
            || self.rate_limit_reset.is_some()
            || self.pending_provider_failover.is_some()
            || self.pending_automatic_failover_route.is_some()
            || self.pending_automatic_failover_request_id.is_some()
            || self.pending_fallback_resend.is_some()
            || self.remote_model_switch_in_flight
            || self.pending_route_selection.is_some()
        {
            Some("A retry or model switch is pending. Wait for it or cancel it first.")
        } else if self.has_queued_followups()
            || !self.queued_commands.is_empty()
            || !self.pending_soft_interrupts.is_empty()
            || !self.pending_soft_interrupt_requests.is_empty()
            || self.pending_prompt_before_history.is_some()
            || self.pending_prompt_after_model_switch.is_some()
            || self.submit_input_on_startup
        {
            Some("There is queued input. Let it finish or recall it before switching.")
        } else {
            None
        }
    }

    pub(super) fn local_resume_target(&self, error: &str) -> Option<Target> {
        if !self.hosted_window()
            || crate::network_retry::is_cyber_policy_error(error)
            || error.contains("session already has an active turn")
            || error.contains("session already owned or unavailable")
        {
            return None;
        }
        let session = self
            .remote_session_id
            .as_deref()
            .filter(|id| crate::serverless::gateway::valid_session_id(id))?;
        let prompt = match self.rate_limit_pending_message.as_ref() {
            // An attachment-only failure must not target an earlier question.
            Some(p) if !p.is_system => (!p.content.trim().is_empty()).then_some(p.content.as_str()),
            _ => self
                .display_messages()
                .iter()
                .rev()
                .find(|m| m.effective_role() == "user" || m.is_jarvis_user())
                .map(|m| m.content.as_str()),
        };
        Some(Target {
            session: session.to_owned(),
            key: HostedTurnKey::for_session(session),
            prompt: prompt.map(prompt_identity),
            restored_input: None,
            model: self.remote_provider_model.clone(),
            method: self.session.route_api_method.clone(),
        })
    }

    pub(super) fn expire_local_resume_offer(&mut self) {
        if matches!(self.local_resume, Some(LocalResume::Offered(_))) {
            self.local_resume = None;
        }
    }

    pub(super) fn offer_local_resume(
        &mut self,
        mut target: Target,
        composer_was_empty: bool,
    ) -> bool {
        if self.local_resume_blocker().is_some() || self.local_resume.is_some() {
            return false;
        }
        // Only an input restored by this error is a candidate for withdrawal.
        // A private draft can have exactly the same text as the failed turn.
        if composer_was_empty && !self.input.is_empty() {
            target.restored_input = Some(self.composer_fingerprint());
        }
        self.local_resume = Some(LocalResume::Offered(target));
        self.push_display_message(DisplayMessage::system(
            "↪ Press F2 to switch this session to local execution and continue the unfinished work. Your draft won't be sent.",
        ));
        true
    }

    fn local_resume_notice(&mut self, text: impl Into<String>, error: bool) {
        let text = text.into();
        self.set_status_notice(text.clone());
        self.push_display_message(if error {
            DisplayMessage::error(text)
        } else {
            DisplayMessage::system(text)
        });
        self.follow_chat_bottom();
        self.request_full_redraw();
    }

    pub(super) fn handle_local_resume_key(
        &mut self,
        code: KeyCode,
        modifiers: KeyModifiers,
    ) -> bool {
        if code != KeyCode::F(2) || !modifiers.is_empty() || !self.hosted_window() {
            return false;
        }
        if let Some(reason) = self.local_resume_blocker() {
            self.local_resume_notice(format!("F2: Stayed on serverless. {reason}"), true);
            return true;
        }
        // Repair marker spans before `target` borrows the offer.
        self.ensure_input_image_markers();
        let Some(LocalResume::Offered(target)) = &self.local_resume else {
            self.local_resume_notice("F2: No failed turn to resume in this session.", true);
            return true;
        };
        let id = &target.session;
        if self.remote_session_id.as_ref() != Some(id) {
            self.expire_local_resume_offer();
            self.local_resume_notice("F2: The session changed. Nothing was sent.", true);
            return true;
        }
        let _reservation = match target.key.reserve_local_resume() {
            Ok(guard) => guard,
            Err(std::fs::TryLockError::WouldBlock) => {
                self.local_resume_notice(
                    "F2: Another window is working on this session. Wait before switching.",
                    true,
                );
                return true;
            }
            Err(_) => {
                self.local_resume_notice(
                    "F2: Could not verify session ownership. Stayed on serverless.",
                    true,
                );
                return true;
            }
        };
        // Check the snapshot AND journal before dropping the hosted connection.
        // The old daemon can checkpoint its own copy on EOF, masking a newer
        // request or prior continuation by the time local History arrives.
        let saved = match Session::load_for_remote_startup(id) {
            Ok(saved) if saved.id == *id => saved,
            result => {
                if let Err(err) = result {
                    crate::logging::warn(&format!(
                        "F2: Cannot load local session for resume: {err}"
                    ));
                }
                self.local_resume_notice("F2: No matching local session saved yet. Stayed on serverless. Try F2 again after the session saves.", true);
                return true;
            }
        };
        let prompt = crate::agent::Agent::local_resume_prompt(&saved.messages).map(prompt_identity);
        if prompt.is_none() || prompt != target.prompt {
            self.expire_local_resume_offer();
            self.local_resume_notice(
                "F2: Stayed on serverless. The latest saved request is missing or changed, or was already continued. Nothing was sent.",
                true,
            );
            return true;
        }
        let saved_method = saved.route_api_method.or(saved.provider_key);
        if self.remote_provider_model != target.model
            || saved
                .model
                .as_deref()
                .is_some_and(|model| !target.matches_model(model))
            || self.session.route_api_method != target.method
            || !target.matches_saved_method(saved_method.as_deref())
        {
            self.expire_local_resume_offer();
            self.local_resume_notice(
                "F2: The model or account changed since this turn failed. Nothing was sent.",
                true,
            );
            return true;
        }
        let expanded = input::expand_paste_placeholders(self, &self.input);
        let (input, image_markers) = if expanded == self.input {
            (expanded, self.input_image_markers.clone())
        } else {
            // Expansion moves the spans: save transport text; restore appends owned markers.
            let text = self.input_without_owned_image_markers();
            (
                input::expand_paste_placeholders(self, &text),
                Default::default(),
            )
        };
        let draft = Draft {
            target: Target {
                session: id.clone(),
                key: target.key,
                prompt: target.prompt,
                restored_input: target.restored_input,
                model: saved.model.or_else(|| target.model.clone()),
                method: saved_method,
            },
            cursor: if input == self.input {
                self.cursor_pos
            } else {
                input.len()
            },
            input,
            images: self.pending_images.clone(),
            image_markers,
        };
        if let Err(error) = draft_path(id, std::process::id())
            .and_then(|path| crate::storage::write_json_secret(&path, &draft))
        {
            self.local_resume_notice(
                format!("F2: Stayed on serverless. Could not save the draft: {error}"),
                true,
            );
            return true;
        }
        self.restart_local_requested = Some(id.clone());
        self.local_resume = None;
        self.clear_pending_fallback_offer();
        self.local_resume_notice(
            "Switching to local execution. Restoring this session and checking the saved work…",
            false,
        );
        self.should_quit = true;
        true
    }

    pub(super) fn restore_local_resume(&mut self, session: &str, owner: u32) {
        self.session.runtime = None;
        if self.session.provider_key.as_deref() == Some("serverless") {
            self.session.provider_key = None;
        }
        let read = || -> Result<Draft> {
            let path = draft_path(session, owner)?;
            let draft: Draft = crate::storage::read_json(&path)?;
            anyhow::ensure!(
                draft.target.session == session && draft.input.is_char_boundary(draft.cursor)
            );
            // The draft is already read. A leftover file must not cost the user its text.
            if let Err(error) = std::fs::remove_file(&path) {
                crate::logging::warn(&format!("Could not delete the local resume draft: {error}"));
            }
            Ok(draft)
        };
        let Ok(draft) = read() else {
            self.block_local_resume(
                session,
                "Local resume stopped: could not restore this window's draft. Nothing was sent.",
            );
            return;
        };
        self.input = draft.input;
        self.cursor_pos = draft.cursor;
        self.pending_images = draft.images;
        self.input_image_markers = draft.image_markers;
        self.ensure_input_image_markers();
        // The first lock did not survive exec. Compete for the same endpoint
        // again before subscribing. Keep ownership through local completion.
        let Ok(guard) = draft.target.key.reserve_local_resume() else {
            self.block_local_resume(session, "Local continuation stopped: could not reserve this session. Check other windows. Nothing was sent.");
            return;
        };
        self.local_resume = Some(LocalResume::AwaitingHistory(draft.target, guard));
        self.local_resume_notice(
            "Switching to local execution. Waiting for the saved conversation and model…",
            false,
        );
    }

    fn block_local_resume(&mut self, session: &str, reason: &'static str) {
        self.local_resume = Some(LocalResume::Blocked(session.to_owned(), reason));
        self.local_resume_notice(reason, true);
    }

    pub(super) fn awaiting_local_history(&self) -> bool {
        matches!(
            self.local_resume,
            Some(LocalResume::AwaitingHistory(..) | LocalResume::Blocked(..))
        )
    }
}
