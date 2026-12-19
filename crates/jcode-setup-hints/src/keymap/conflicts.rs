// Purpose: Expand Jcode keybindings and compare their normalized chords with discovered shortcuts.
// Invariants: Keep conflict signatures stable across ordering changes and distinguish affected action fields.
// Outbound module/file tree:
// crates/jcode-setup-hints/src/keymap/conflicts.rs
// ├── crates/jcode-config-types/src/lib.rs
// ├── crates/jcode-setup-hints/src/keymap/chord.rs
// ├── crates/jcode-setup-hints/src/keymap/conflicts/tests.rs
// ├── crates/jcode-setup-hints/src/keymap/mod.rs
// └── crates/jcode-setup-hints/src/keymap/source.rs
// Inbound consuming file tree:
// crates/jcode-setup-hints/src/keymap/conflicts.rs
// ├── crates/jcode-setup-hints/src/keymap/conflicts/tests.rs
// ├── crates/jcode-setup-hints/src/keymap/mod.rs
// ├── crates/jcode-setup-hints/src/keymap/report.rs
// └── crates/jcode-setup-hints/src/notices.rs
//! Detect conflicts between jcode's own key bindings and the bindings
//! discovered on the machine (terminal emulator + macOS system shortcuts).
//!
//! The flow is:
//!   1. enumerate jcode's configured bindings as `(field, label, KeyChord)`
//!      from [`jcode_config_types::KeybindingsConfig`] ([`jcode_bindings`]),
//!   2. index the discovered machine bindings from a [`KeymapSnapshot`],
//!   3. report every overlap as a [`Conflict`] that names the exact config
//!      field so a warning can point the user at the right line.
//!
//! All of this is pure given a `KeybindingsConfig` and a `KeymapSnapshot`, so it
//! is fully unit-testable without touching the machine.

use std::collections::HashMap;

use jcode_config_types::KeybindingsConfig;

use super::KeymapSnapshot;
use super::chord::KeyChord;
use super::source::{DiscoveredBinding, KeySource};

/// One configured jcode binding, tied back to its config field.
#[derive(Debug, Clone)]
pub struct JcodeBinding {
    /// The dotted config path, e.g. `keybindings.model_switch_next`.
    pub field: String,
    /// Human-friendly description of what the binding does.
    pub action: String,
    /// The configured value as written, e.g. `ctrl+tab`.
    pub raw: String,
    /// The parsed chord.
    pub chord: KeyChord,
}

/// A detected conflict between a jcode binding and something on the machine.
#[derive(Debug, Clone)]
pub struct Conflict {
    /// The jcode binding that may not reach the app.
    pub jcode: JcodeBinding,
    /// The machine binding that intercepts it.
    pub interceptor: DiscoveredBinding,
}

impl Conflict {
    /// A single-line, user-facing description of the conflict.
    pub fn summary(&self) -> String {
        format!(
            "{} (`{}` = \"{}\") is also bound by your {} to {}",
            self.jcode.action,
            self.jcode.field,
            self.jcode.raw,
            self.interceptor_label(),
            describe_action(&self.interceptor),
        )
    }

    /// How to refer to the thing intercepting the key. For external apps this is
    /// the specific tool name (e.g. "OmniWM"); otherwise the source label.
    fn interceptor_label(&self) -> String {
        match self.interceptor.source {
            KeySource::ExternalApp if !self.interceptor.tool.is_empty() => {
                self.interceptor.tool.clone()
            }
            other => other.label().to_string(),
        }
    }
}

fn describe_action(b: &DiscoveredBinding) -> String {
    match b.source {
        KeySource::MacosSystem => b.action.clone(),
        KeySource::Terminal => {
            if b.action.is_empty() {
                "a terminal action".to_string()
            } else {
                format!("`{}`", b.action)
            }
        }
        KeySource::ExternalApp => {
            if b.action.is_empty() {
                "an app action".to_string()
            } else {
                format!("`{}`", b.action)
            }
        }
    }
}

/// Enumerate jcode's configured bindings as comparable chords. Bindings that are
/// disabled or fail to parse are skipped. Multi-binding fields (the workspace
/// navigation keys accept a comma-separated list) expand into one entry per
/// chord.
pub fn jcode_bindings(cfg: &KeybindingsConfig) -> Vec<JcodeBinding> {
    // (field, action, raw-value) for single-chord fields.
    let single: &[(&str, &str, &str)] = &[
        ("scroll_up", "Scroll up", cfg.scroll_up.as_str()),
        ("scroll_down", "Scroll down", cfg.scroll_down.as_str()),
        ("scroll_page_up", "Page up", cfg.scroll_page_up.as_str()),
        (
            "scroll_page_down",
            "Page down",
            cfg.scroll_page_down.as_str(),
        ),
        (
            "model_switch_next",
            "Switch to next model",
            cfg.model_switch_next.as_str(),
        ),
        (
            "model_switch_prev",
            "Switch to previous model",
            cfg.model_switch_prev.as_str(),
        ),
        (
            "effort_increase",
            "Increase reasoning effort",
            cfg.effort_increase.as_str(),
        ),
        (
            "effort_decrease",
            "Decrease reasoning effort",
            cfg.effort_decrease.as_str(),
        ),
        (
            "speed_increase",
            "Increase speed tier",
            cfg.speed_increase.as_str(),
        ),
        (
            "speed_decrease",
            "Decrease speed tier",
            cfg.speed_decrease.as_str(),
        ),
        (
            "centered_toggle",
            "Toggle centered layout",
            cfg.centered_toggle.as_str(),
        ),
        (
            "scroll_prompt_up",
            "Jump to previous prompt",
            cfg.scroll_prompt_up.as_str(),
        ),
        (
            "scroll_prompt_down",
            "Jump to next prompt",
            cfg.scroll_prompt_down.as_str(),
        ),
        (
            "scroll_bookmark",
            "Toggle scroll bookmark",
            cfg.scroll_bookmark.as_str(),
        ),
        (
            "scroll_up_fallback",
            "Scroll up (fallback)",
            cfg.scroll_up_fallback.as_str(),
        ),
        (
            "scroll_down_fallback",
            "Scroll down (fallback)",
            cfg.scroll_down_fallback.as_str(),
        ),
        (
            "side_panel_toggle",
            "Toggle side panel",
            cfg.side_panel_toggle.as_str(),
        ),
        (
            "copy_selection_toggle",
            "Toggle copy/selection mode",
            cfg.copy_selection_toggle.as_str(),
        ),
        (
            "diagram_pane_toggle",
            "Toggle diagram pane position",
            cfg.diagram_pane_toggle.as_str(),
        ),
        (
            "diagram_pane_visibility_toggle",
            "Show/hide diagram pane",
            cfg.diagram_pane_visibility_toggle.as_str(),
        ),
        (
            "typing_scroll_lock_toggle",
            "Toggle typing scroll lock",
            cfg.typing_scroll_lock_toggle.as_str(),
        ),
        (
            "diff_mode_cycle",
            "Cycle diff display mode",
            cfg.diff_mode_cycle.as_str(),
        ),
        (
            "commit_log",
            "Show project commit log",
            cfg.commit_log.as_str(),
        ),
        (
            "info_widget_toggle",
            "Toggle info widget",
            cfg.info_widget_toggle.as_str(),
        ),
        (
            "new_terminal",
            "Spawn new terminal session",
            cfg.new_terminal.as_str(),
        ),
    ];

    let mut out = Vec::new();
    for (field, action, raw) in single {
        if let Some(chord) = KeyChord::parse(raw) {
            out.push(JcodeBinding {
                field: format!("keybindings.{field}"),
                action: action.to_string(),
                raw: raw.to_string(),
                chord,
            });
        }
    }

    // Multi-binding (comma-separated list) fields.
    let multi: [(&str, &str, &str); 5] = [
        (
            "scroll_to_bottom",
            "Jump to bottom of chat",
            cfg.scroll_to_bottom.as_str(),
        ),
        (
            "workspace_left",
            "Move to left workspace",
            cfg.workspace_left.as_str(),
        ),
        (
            "workspace_down",
            "Move to lower workspace",
            cfg.workspace_down.as_str(),
        ),
        (
            "workspace_up",
            "Move to upper workspace",
            cfg.workspace_up.as_str(),
        ),
        (
            "workspace_right",
            "Move to right workspace",
            cfg.workspace_right.as_str(),
        ),
    ];
    for (field, action, raw) in multi {
        for piece in raw.split(',') {
            let piece = piece.trim();
            if let Some(chord) = KeyChord::parse(piece) {
                out.push(JcodeBinding {
                    field: format!("keybindings.{field}"),
                    action: action.to_string(),
                    raw: piece.to_string(),
                    chord,
                });
            }
        }
    }

    // Built-in prompt-navigation fallbacks. These are not configurable fields:
    // `ScrollKeys::prompt_jump` always honors them in addition to the configured
    // `scroll_prompt_up`/`scroll_prompt_down`. On macOS in particular, Cmd+K /
    // Cmd+J move by prompt, which is exactly what a tiling window manager tends
    // to steal for window focus, so we must enumerate them to detect that.
    let fallbacks: &[(&str, &str)] = &[
        ("scroll_prompt_up", "cmd+k"),
        ("scroll_prompt_down", "cmd+j"),
        ("scroll_prompt_up", "cmd+["),
        ("scroll_prompt_down", "cmd+]"),
        ("scroll_prompt_up", "ctrl+["),
        ("scroll_prompt_down", "ctrl+]"),
    ];
    for (field, raw) in fallbacks {
        if let Some(chord) = KeyChord::parse(raw) {
            // Skip if a configured single-chord field already produced this exact
            // chord, to avoid duplicate conflict rows for the same keys.
            if out.iter().any(|b| b.chord == chord) {
                continue;
            }
            let action = if *field == "scroll_prompt_up" {
                "Jump to previous prompt (built-in)"
            } else {
                "Jump to next prompt (built-in)"
            };
            out.push(JcodeBinding {
                field: format!("keybindings.{field} (built-in fallback)"),
                action: action.to_string(),
                raw: (*raw).to_string(),
                chord,
            });
        }
    }

    // Built-in alternate-enter chords (not configurable). Terminals commonly
    // claim them (Ghostty binds `super+enter` to toggle_fullscreen), which
    // silently disables the queue/interleave shortcut, so enumerate them too.
    for raw in ["ctrl+enter", "cmd+enter"] {
        if let Some(chord) = KeyChord::parse(raw) {
            if out.iter().any(|b| b.chord == chord) {
                continue;
            }
            out.push(JcodeBinding {
                field: "alternate_enter (built-in)".to_string(),
                action: "Alternate send: queue or interleave, opposite of Enter (built-in)"
                    .to_string(),
                raw: raw.to_string(),
                chord,
            });
        }
    }

    out
}

/// Find conflicts between jcode's configured bindings and the discovered
/// machine bindings in `snapshot`.
///
/// Conflicts are deduplicated per `(jcode field, interceptor chord, source)` so
/// a single overlap is reported once even if the snapshot lists the same chord
/// multiple times (Ghostty, for example, lists `super+1` and `super+digit_1`).
pub fn detect_conflicts(cfg: &KeybindingsConfig, snapshot: &KeymapSnapshot) -> Vec<Conflict> {
    // Index discovered bindings by chord for O(1) lookup.
    let mut by_chord: HashMap<&KeyChord, Vec<&DiscoveredBinding>> = HashMap::new();
    for b in &snapshot.bindings {
        by_chord.entry(&b.chord).or_default().push(b);
    }

    let mut seen: std::collections::HashSet<(String, String, KeySource)> =
        std::collections::HashSet::new();
    let mut conflicts = Vec::new();

    for jcode in jcode_bindings(cfg) {
        let Some(interceptors) = by_chord.get(&jcode.chord) else {
            continue;
        };
        for interceptor in interceptors {
            let dedup_key = (
                jcode.field.clone(),
                interceptor.chord.canonical(),
                interceptor.source,
            );
            if !seen.insert(dedup_key) {
                continue;
            }
            conflicts.push(Conflict {
                jcode: jcode.clone(),
                interceptor: (*interceptor).clone(),
            });
        }
    }

    conflicts
}

/// A stable signature for a set of conflicts, used to decide whether to re-warn
/// the user. Two runs that find the same conflicts (regardless of order)
/// produce the same signature; any change (new conflict, resolved conflict,
/// rebind) produces a different one.
pub fn conflict_signature(conflicts: &[Conflict]) -> String {
    let mut parts: Vec<String> = conflicts
        .iter()
        .map(|c| {
            format!(
                "{}|{}|{}",
                c.jcode.field,
                c.jcode.chord.canonical(),
                c.interceptor.chord.canonical()
            )
        })
        .collect();
    parts.sort();
    parts.dedup();
    parts.join(";")
}

#[cfg(test)]
mod tests;
