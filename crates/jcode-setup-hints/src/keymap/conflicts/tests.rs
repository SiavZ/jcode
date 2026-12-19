// Purpose: Exercise configured and default bindings against synthetic keymap snapshots.
// Invariants: Assert source filtering, overlap handling and deterministic signatures on reordered data.
// Outbound module/file tree:
// crates/jcode-setup-hints/src/keymap/conflicts/tests.rs
// ├── crates/jcode-config-types/src/lib.rs
// ├── crates/jcode-setup-hints/src/keymap/chord.rs
// ├── crates/jcode-setup-hints/src/keymap/conflicts.rs
// ├── crates/jcode-setup-hints/src/keymap/mod.rs
// └── crates/jcode-setup-hints/src/keymap/source.rs
use super::*;
use crate::keymap::source::KeySource;

fn term_binding(canonical_keys: &str, action: &str) -> DiscoveredBinding {
    DiscoveredBinding {
        chord: KeyChord::parse(canonical_keys).unwrap(),
        source: KeySource::Terminal,
        action: action.to_string(),
        raw: format!("{canonical_keys}={action}"),
        tool: String::new(),
    }
}

fn app_binding(canonical_keys: &str, action: &str, tool: &str) -> DiscoveredBinding {
    DiscoveredBinding {
        chord: KeyChord::parse(canonical_keys).unwrap(),
        source: KeySource::ExternalApp,
        action: action.to_string(),
        raw: canonical_keys.to_string(),
        tool: tool.to_string(),
    }
}

fn snapshot_with(bindings: Vec<DiscoveredBinding>) -> KeymapSnapshot {
    KeymapSnapshot {
        version: 1,
        captured_at: "0".to_string(),
        os: "macos".to_string(),
        terminal: "Ghostty".to_string(),
        terminal_version: String::new(),
        bindings,
    }
}

#[test]
fn enumerates_default_bindings() {
    let cfg = KeybindingsConfig::default();
    let binds = jcode_bindings(&cfg);
    // The defaults include model_switch_next = ctrl+tab.
    assert!(
        binds.iter().any(
            |b| b.field == "keybindings.model_switch_next" && b.chord.canonical() == "ctrl+tab"
        ),
        "expected model_switch_next ctrl+tab in {binds:#?}"
    );
    // Workspace nav defaults are alt+h/j/k/l.
    assert!(
        binds
            .iter()
            .any(|b| b.field == "keybindings.workspace_left" && b.chord.canonical() == "alt+h")
    );
}

#[test]
fn detects_ghostty_ctrl_tab_conflict() {
    let cfg = KeybindingsConfig::default();
    let snapshot = snapshot_with(vec![
        term_binding("ctrl+tab", "next_tab"),
        term_binding("ctrl+shift+tab", "previous_tab"),
    ]);
    let conflicts = detect_conflicts(&cfg, &snapshot);
    let fields: Vec<&str> = conflicts.iter().map(|c| c.jcode.field.as_str()).collect();
    assert!(fields.contains(&"keybindings.model_switch_next"));
    assert!(fields.contains(&"keybindings.model_switch_prev"));
    let summary = conflicts[0].summary();
    assert!(summary.contains("model"), "summary was: {summary}");
    assert!(summary.contains("terminal"), "summary was: {summary}");
}

#[test]
fn detects_window_manager_prompt_jump_conflict() {
    // The motivating case: a tiling WM (OmniWM) binds Cmd+J / Cmd+K to window
    // focus, shadowing jcode's built-in prompt navigation fallback.
    let cfg = KeybindingsConfig::default();
    let snapshot = snapshot_with(vec![
        app_binding("cmd+j", "focus.down", "OmniWM"),
        app_binding("cmd+k", "focus.up", "OmniWM"),
    ]);
    let conflicts = detect_conflicts(&cfg, &snapshot);
    assert_eq!(conflicts.len(), 2, "both Cmd+J and Cmd+K should conflict");
    // The interceptor is attributed to the specific tool, not a generic label.
    let summary = conflicts[0].summary();
    assert!(summary.contains("OmniWM"), "summary was: {summary}");
    assert!(summary.contains("prompt"), "summary was: {summary}");
    assert!(
        conflicts
            .iter()
            .all(|c| c.jcode.field.contains("built-in fallback")),
        "prompt-jump fallback fields should be flagged"
    );
}

#[test]
fn detects_terminal_claiming_alternate_enter() {
    // Issue #1500: Ghostty's default `super+enter=toggle_fullscreen`
    // swallows the built-in Cmd+Enter alternate-send chord.
    let cfg = KeybindingsConfig::default();
    let snapshot = snapshot_with(vec![term_binding("super+enter", "toggle_fullscreen")]);
    let conflicts = detect_conflicts(&cfg, &snapshot);
    assert_eq!(conflicts.len(), 1, "conflicts: {conflicts:?}");
    assert!(conflicts[0].jcode.field.contains("alternate_enter"));
}

#[test]
fn no_conflict_when_chords_differ() {
    let cfg = KeybindingsConfig::default();
    let snapshot = snapshot_with(vec![term_binding("cmd+t", "new_tab")]);
    // jcode has no cmd+t binding by default.
    assert!(detect_conflicts(&cfg, &snapshot).is_empty());
}

#[test]
fn deduplicates_repeated_interceptor_chords() {
    let cfg = KeybindingsConfig {
        side_panel_toggle: "cmd+1".to_string(),
        ..Default::default()
    };
    // Ghostty lists both super+1 and super+digit_1 for goto_tab:1.
    let snapshot = snapshot_with(vec![
        term_binding("cmd+1", "goto_tab:1"),
        term_binding("cmd+1", "goto_tab:1"),
    ]);
    let conflicts = detect_conflicts(&cfg, &snapshot);
    assert_eq!(conflicts.len(), 1, "duplicate interceptors should collapse");
}

#[test]
fn disabled_binding_is_not_reported() {
    let cfg = KeybindingsConfig {
        model_switch_next: "none".to_string(),
        ..Default::default()
    };
    let snapshot = snapshot_with(vec![term_binding("ctrl+tab", "next_tab")]);
    let conflicts = detect_conflicts(&cfg, &snapshot);
    assert!(
        !conflicts
            .iter()
            .any(|c| c.jcode.field == "keybindings.model_switch_next")
    );
}

#[test]
fn signature_is_order_independent_and_changes_on_diff() {
    let cfg = KeybindingsConfig::default();
    let snap_a = snapshot_with(vec![
        term_binding("ctrl+tab", "next_tab"),
        term_binding("ctrl+shift+tab", "previous_tab"),
    ]);
    // Same conflicts, reversed discovery order.
    let snap_b = snapshot_with(vec![
        term_binding("ctrl+shift+tab", "previous_tab"),
        term_binding("ctrl+tab", "next_tab"),
    ]);
    let sig_a = conflict_signature(&detect_conflicts(&cfg, &snap_a));
    let sig_b = conflict_signature(&detect_conflicts(&cfg, &snap_b));
    assert_eq!(sig_a, sig_b, "signature must be order-independent");

    let snap_c = snapshot_with(vec![term_binding("ctrl+tab", "next_tab")]);
    let sig_c = conflict_signature(&detect_conflicts(&cfg, &snap_c));
    assert_ne!(
        sig_a, sig_c,
        "different conflict set => different signature"
    );

    // No conflicts => empty signature.
    let clean = snapshot_with(vec![term_binding("cmd+t", "new_tab")]);
    assert_eq!(conflict_signature(&detect_conflicts(&cfg, &clean)), "");
}
