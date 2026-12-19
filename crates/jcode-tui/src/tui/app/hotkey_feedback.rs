// Purpose: Look up contextual bindings, persist familiarity and suggest nearby chords.
// Invariants: Honor the hints setting, quiet bindings and both per-chord and time limits.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/app/hotkey_feedback.rs
// ├── crates/jcode-base/src/config.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/storage.rs
// ├── crates/jcode-tui-core/src/keybind.rs
// ├── crates/jcode-tui-messages/src/message.rs
// ├── crates/jcode-tui/src/tui/app.rs
// ├── crates/jcode-tui/src/tui/app/hotkey_feedback/registry.rs
// ├── crates/jcode-tui/src/tui/app/hotkey_feedback/tests.rs
// ├── crates/jcode-tui/src/tui/app/hotkey_feedback/usage.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_input_helpers.rs
// ├── crates/jcode-tui/src/tui/app/state_ui_messages.rs
// ├── crates/jcode-tui/src/tui/keybind.rs
// └── external: crossterm [runtime]
// Inbound consuming file tree:
// crates/jcode-tui/src/tui/app/hotkey_feedback.rs
// ├── crates/jcode-tui/src/tui/app.rs
// ├── crates/jcode-tui/src/tui/app/commands/session.rs
// ├── crates/jcode-tui/src/tui/app/hotkey_feedback/tests.rs
// ├── crates/jcode-tui/src/tui/app/input_key_dispatch.rs
// └── crates/jcode-tui/src/tui/app/remote/key_handling/key_events.rs
//! Inline hotkey feedback.
//!
//! Two complementary behaviors, both gated behind `display.keybinding_hints`:
//!
//! 1. **Rare-hotkey feedback.** When the user presses a chord jcode recognizes
//!    but they use rarely (or have not used in a long time), we surface a short
//!    inline note: `⌨ Ctrl+G → toggle scroll bookmark`. Per-action usage counts
//!    persist across sessions, so the notes stop once an action is familiar.
//! 2. **Near-miss suggestions.** When a modified chord falls through every
//!    dispatcher unhandled, we tell the user instead of silently swallowing it:
//!    `⌨ Ctrl+Shift+P isn't bound · nearest: Ctrl+P → toggle auto-poke`.
//!
//! The registry mirrors the real dispatch tables (configured bindings first,
//! then built-in readline/navigation chords). Matching, familiarity, and the
//! suggestion ranking are pure functions with unit tests; only persistence and
//! the `App` glue touch the environment.

use crossterm::event::{KeyCode, KeyModifiers};
use jcode_tui_core::keybind::format_binding;

use super::App;
use crate::tui::keybind::{
    CenteredToggleKeys, EffortSwitchKeys, KeyBinding, ModelSwitchKeys, OptionalBinding, ScrollKeys,
    SpeedSwitchKeys, ToggleKeys, WorkspaceNavigationKeys,
};

/// An action is "familiar" once used this many times via its hotkey.
const FAMILIAR_USES: u32 = 4;
/// A familiar action becomes worth one reminder after this much disuse.
const STALE_SECS: u64 = 45 * 24 * 60 * 60;
/// Minimum gap between two unknown-chord notices.
const UNKNOWN_NOTICE_MIN_GAP_MS: u128 = 1200;
/// Max times one unknown chord is called out per session.
const UNKNOWN_NOTICE_MAX_PER_CHORD: u32 = 3;

const STATE_FILE: &str = "hotkey_usage.json";

mod registry;
pub(super) use registry::*;

/// Context-sensitive chords that shadow the registry, mirroring the dispatch
/// special cases in `handle_pre_control_shortcuts` / `handle_control_key`.
fn contextual_lookup(
    input_empty: bool,
    code: KeyCode,
    modifiers: KeyModifiers,
) -> Option<KnownHotkey> {
    let only_ctrl = modifiers == KeyModifiers::CONTROL;
    match code {
        // Plain Ctrl+K kills to end of line while a draft exists; the
        // prompt-jump binding only wins on an empty input.
        KeyCode::Char('k') if only_ctrl && !input_empty => Some(KnownHotkey::new(
            ctrl('k'),
            "kill_to_end",
            "delete to the end of the input",
        )),
        // Ctrl+A / Alt+A copy the visible chat when the input is empty.
        KeyCode::Char('a') if only_ctrl && input_empty => Some(KnownHotkey::new(
            ctrl('a'),
            "copy_viewport",
            "copy the visible chat to the clipboard",
        )),
        KeyCode::Char('a') if modifiers == KeyModifiers::ALT && input_empty => {
            Some(KnownHotkey::new(
                alt('a'),
                "copy_viewport",
                "copy the visible chat to the clipboard",
            ))
        }
        KeyCode::Char('e') if modifiers == KeyModifiers::ALT => Some(KnownHotkey::new(
            alt('e'),
            "prompt_history",
            "show more previous prompts",
        )),
        _ => None,
    }
}

/// Resolve what a chord does, or `None` when jcode has no binding for it.
pub(super) fn lookup(
    registry: &[KnownHotkey],
    input_empty: bool,
    code: KeyCode,
    modifiers: KeyModifiers,
) -> Option<KnownHotkey> {
    if let Some(info) = contextual_lookup(input_empty, code, modifiers) {
        return Some(info);
    }
    registry
        .iter()
        .find(|entry| entry.binding.matches(code, modifiers))
        .cloned()
}

fn modifier_distance(a: KeyModifiers, b: KeyModifiers) -> u32 {
    (a.bits() ^ b.bits()).count_ones()
}

/// Rank the closest known hotkey to an unbound chord, or `None` when nothing
/// is plausibly related. "Close" means same key with nearly the same
/// modifiers, or the same letter under different modifiers.
pub(super) fn nearest_hotkey(
    registry: &[KnownHotkey],
    code: KeyCode,
    modifiers: KeyModifiers,
) -> Option<KnownHotkey> {
    let mut best: Option<(u32, &KnownHotkey)> = None;
    for entry in registry {
        let score = if entry.binding.code == code {
            match modifier_distance(entry.binding.modifiers, modifiers) {
                0 => continue, // would have matched exactly
                1 => 9,
                2 => 7,
                _ => continue,
            }
        } else if let (KeyCode::Char(a), KeyCode::Char(b)) = (entry.binding.code, code) {
            if a.eq_ignore_ascii_case(&b) {
                match modifier_distance(entry.binding.modifiers, modifiers) {
                    0 => 8,
                    1 => 6,
                    _ => continue,
                }
            } else {
                continue;
            }
        } else {
            continue;
        };
        match best {
            Some((best_score, _)) if best_score >= score => {}
            _ => best = Some((score, entry)),
        }
    }
    best.map(|(_, entry)| entry.clone())
}

/// Message for an unbound chord, with the nearest suggestion when one exists.
pub(super) fn unknown_chord_message(
    registry: &[KnownHotkey],
    code: KeyCode,
    modifiers: KeyModifiers,
) -> String {
    let chord = format_binding(&KeyBinding { code, modifiers });
    match nearest_hotkey(registry, code, modifiers) {
        Some(near) => format!(
            "⌨ {} isn't bound · nearest: {} → {}",
            chord,
            near.label(),
            near.description
        ),
        None => format!("⌨ {} isn't bound · /help lists shortcuts", chord),
    }
}

mod usage;
pub(super) use usage::{HotkeyUsageState, UsageStat};

/// Whether a use of this action deserves the "you just pressed X" note.
fn is_unfamiliar(stat: &UsageStat, now_unix: u64) -> bool {
    stat.uses < FAMILIAR_USES || now_unix.saturating_sub(stat.last_used_unix) >= STALE_SECS
}

fn state_path() -> Option<std::path::PathBuf> {
    crate::storage::app_config_dir()
        .ok()
        .map(|dir| dir.join(STATE_FILE))
}

fn load_state() -> HotkeyUsageState {
    let Some(path) = state_path() else {
        return HotkeyUsageState::default();
    };
    crate::storage::read_json::<HotkeyUsageState>(&path).unwrap_or_default()
}

fn save_state(state: &HotkeyUsageState) {
    let Some(path) = state_path() else {
        return;
    };
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    if let Err(error) = crate::storage::write_json(&path, state) {
        crate::logging::info(&format!(
            "Failed to persist hotkey usage state {}: {}",
            path.display(),
            error
        ));
    }
}

fn now_unix() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// Render the `/hotkeys` listing: every known chord with its action and the
/// user's personal usage level. Pure over its inputs for testability.
pub(super) fn render_hotkeys_listing(
    registry: &[KnownHotkey],
    usage: &HotkeyUsageState,
    now_unix: u64,
) -> String {
    // Group rows by action so multi-chord actions (workspace nav aliases,
    // scroll fallbacks) render one line with all chords.
    let mut rows: Vec<(String, &'static str, &'static str)> = Vec::new();
    let mut seen: std::collections::HashMap<&'static str, usize> = std::collections::HashMap::new();
    for entry in registry {
        match seen.get(entry.action) {
            Some(&idx) => {
                let labels = &mut rows[idx].0;
                let label = entry.label();
                if !labels.split(", ").any(|existing| existing == label) {
                    labels.push_str(", ");
                    labels.push_str(&label);
                }
            }
            None => {
                seen.insert(entry.action, rows.len());
                rows.push((entry.label(), entry.action, entry.description));
            }
        }
    }

    let mut used: Vec<String> = Vec::new();
    let mut unused: Vec<String> = Vec::new();
    for (labels, action, description) in rows {
        let stat = usage.actions.get(action);
        let uses = stat.map(|s| s.uses).unwrap_or(0);
        let line = format!("- `{}` → {}", labels, description);
        if uses == 0 {
            unused.push(line);
        } else {
            let freshness = stat
                .filter(|s| now_unix.saturating_sub(s.last_used_unix) >= STALE_SECS)
                .map(|_| ", not recently")
                .unwrap_or("");
            used.push(format!(
                "{} ({} use{}{})",
                line,
                uses,
                if uses == 1 { "" } else { "s" },
                freshness
            ));
        }
    }

    let mut out = String::from("## Hotkeys\n");
    if !unused.is_empty() {
        out.push_str("\n**Not yet used** (try these):\n");
        out.push_str(&unused.join("\n"));
        out.push('\n');
    }
    if !used.is_empty() {
        out.push_str("\n**In your muscle memory:**\n");
        out.push_str(&used.join("\n"));
        out.push('\n');
    }
    out.push_str("\nRebind under `[keybindings]` in config. Full reference: /help\n");
    out
}

impl App {
    /// Handle the `/hotkeys` command: list every known chord with a
    /// description and the user's personal usage counts.
    pub(super) fn handle_hotkeys_command(&mut self, trimmed: &str) -> bool {
        // `/keys` belongs to the keymap-conflict diagnostics command, which is
        // dispatched earlier; claiming it here was dead code that only made the
        // alias ambiguous.
        if trimmed != "/hotkeys" {
            return false;
        }
        let registry = self.hotkey_registry(self.is_remote);
        let usage = self.hotkey_usage.get_or_insert_with(load_state);
        let listing = render_hotkeys_listing(&registry, usage, now_unix());
        self.push_display_message(jcode_tui_messages::DisplayMessage::system(listing));
        true
    }

    fn hotkey_registry(&self, remote: bool) -> Vec<KnownHotkey> {
        build_registry(&RegistryInputs {
            model_switch: &self.model_switch_keys,
            effort: &self.effort_switch_keys,
            speed: &self.speed_switch_keys,
            scroll: &self.scroll_keys,
            centered: &self.centered_toggle_keys,
            toggles: &self.toggle_keys,
            workspace: &self.workspace_navigation_keys,
            dictation: &self.dictation_key,
            new_terminal: &self.new_terminal_key,
            open_resume: &self.open_resume_key,
            voice_input: &self.voice_input_key,
            fallback_switch: &self.fallback_switch_key,
            remote,
            queue_mode: self.queue_mode,
        })
    }

    /// Called from the key dispatchers for every non-overlay key press. When
    /// the chord is a known hotkey the user rarely uses, surface a short
    /// inline "you just pressed X → does Y" note and record the use.
    pub(crate) fn observe_known_hotkey(
        &mut self,
        code: KeyCode,
        modifiers: KeyModifiers,
        remote: bool,
    ) {
        if !crate::config::config().display.keybinding_hints {
            return;
        }
        // Only modified chords (or BackTab) can be hotkeys; skip plain typing.
        // Exception: macOS terminals that keep Option as a character key send
        // Option+M as a bare 'µ' with no ALT modifier; `KeyBinding::matches`
        // translates those, so let them through to the lookup.
        let macos_option_char = cfg!(target_os = "macos")
            && modifiers.is_empty()
            && jcode_tui_core::keybind::macos_option_char_to_ascii_key(code).is_some();
        if modifiers.is_empty() && code != KeyCode::BackTab && !macos_option_char {
            return;
        }
        // Shift alone on a character is just typing (uppercase letters, symbols).
        if modifiers == KeyModifiers::SHIFT && matches!(code, KeyCode::Char(_)) {
            return;
        }
        // While the slash-command suggestion list is open, Ctrl+J/K etc. move
        // the selection instead of their global meanings; stay silent.
        if !self.command_suggestions().is_empty() {
            return;
        }

        let registry = self.hotkey_registry(remote);
        let Some(info) = lookup(&registry, self.input.is_empty(), code, modifiers) else {
            return;
        };

        let now = now_unix();
        let state = self.hotkey_usage.get_or_insert_with(load_state);
        let stat = state.actions.entry(info.action.to_string()).or_default();
        let unfamiliar = is_unfamiliar(stat, now);
        stat.uses = stat.uses.saturating_add(1);
        stat.last_used_unix = now;
        // Persist while the counters still matter, plus an occasional refresh so
        // `last_used_unix` on disk tracks reality without rewriting the file on
        // every rapid keypress (word-nav, scrolling).
        if stat.uses <= FAMILIAR_USES || unfamiliar || stat.uses.is_multiple_of(32) {
            save_state(state);
        }

        if unfamiliar && !info.quiet {
            self.hotkey_feedback = Some((
                format!("⌨ {} → {}", info.label(), info.description),
                std::time::Instant::now(),
            ));
        }
    }

    /// Called from the key dispatchers when a modified chord fell all the way
    /// through unhandled. Tells the user the chord is unbound and suggests the
    /// nearest known hotkey.
    pub(crate) fn note_unrecognized_hotkey(
        &mut self,
        code: KeyCode,
        modifiers: KeyModifiers,
        remote: bool,
    ) {
        if !crate::config::config().display.keybinding_hints {
            return;
        }
        let interesting = modifiers
            .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT | KeyModifiers::SUPER)
            || matches!(code, KeyCode::F(_));
        if !interesting {
            return;
        }
        // Modifier-only key events (e.g. pressing and releasing Ctrl) are not chords.
        if matches!(code, KeyCode::Modifier(_)) {
            return;
        }

        let registry = self.hotkey_registry(remote);
        // A known-but-contextually-inert chord (e.g. the fallback-accept key
        // with no offer armed) is not "unbound"; stay silent.
        if lookup(&registry, self.input.is_empty(), code, modifiers).is_some() {
            return;
        }

        // Rate-limit: repeats of held keys and frantic mashing should not spam.
        let now = std::time::Instant::now();
        if let Some(last) = self.last_unknown_hotkey_notice
            && now.duration_since(last).as_millis() < UNKNOWN_NOTICE_MIN_GAP_MS
        {
            return;
        }
        let chord = format_binding(&KeyBinding { code, modifiers });
        let seen = self.unknown_hotkey_seen.entry(chord).or_insert(0);
        if *seen >= UNKNOWN_NOTICE_MAX_PER_CHORD {
            return;
        }
        *seen += 1;
        self.last_unknown_hotkey_notice = Some(now);

        self.hotkey_feedback = Some((
            unknown_chord_message(&registry, code, modifiers),
            std::time::Instant::now(),
        ));
    }
}

#[cfg(test)]
mod tests;
