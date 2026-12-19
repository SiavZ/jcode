// Purpose: Handle swarm navigation, shortcut selection and agent terminal launches.
// Invariants: Leave ordinary typing untouched and preserve the connected daemon socket only for local launches.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/tui_state_panel.rs
// ├── crates/jcode-app-core/src/server/socket.rs
// ├── crates/jcode-app-core/src/session_launch.rs
// ├── crates/jcode-base/src/session.rs
// ├── crates/jcode-base/src/session/persistence/load.rs
// ├── crates/jcode-base/src/terminal_launch.rs
// ├── crates/jcode-env/src/lib.rs
// ├── crates/jcode-logging/src/events.rs
// ├── crates/jcode-terminal-launch/src/command.rs
// ├── crates/jcode-tui/src/tui/app.rs
// ├── crates/jcode-tui/src/tui/app/conversation_state/notices.rs
// ├── crates/jcode-tui/src/tui/app/helpers/launch.rs
// ├── crates/jcode-tui/src/tui/app/swarm_navigation/actions.rs
// ├── crates/jcode-tui/src/tui/app/swarm_terminal_command.rs
// ├── crates/jcode-tui/src/tui/app/tui_state.rs
// ├── crates/jcode-tui/src/tui/connection.rs
// ├── crates/jcode-tui/src/tui/info_widget_swarm_gallery.rs
// ├── crates/jcode-tui/src/tui/keybind.rs
// ├── crates/jcode-tui/src/tui/keybind/toggles.rs
// ├── crates/jcode-tui/src/tui/render_state.rs
// ├── external: anyhow [runtime]
// └── external: crossterm [runtime]
use super::*;
use crate::tui::TuiState as _;

/// The two Alt+N swarm views.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SwarmPanelView {
    Chat,
    FullPage,
}

impl App {
    /// Cycle chat → full live swarm page → chat.
    pub(crate) fn cycle_swarm_panel_view(&mut self) -> SwarmPanelView {
        if !self.inline_swarm_gallery_active() {
            self.swarm_panel_focused = false;
            self.swarm_panel_full_page = false;
            return SwarmPanelView::Chat;
        }

        let next = if self.swarm_panel_full_page {
            SwarmPanelView::Chat
        } else {
            SwarmPanelView::FullPage
        };
        match next {
            SwarmPanelView::Chat => {
                self.swarm_panel_focused = false;
                self.swarm_panel_full_page = false;
            }
            SwarmPanelView::FullPage => {
                self.swarm_panel_focused = true;
                self.swarm_panel_full_page = true;
            }
        }
        if next != SwarmPanelView::Chat {
            let count = self.inline_swarm_members().len();
            self.swarm_panel_selected = self.swarm_panel_selected.min(count.saturating_sub(1));
        }
        next
    }

    #[allow(dead_code)]
    pub(crate) fn set_swarm_panel_focus(&mut self, focused: bool) {
        self.swarm_panel_focused = focused && self.inline_swarm_gallery_active();
        self.swarm_panel_full_page = false;
    }

    /// Move the swarm panel selection by `delta` (e.g. +1 for next, -1 for
    /// previous), saturating at the ends.
    pub(crate) fn move_swarm_panel_selection(&mut self, delta: isize) {
        let count = self.inline_swarm_members().len();
        if count == 0 {
            return;
        }
        let cur = self.swarm_panel_selected.min(count - 1) as isize;
        let next = (cur + delta).clamp(0, count as isize - 1);
        self.swarm_panel_selected = next as usize;
    }

    /// Handle a key while the swarm panel is focused. Returns true if the key was
    /// consumed.
    ///
    /// Only Esc and Alt-chords are captured (see [`swarm_panel_action_for_key`]):
    /// the panel is an overlay, not a modal, so plain typing keeps flowing to
    /// the chat input while it is focused.
    pub(crate) fn handle_swarm_panel_key(
        &mut self,
        code: crossterm::event::KeyCode,
        modifiers: crossterm::event::KeyModifiers,
    ) -> bool {
        if !self.swarm_panel_focused || !self.inline_swarm_gallery_active() {
            return false;
        }
        match swarm_panel_action_for_key(code, modifiers) {
            Some(SwarmPanelAction::SelectNext) => {
                self.move_swarm_panel_selection(1);
                true
            }
            Some(SwarmPanelAction::SelectPrev) => {
                self.move_swarm_panel_selection(-1);
                true
            }
            Some(SwarmPanelAction::Enter) => {
                self.enter_selected_swarm_agent();
                true
            }
            Some(SwarmPanelAction::ReturnToParent) => {
                self.return_to_swarm_parent();
                true
            }
            Some(SwarmPanelAction::PopOut) => {
                self.pop_out_selected_swarm_agent();
                true
            }
            Some(SwarmPanelAction::OpenPrompt) => {
                super::super::commands::handle_swarm_prompt_command(self, "/swarm-prompt");
                true
            }
            Some(SwarmPanelAction::Exit) => {
                self.swarm_panel_focused = false;
                self.swarm_panel_full_page = false;
                true
            }
            None => false,
        }
    }

    pub(crate) fn handle_swarm_agent_shortcut(
        &mut self,
        code: crossterm::event::KeyCode,
        modifiers: crossterm::event::KeyModifiers,
    ) -> bool {
        if code == crossterm::event::KeyCode::Char('p')
            && modifiers == crossterm::event::KeyModifiers::ALT
        {
            self.pop_out_all_swarm_agents();
            return true;
        }
        let Some(index) = swarm_agent_shortcut_index(code, modifiers) else {
            return false;
        };
        if index >= self.inline_swarm_members().len() {
            return false;
        }
        self.swarm_panel_selected = index;
        self.pop_out_selected_swarm_agent();
        true
    }

    /// Open only this session's managed subtree, not repository-wide peers.
    pub(crate) fn pop_out_all_swarm_agents(&mut self) {
        let members = self.inline_swarm_members();
        let order = crate::tui::info_widget::swarm_gallery::members_display_order(&members);
        if order.is_empty() {
            self.set_status_notice("No swarm workers to open");
            return;
        }
        let mut opened = 0;
        let mut failures = Vec::new();
        for session_id in order {
            match open_swarm_agent_window(&session_id, crate::tui::is_ssh_remote()) {
                Ok(true) => opened += 1,
                Ok(false) => failures.push(format!("{session_id}: no terminal emulator found")),
                Err(error) => failures.push(format!("{session_id}: {error}")),
            }
        }
        if failures.is_empty() {
            self.set_status_notice(format!("Opened {opened} swarm workers in new windows"));
        } else {
            self.set_status_notice(format!(
                "Opened {opened} swarm workers, {} failed: {}",
                failures.len(),
                failures.join(", ")
            ));
        }
    }

    pub(in crate::tui::app) fn swarm_agent_shortcut_digit(&self, session_id: &str) -> Option<u8> {
        let members = self.inline_swarm_members();
        let order = crate::tui::info_widget::swarm_gallery::members_display_order(&members);
        let index = order.iter().position(|id| id == session_id)?;
        (index < 10).then_some(((index + 1) % 10) as u8)
    }

    /// Open the currently selected swarm agent's session in a new terminal
    /// window (pop-out), reusing the resume-in-new-terminal launcher.
    pub(crate) fn pop_out_selected_swarm_agent(&mut self) {
        self.pop_out_selected_swarm_agent_with_launcher(|exe, session_id, cwd, context| {
            spawn_swarm_agent_window(exe, session_id, cwd, context, crate::tui::is_ssh_remote())
        });
    }

    pub(super) fn pop_out_selected_swarm_agent_with_launcher(
        &mut self,
        launcher: impl FnMut(
            &std::path::Path,
            &str,
            &std::path::Path,
            &jcode_app_core::session_launch::SessionSpawnContext,
        ) -> anyhow::Result<bool>,
    ) {
        let members = self.inline_swarm_members();
        if members.is_empty() {
            self.set_status_notice("No swarm agents to open");
            return;
        }
        let order = crate::tui::info_widget::swarm_gallery::members_display_order(&members);
        let idx = self.swarm_panel_selected.min(order.len().saturating_sub(1));
        let Some(session_id) = order.get(idx).cloned() else {
            self.set_status_notice("No swarm agent selected");
            return;
        };
        let label = members
            .iter()
            .find(|m| m.session_id == session_id)
            .and_then(|m| m.friendly_name.clone())
            .unwrap_or_else(|| session_id.chars().take(8).collect());

        match open_swarm_agent_window_with_launcher(
            &session_id,
            crate::tui::is_ssh_remote(),
            launcher,
        ) {
            Ok(true) => self.set_status_notice(format!("Opened {label} in a new window")),
            Ok(false) => self.set_status_notice(format!(
                "Could not open a terminal for {label} (no emulator found)"
            )),
            Err(e) => self.set_status_notice(format!("Failed to open {label}: {e}")),
        }
    }
}

fn open_swarm_agent_window(session_id: &str, is_ssh_remote: bool) -> anyhow::Result<bool> {
    open_swarm_agent_window_with_launcher(
        session_id,
        is_ssh_remote,
        |exe, session_id, cwd, context| {
            spawn_swarm_agent_window(exe, session_id, cwd, context, is_ssh_remote)
        },
    )
}

fn open_swarm_agent_window_with_launcher(
    session_id: &str,
    is_ssh_remote: bool,
    mut launcher: impl FnMut(
        &std::path::Path,
        &str,
        &std::path::Path,
        &jcode_app_core::session_launch::SessionSpawnContext,
    ) -> anyhow::Result<bool>,
) -> anyhow::Result<bool> {
    let exe = super::super::launch_client_executable();
    let cwd = crate::session::Session::load_startup_stub(session_id)
        .map_or_else(
            |error| {
                crate::logging::debug(&format!(
                    "Could not load agent window working directory: {error}"
                ));
                None
            },
            Some,
        )
        .and_then(|session| session.working_dir)
        .map(std::path::PathBuf::from)
        .filter(|path| path.is_dir())
        .unwrap_or_else(|| std::env::current_dir().unwrap_or_else(|_| ".".into()));
    let context = swarm_popout_launch_context(is_ssh_remote, &crate::server::socket_path());
    launcher(&exe, session_id, &cwd, &context)
}

fn spawn_swarm_agent_window(
    exe: &std::path::Path,
    session_id: &str,
    cwd: &std::path::Path,
    context: &jcode_app_core::session_launch::SessionSpawnContext,
    is_ssh_remote: bool,
) -> anyhow::Result<bool> {
    spawn_swarm_agent_window_with_launchers(
        exe,
        session_id,
        cwd,
        context,
        is_ssh_remote,
        jcode_app_core::terminal_launch::spawn_command_in_new_terminal,
        |exe, session_id, cwd| {
            let socket = jcode_env::var("JCODE_SOCKET").ok();
            super::super::spawn_in_new_terminal(exe, session_id, cwd, socket.as_deref())
        },
    )
}

pub(super) fn spawn_swarm_agent_window_with_launchers(
    exe: &std::path::Path,
    session_id: &str,
    cwd: &std::path::Path,
    context: &jcode_app_core::session_launch::SessionSpawnContext,
    is_ssh_remote: bool,
    mut local_launcher: impl FnMut(
        &jcode_app_core::terminal_launch::TerminalCommand,
        &std::path::Path,
    ) -> anyhow::Result<bool>,
    mut ssh_launcher: impl FnMut(&std::path::Path, &str, &std::path::Path) -> anyhow::Result<bool>,
) -> anyhow::Result<bool> {
    if is_ssh_remote {
        ssh_launcher(exe, session_id, cwd)
    } else {
        let command = swarm_agent_terminal_command(exe, session_id, context);
        local_launcher(&command, cwd)
    }
}

/// Decode direct agent badges without capturing plain digits or other chords.
pub(crate) fn swarm_agent_shortcut_index(
    code: crossterm::event::KeyCode,
    modifiers: crossterm::event::KeyModifiers,
) -> Option<usize> {
    use crossterm::event::{KeyCode, KeyModifiers};
    if modifiers != KeyModifiers::ALT {
        return None;
    }
    match code {
        KeyCode::Char('0') => Some(9),
        KeyCode::Char(c @ '1'..='9') => Some((c as u8 - b'1') as usize),
        _ => None,
    }
}

/// Runtime context for opening a swarm agent's window: local daemon clients
/// carry their effective runtime so the new terminal connects back to the same
/// one; SSH clients keep the historical context-free behavior.
pub(super) fn swarm_popout_launch_context(
    is_ssh_remote: bool,
    socket: &std::path::Path,
) -> jcode_app_core::session_launch::SessionSpawnContext {
    if is_ssh_remote {
        jcode_app_core::session_launch::SessionSpawnContext::default()
    } else {
        jcode_app_core::session_launch::SessionSpawnContext::default()
            .with_local_runtime(socket)
            .with_client_terminal_env(
                jcode_app_core::terminal_launch::snapshot_client_terminal_env(),
            )
    }
}

/// What a key press should do while the swarm panel is focused.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SwarmPanelAction {
    SelectNext,
    SelectPrev,
    Enter,
    ReturnToParent,
    PopOut,
    OpenPrompt,
    Exit,
}

/// Map a key to a focused-swarm-panel action.
///
/// Deliberately narrow: the focused panel must NOT swallow plain typing (the
/// user may keep writing into the chat input while glancing at agents), so
/// only Esc and Alt-chords are claimed:
/// - Alt+↑ / Alt+↓ (also Alt+k / Alt+j): move the selection
/// - Alt+Enter: enter the selected agent in this terminal
/// - Alt+o: pop the selected agent out to another terminal
/// - Alt+b: return to the parent session
/// - Alt+Shift+p: open the active swarm routing prompt in the editor
/// - Esc: exit the panel
pub(crate) fn swarm_panel_action_for_key(
    code: crossterm::event::KeyCode,
    modifiers: crossterm::event::KeyModifiers,
) -> Option<SwarmPanelAction> {
    use crossterm::event::{KeyCode, KeyModifiers};
    if code == KeyCode::Esc && modifiers.is_empty() {
        return Some(SwarmPanelAction::Exit);
    }
    let alt = modifiers.contains(KeyModifiers::ALT);
    // macOS Option+letter often arrives as a transformed glyph with no ALT
    // modifier; normalize through the shared shortcut helper.
    let macos_letter = crate::tui::keybind::shortcut_char_for_macos_option_key(code, modifiers);
    let macos_shift_letter =
        crate::tui::keybind::shortcut_char_for_macos_option_shift_key(code, modifiers);
    if macos_shift_letter == Some('p') {
        return Some(SwarmPanelAction::OpenPrompt);
    }
    match code {
        KeyCode::Down | KeyCode::Char('j') if alt => Some(SwarmPanelAction::SelectNext),
        KeyCode::Up | KeyCode::Char('k') if alt => Some(SwarmPanelAction::SelectPrev),
        KeyCode::Enter if alt => Some(SwarmPanelAction::Enter),
        KeyCode::Char('b') if alt => Some(SwarmPanelAction::ReturnToParent),
        KeyCode::Char('o') if alt => Some(SwarmPanelAction::PopOut),
        KeyCode::Char('P') if alt => Some(SwarmPanelAction::OpenPrompt),
        KeyCode::Char('p') if alt && modifiers.contains(KeyModifiers::SHIFT) => {
            Some(SwarmPanelAction::OpenPrompt)
        }
        _ => match macos_letter {
            Some('j') => Some(SwarmPanelAction::SelectNext),
            Some('k') => Some(SwarmPanelAction::SelectPrev),
            Some('o') => Some(SwarmPanelAction::PopOut),
            _ => None,
        },
    }
}
