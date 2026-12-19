// Purpose: Edit the selected profile's sources and submit the draft to the connected server.
// Invariants: Preserve the parent picker on cancel and block duplicate submissions while awaiting acknowledgement.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/agent_profiles/sources.rs
// ├── crates/jcode-tui/src/tui/app.rs
// ├── crates/jcode-tui/src/tui/app/agent_profiles.rs
// ├── crates/jcode-tui/src/tui/app/agent_profiles/state.rs
// ├── crates/jcode-tui/src/tui/app/conversation_state/notices.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive/keys.rs
// ├── crates/jcode-tui/src/tui/backend.rs
// ├── crates/jcode-tui/src/tui/inline_picker.rs
// ├── external: anyhow [runtime]
// ├── external: crossterm [runtime]
// └── external: serde_json [runtime]
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/app/agent_profiles/sources.rs
// ├── crates/jcode-tui/src/tui/app/agent_profiles.rs
// ├── crates/jcode-tui/src/tui/app/remote/key_handling/key_events/overlays.rs
// └── crates/jcode-tui/src/tui/app/remote/server_events/control_replies.rs
use super::*;
use crossterm::event::{KeyCode, KeyModifiers};

impl App {
    pub(in crate::tui::app) fn open_agent_profile_sources(&mut self, name: String) {
        let Some(mut sources) = self.agent_profile_ui.sources.clone() else {
            self.fail_agent_profile_list("The server returned an incompatible instruction-profile list; source-selection support requires a server upgrade.");
            return;
        };
        let editing_current = self.agent_profile_ui.current.as_deref() == Some(name.as_str());
        if !editing_current {
            for source in &mut sources {
                source.included = false;
            }
        } else {
            for source in &mut sources {
                source.saved_snapshot = source.included;
            }
        }
        let Some(parent) = self.inline_interactive_state.take() else {
            return;
        };
        self.agent_profile_ui.draft = Some(ProfileDraft {
            name,
            editing_current,
            sources,
            parent,
            error: None,
        });
        self.refresh_agent_profile_sources(None);
    }

    fn refresh_agent_profile_sources(&mut self, selected: Option<usize>) {
        let Some(draft) = &self.agent_profile_ui.draft else {
            return;
        };
        let mut entries = Vec::new();
        for source in &draft.sources {
            entries.push(profile_entry(
                format!(
                    "[{}] {}",
                    if source.included { "x" } else { " " },
                    source.label
                ),
                PickerAction::AgentProfileSource(source.id.clone()),
                false,
                source.available || source.saved_snapshot,
                &format!(
                    "{} · {}{}",
                    source.path.as_deref().unwrap_or(&source.kind),
                    if source.included { "ON" } else { "OFF" },
                    if !source.available && source.included {
                        " · saved snapshot, file unavailable"
                    } else if !source.available {
                        " · unavailable"
                    } else {
                        ""
                    }
                ),
            ));
        }
        let apply_index = entries.len();
        entries.push(profile_entry(
            "Apply".into(),
            PickerAction::AgentProfileApply(draft.name.clone()),
            false,
            true,
            draft.error.as_deref().unwrap_or(""),
        ));
        entries[apply_index].options[0].provider = self.agent_profile_ui.notice.clone();
        entries.push(profile_entry(
            "Cancel".into(),
            PickerAction::AgentProfileCancel,
            false,
            true,
            "Discard this draft; no instructions changed",
        ));
        self.set_agent_profile_entries(entries);
        if let Some(picker) = self.inline_interactive_state.as_mut() {
            picker.selected = selected
                .unwrap_or(apply_index)
                .min(picker.entries.len() - 1);
        }
    }

    fn cancel_agent_profile_sources(&mut self) {
        if let Some(draft) = self.agent_profile_ui.draft.take() {
            self.inline_interactive_state = Some(draft.parent);
        }
    }

    fn agent_profile_sources_error(&mut self, message: String) {
        self.agent_profile_ui.apply_request_id = None;
        if let Some(draft) = self.agent_profile_ui.draft.as_mut() {
            draft.error = Some(message);
            let selected = self
                .inline_interactive_state
                .as_ref()
                .map(|picker| picker.selected);
            self.refresh_agent_profile_sources(selected);
        }
    }

    pub(in crate::tui::app) fn settle_agent_profile_apply(
        &mut self,
        id: u64,
        error: Option<&str>,
    ) -> bool {
        if self.agent_profile_ui.apply_request_id != Some(id) {
            return false;
        }
        self.agent_profile_request_ids.remove(&id);
        if let Some(error) = error {
            self.agent_profile_sources_error(error.to_owned());
        } else {
            self.agent_profile_ui = Default::default();
            self.inline_interactive_state = None;
        }
        true
    }

    pub(in crate::tui::app) async fn handle_agent_profile_sources_key(
        &mut self,
        code: KeyCode,
        modifiers: KeyModifiers,
        remote: &mut RemoteConnection,
    ) -> anyhow::Result<()> {
        if self.agent_profile_ui.apply_request_id.is_some() {
            return Ok(());
        }
        let action = self
            .inline_interactive_state
            .as_ref()
            .and_then(|picker| picker.selected_entry())
            .map(|entry| entry.action.clone());
        match code {
            KeyCode::Esc => self.cancel_agent_profile_sources(),
            KeyCode::Enter | KeyCode::Char(' ') => match action {
                Some(PickerAction::AgentProfileCancel) if code == KeyCode::Enter => {
                    self.cancel_agent_profile_sources();
                }
                Some(PickerAction::AgentProfileSource(id)) => {
                    if let Some(source) =
                        self.agent_profile_ui.draft.as_mut().and_then(|draft| {
                            draft.sources.iter_mut().find(|source| source.id == id)
                        })
                        && (source.available || source.saved_snapshot)
                    {
                        source.included = !source.included;
                    }
                    let selected = self
                        .inline_interactive_state
                        .as_ref()
                        .map(|picker| picker.selected);
                    self.refresh_agent_profile_sources(selected);
                }
                Some(PickerAction::AgentProfileApply(_)) if code == KeyCode::Enter => {
                    let Some(draft) = self.agent_profile_ui.draft.as_ref() else {
                        return Ok(());
                    };
                    let ids: Vec<&str> = draft
                        .sources
                        .iter()
                        .filter(|source| source.included)
                        .map(|source| source.id.as_str())
                        .collect();
                    let json = serde_json::to_string(&ids)?;
                    let args = if draft.editing_current {
                        vec!["--sources".into(), draft.name.clone(), json]
                    } else {
                        vec!["--select".into(), draft.name.clone(), json]
                    };
                    match remote.runtime_command("agent", args).await {
                        Ok(id) => {
                            self.agent_profile_request_ids.insert(id);
                            self.agent_profile_ui.apply_request_id = Some(id);
                            if let Some(draft) = self.agent_profile_ui.draft.as_mut() {
                                draft.error = Some("Applying instruction sources…".into());
                            }
                            let selected = self
                                .inline_interactive_state
                                .as_ref()
                                .map(|picker| picker.selected);
                            self.refresh_agent_profile_sources(selected);
                        }
                        Err(error) => self.agent_profile_sources_error(format!(
                            "Failed to reach the jcode server: {error}"
                        )),
                    }
                }
                _ => {}
            },
            KeyCode::Tab
            | KeyCode::BackTab
            | KeyCode::Up
            | KeyCode::Down
            | KeyCode::Home
            | KeyCode::End
            | KeyCode::PageUp
            | KeyCode::PageDown => {
                let navigation = match code {
                    KeyCode::Tab => KeyCode::Down,
                    KeyCode::BackTab => KeyCode::Up,
                    code => code,
                };
                self.handle_inline_interactive_key(navigation, KeyModifiers::empty())?;
            }
            _ if modifiers.contains(KeyModifiers::CONTROL) => {
                self.set_status_notice(
                    "Instruction sources are session-only; Apply or Cancel this draft",
                );
            }
            _ => {}
        }
        Ok(())
    }
}
