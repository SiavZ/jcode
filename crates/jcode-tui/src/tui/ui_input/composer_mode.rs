// Purpose: Tell shell input, slash commands and ordinary prompts apart and pick the shell colors and hint.
// Invariants: Shell input is recognized before slash commands.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/ui_input/composer_mode.rs
// ├── crates/jcode-tui/src/tui/app/runtime_types.rs
// ├── crates/jcode-tui/src/tui/color_support.rs
// ├── crates/jcode-tui/src/tui/render_state.rs
// └── external: ratatui [runtime]
use super::super::TuiState;
use crate::tui::app;
use crate::tui::color_support::rgb;
use ratatui::prelude::*;

pub(super) fn shell_mode_color() -> Color {
    rgb(110, 214, 151)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum ComposerMode {
    Chat,
    SlashCommand,
    ShellLocal,
    ShellRemote,
}

impl ComposerMode {
    pub(super) fn is_shell(self) -> bool {
        matches!(self, Self::ShellLocal | Self::ShellRemote)
    }
}

pub(super) fn composer_mode(input: &str, is_remote_mode: bool) -> ComposerMode {
    if app::extract_input_shell_command(input).is_some() {
        if is_remote_mode {
            ComposerMode::ShellRemote
        } else {
            ComposerMode::ShellLocal
        }
    } else if app::has_safe_slash_command_token(input) {
        ComposerMode::SlashCommand
    } else {
        ComposerMode::Chat
    }
}

pub(super) fn shell_mode_hint(mode: ComposerMode) -> Option<&'static str> {
    match mode {
        ComposerMode::ShellLocal => Some("  shell mode · Enter runs locally"),
        ComposerMode::ShellRemote => Some("  shell mode · Enter runs on server"),
        _ => None,
    }
}

/// Whether the command palette is active for the current composer state.
pub(super) fn command_suggestions_active(
    app: &dyn TuiState,
    suggestions: &[(String, &'static str)],
) -> bool {
    let mode = composer_mode(app.input(), app.is_remote_mode());
    !suggestions.is_empty()
        // Interactive pickers own this surface. Models render their choices in
        // the overlay pass, while other pickers already have an inline panel.
        && app.inline_interactive_state().is_none()
        && matches!(mode, ComposerMode::SlashCommand | ComposerMode::Chat)
        && (matches!(mode, ComposerMode::SlashCommand) || !app.is_processing())
}
