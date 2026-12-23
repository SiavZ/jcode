// Purpose: List the keyboard shortcuts in the help overlay by section.
// Invariants: Configurable shortcuts show the key that is currently bound.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/ui_overlays/help/keys.rs
// ├── crates/jcode-tui/src/tui/keybind.rs
// ├── crates/jcode-tui/src/tui/keybind/toggles.rs
// ├── crates/jcode-tui/src/tui/render_state.rs
// ├── crates/jcode-tui/src/tui/ui_overlays/help.rs
// └── external: ratatui [runtime]
use super::{key_entry, section_style, separator};
use crate::tui::TuiState;
use jcode_tui_core::keybind::alt_chord as alt;
use ratatui::prelude::*;

/// Navigation, diagram and input-editing key sections.
pub(super) fn push_key_sections(lines: &mut Vec<Line<'static>>, app: &dyn TuiState) {
    let section_style = section_style();

    lines.push(Line::from(Span::styled("  Navigation", section_style)));
    lines.push(Line::from(""));
    lines.push(key_entry("PageUp / PageDown", "Scroll history"));
    lines.push(key_entry("Up / Down", "Scroll history (when input empty)"));
    lines.push(key_entry(
        "Ctrl+J / Ctrl+K",
        "Jump to next / previous user prompt (also Ctrl+] / Ctrl+[)",
    ));
    lines.push(key_entry(
        "Ctrl+Shift+J / Ctrl+Shift+K",
        "Scroll history down / up one line",
    ));
    lines.push(key_entry(
        "Cmd/Super+K / J",
        "Jump to previous / next user prompt (macOS, if forwarded)",
    ));
    lines.push(key_entry("Ctrl+1..4", "Resize side panel to 25/50/75/100%"));
    lines.push(key_entry(
        "Ctrl+5..9",
        "Jump by recency (5 = 5th most recent)",
    ));

    lines.push(Line::from(""));
    lines.push(separator());
    lines.push(Line::from(""));

    lines.push(Line::from(Span::styled(
        "  Diagrams & Diffs",
        section_style,
    )));
    lines.push(Line::from(""));
    lines.push(key_entry(
        &crate::tui::keybind::side_panel_toggle_key_label(),
        "Cycle side panel: split, fullscreen, hidden",
    ));
    lines.push(key_entry(
        &crate::tui::keybind::diagram_pane_visibility_key_label(),
        "Show/hide diagram pane",
    ));
    lines.push(key_entry(&alt("T"), "Toggle diagram position (side/top)"));
    lines.push(key_entry(
        &alt("Shift+I"),
        "Show/hide inline images (persists)",
    ));
    lines.push(key_entry("Ctrl+H / Ctrl+L", "Focus chat / diagram / diffs"));
    lines.push(key_entry(
        "Ctrl+L / Cmd+L",
        "Clear screen, history stays above (no pane focused)",
    ));
    lines.push(key_entry(
        "Ctrl+Left / Right",
        "Cycle diagrams (when diagram focused)",
    ));
    lines.push(key_entry("h/j/k/l / arrows", "Pan diagram (when focused)"));
    lines.push(key_entry("[ / ]", "Zoom diagram (when focused)"));
    lines.push(key_entry("+ / -", "Resize diagram pane"));
    lines.push(key_entry(
        "/diff",
        "Cycle diff mode (Off/Inline/Pinned/File)",
    ));
    lines.push(key_entry(&alt("G"), "Show the project's git commit log"));
    lines.push(key_entry("Shift+Tab", "Cycle favorited models"));
    lines.push(key_entry("Ctrl+O", "Set default model (in /model picker)"));
    lines.push(key_entry(
        "Ctrl+N",
        "Toggle favorite model (in /model picker)",
    ));

    lines.push(Line::from(""));
    lines.push(separator());
    lines.push(Line::from(""));

    lines.push(Line::from(Span::styled("  Input & Editing", section_style)));
    lines.push(Line::from(""));
    lines.push(key_entry(
        "Ctrl+C / Ctrl+D",
        "Quit (press twice to confirm)",
    ));
    lines.push(key_entry("Ctrl+X", "Cut entire input line to clipboard"));
    lines.push(key_entry(
        "Ctrl+A",
        "Copy visible chat viewport plus nearby context",
    ));
    lines.push(key_entry("Ctrl+U", "Clear input line"));
    lines.push(key_entry("Ctrl+K", "Delete to end of input"));
    lines.push(key_entry(
        &format!("{} / {}", alt("Backspace"), alt("Delete")),
        "Delete previous word in input",
    ));
    lines.push(key_entry(
        "Cmd/Super+Backspace / Delete",
        "Delete previous word in input",
    ));
    if cfg!(target_os = "macos") {
        // On macOS, Cmd+Left/Right default to effort cycling; Home/End and
        // Cmd+A/E still jump to the start/end of the input.
        lines.push(key_entry("Home / End", "Move to start / end of input"));
    } else {
        lines.push(key_entry(
            "Cmd/Super+Left / Right",
            "Move to start / end of input",
        ));
    }
    lines.push(key_entry("Esc Esc", "Rewind selector (idle, empty input)"));
    lines.push(key_entry("Cmd/Super+Z", "Undo input edit"));
    lines.push(key_entry("Cmd/Super+X / V", "Cut input / paste clipboard"));
    lines.push(key_entry("Ctrl+S", "Stash / pop input (save for later)"));
    lines.push(key_entry("Ctrl+Backspace", "Delete previous word in input"));
    lines.push(key_entry("Ctrl+B / Ctrl+F", "Move by word left / right"));
    lines.push(key_entry("Ctrl+Left / Right", "Move by word left / right"));
    lines.push(key_entry(
        &format!("Shift+Enter / {}", alt("Enter")),
        "Insert newline in input",
    ));
    lines.push(key_entry(
        "Trailing \\ then Enter",
        "Insert newline (fallback; run /terminal-setup to fix Shift+Enter)",
    ));
    lines.push(key_entry(
        "Ctrl+Enter / Cmd+Enter",
        "Use opposite send mode while processing",
    ));
    lines.push(key_entry("Ctrl+Up", "Retrieve pending message for editing"));
    lines.push(key_entry("Ctrl+Tab / Ctrl+T", "Toggle queue mode"));
    lines.push(key_entry("Ctrl+R", "Search this session's prompt history"));
    lines.push(key_entry(
        &format!("Ctrl+V / {}", alt("V")),
        "Paste clipboard (text or image)",
    ));
    lines.push(key_entry(
        &alt("A"),
        "Quick-copy visible chat viewport plus nearby context",
    ));
    lines.push(key_entry(&alt("Y"), "Toggle chat selection/copy mode"));
    lines.push(key_entry(&alt("S"), "Toggle typing scroll lock"));
    lines.push(key_entry("Ctrl+P", "Toggle auto-poke for incomplete todos"));
    lines.push(key_entry(&alt("X"), "Show/dismiss todo list card in chat"));
    lines.push(key_entry(
        &crate::tui::keybind::effort_switch_keys_label(),
        "Cycle effort (reasoning + swarm)",
    ));
    if cfg!(target_os = "macos") {
        lines.push(key_entry(
            &alt("Left / Right"),
            &format!("Move by word in input (also {} / {})", alt("B"), alt("F")),
        ));
    }
    if let Some(label) = app.dictation_key_label() {
        lines.push(key_entry(&label, "Run configured dictation"));
    }
    if let Some(label) = crate::tui::keybind::load_open_resume_key().label {
        lines.push(key_entry(&label, "Open the /resume session picker"));
    }
    if let Some(label) = crate::tui::keybind::load_new_terminal_key().label {
        lines.push(key_entry(
            &label,
            "Spawn new jcode session in a new terminal",
        ));
    }

    lines.push(Line::from(""));
}
