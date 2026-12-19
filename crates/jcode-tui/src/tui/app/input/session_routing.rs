// Purpose: Choose where a prompt runs and handle new-terminal and alternate Enter shortcuts.
// Invariants: Guard local spawns on SSH and preserve the configured queue versus interleave behavior.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/input/session_routing.rs
// ├── crates/jcode-tui-messages/src/message.rs
// ├── crates/jcode-tui/src/tui/app.rs
// ├── crates/jcode-tui/src/tui/app/commands.rs
// ├── crates/jcode-tui/src/tui/app/commands_dispatch.rs
// ├── crates/jcode-tui/src/tui/app/commands_review.rs
// ├── crates/jcode-tui/src/tui/app/conversation_state/notices.rs
// ├── crates/jcode-tui/src/tui/app/helpers/launch.rs
// ├── crates/jcode-tui/src/tui/app/inline_interactive/preview.rs
// ├── crates/jcode-tui/src/tui/app/input/queue.rs
// ├── crates/jcode-tui/src/tui/app/input/submission.rs
// ├── crates/jcode-tui/src/tui/app/input_images.rs
// ├── crates/jcode-tui/src/tui/app/input_images/draft.rs
// ├── crates/jcode-tui/src/tui/app/runtime_types.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_messages.rs
// └── external: crossterm [runtime]
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/app/input/session_routing.rs
// ├── crates/jcode-tui/src/tui/app/commands_dispatch/tests.rs
// ├── crates/jcode-tui/src/tui/app/input.rs
// ├── crates/jcode-tui/src/tui/app/input/basic_keys.rs
// ├── crates/jcode-tui/src/tui/app/input/shortcuts.rs
// ├── crates/jcode-tui/src/tui/app/input_key_dispatch.rs
// ├── crates/jcode-tui/src/tui/app/remote/disconnected.rs
// ├── crates/jcode-tui/src/tui/app/remote/key_handling/key_events.rs
// └── crates/jcode-tui/src/tui/app/state_ui_maintenance_merge.rs
use super::*;

impl App {
    /// Works over SSH too: the fork is created by the attached daemon and the
    /// new window is another SSH client, so nothing is read from this machine.
    pub(crate) fn toggle_next_prompt_new_session_routing(&mut self) {
        self.route_next_prompt_to_new_session = !self.route_next_prompt_to_new_session;
        if self.route_next_prompt_to_new_session {
            self.set_status_notice("Next prompt → new session");
        } else {
            self.set_status_notice("Next-prompt new session canceled");
        }
    }

    /// Whether the configured `keybindings.new_terminal` chord matches this key.
    pub(crate) fn new_terminal_key_matches(&self, code: KeyCode, modifiers: KeyModifiers) -> bool {
        self.new_terminal_key
            .binding
            .as_ref()
            .map(|binding| binding.matches(code, modifiers))
            .unwrap_or(false)
    }

    /// Whether the configured `keybindings.open_resume` chord matches this key.
    pub(crate) fn open_resume_key_matches(&self, code: KeyCode, modifiers: KeyModifiers) -> bool {
        self.open_resume_key
            .binding
            .as_ref()
            .map(|binding| binding.matches(code, modifiers))
            .unwrap_or(false)
    }

    /// Whether the configured `keybindings.fallback_switch` chord matches this key.
    pub(crate) fn fallback_switch_key_matches(
        &self,
        code: KeyCode,
        modifiers: KeyModifiers,
    ) -> bool {
        self.fallback_switch_key
            .binding
            .as_ref()
            .map(|binding| binding.matches(code, modifiers))
            .unwrap_or(false)
    }

    /// Spawn a brand-new jcode session in a new terminal window.
    pub(crate) fn handle_new_terminal_hotkey(&mut self) {
        if super::super::commands_dispatch::ssh_local_action_blocked(
            self,
            "Opening a sibling terminal",
        ) {
            return;
        }
        let cwd = commands::active_working_dir(self)
            .filter(|path| path.is_dir())
            .or_else(|| std::env::current_dir().ok())
            .unwrap_or_else(|| std::path::PathBuf::from("."));
        match super::super::spawn_fresh_session_in_new_terminal(&cwd) {
            Ok(true) => self.set_status_notice("↗ New terminal opened"),
            Ok(false) => {
                self.set_status_notice("No supported terminal found; run `jcode` manually")
            }
            Err(error) => self.set_status_notice(format!("New terminal failed: {}", error)),
        }
    }
}

pub(in crate::tui::app) fn is_next_prompt_new_session_hotkey(
    code: KeyCode,
    modifiers: KeyModifiers,
) -> bool {
    if code != KeyCode::Char(' ') {
        return false;
    }
    // Terminals report Command/Super as either SUPER or META depending on their
    // keyboard protocol. Accept both encodings, plus Option/Alt+Space, so the
    // shortcut remains reachable across terminals. Reject Ctrl/Hyper combos so
    // other chords still route to their own handlers.
    let has_super = modifiers.intersects(KeyModifiers::SUPER | KeyModifiers::META);
    let has_alt = modifiers.contains(KeyModifiers::ALT);
    (has_super || has_alt) && !modifiers.intersects(KeyModifiers::CONTROL | KeyModifiers::HYPER)
}

fn input_routes_to_new_session(app: &App) -> bool {
    if app.pending_login.is_some() {
        return false;
    }
    if !app.route_next_prompt_to_new_session || app.input.is_empty() {
        return false;
    }
    let trimmed = app.input.trim_start();
    !trimmed.starts_with('/') && extract_input_shell_command(trimmed).is_none()
}

pub(in crate::tui::app) fn route_prompt_to_new_session_local(app: &mut App) -> bool {
    if !input_routes_to_new_session(app) {
        return false;
    }
    if super::super::commands_dispatch::ssh_local_action_blocked(app, "Local new-session routing") {
        return true;
    }

    app.route_next_prompt_to_new_session = false;
    let prepared = take_prepared_input(app);
    let restored_raw = prepared.raw_input.clone();
    let restored_images = prepared.images.clone();
    let restored_markers = prepared.image_markers.clone();
    match commands::launch_prompt_in_new_session_local(app, prepared.expanded, prepared.images) {
        Ok(_) => true,
        Err(error) => {
            app.input = restored_raw;
            app.cursor_pos = app.input.len();
            app.pending_images = restored_images;
            app.input_image_markers = restored_markers;
            app.ensure_input_image_markers();
            app.set_status_notice("Prompt launch failed");
            app.push_display_message(DisplayMessage::error(format!(
                "Failed to launch prompt in a new session: {}",
                error
            )));
            true
        }
    }
}

pub(in crate::tui::app) fn handle_alternate_enter(app: &mut App) {
    if app.pending_login.is_some() {
        app.submit_input();
        return;
    }
    if try_queue_command(app) {
        return;
    }

    if app.activate_picker_from_preview() {
        return;
    }

    if app.input.is_empty() {
        return;
    }

    if route_prompt_to_new_session_local(app) {
        return;
    }

    match send_action(app, true) {
        SendAction::Submit => app.submit_input(),
        SendAction::Queue => queue_message(app),
        SendAction::Interleave => {
            let prepared = take_prepared_input(app);
            stage_local_interleave(app, prepared.expanded, prepared.images);
        }
    }
}
