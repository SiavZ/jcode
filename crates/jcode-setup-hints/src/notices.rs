// Purpose: Render launch tips, keymap conflict reports and terminal glyph disclosures.
// Invariants: Respect learned shortcuts and nudge limits, suppress repeated conflict signatures and clear resolved conflicts silently.
// Outbound module/file tree:
// crates/jcode-setup-hints/src/notices.rs
// ├── crates/jcode-config-types/src/lib.rs
// ├── crates/jcode-env/src/lib.rs
// ├── crates/jcode-setup-hints/src/keymap/chord.rs
// ├── crates/jcode-setup-hints/src/keymap/conflicts.rs
// ├── crates/jcode-setup-hints/src/keymap/mod.rs
// ├── crates/jcode-setup-hints/src/keymap/report.rs
// ├── crates/jcode-setup-hints/src/launch_hotkeys.rs
// ├── crates/jcode-setup-hints/src/lib.rs
// └── crates/jcode-setup-hints/src/macos_terminal.rs
// Inbound consuming file tree:
// crates/jcode-setup-hints/src/notices.rs
// ├── crates/jcode-setup-hints/src/lib.rs
// ├── crates/jcode-setup-hints/src/linux.rs
// ├── crates/jcode-setup-hints/src/setup_hints_tests.rs
// ├── crates/jcode-setup-hints/src/setup_hints_tests/fixtures.rs
// ├── crates/jcode-setup-hints/src/startup.rs
// └── crates/jcode-setup-hints/src/windows_setup.rs
use super::*;
#[cfg(any(test, target_os = "macos"))]
use macos_terminal::MacTerminalKind;
#[cfg(target_os = "macos")]
use macos_terminal::effective_macos_terminal;
use std::io::{self, IsTerminal};
/// Pure decision for the macOS terminal notice, given the detected terminal.
///
/// We deliberately only nudge for the default built-in Terminal.app: other
/// terminals (iTerm2, WezTerm, Alacritty, Ghostty, etc.) are fine, so we leave
/// them alone. Regardless of the result the nudge is marked handled so it is
/// only ever shown once. The notice is informational (no prompt, no AI handoff).
///
/// This mutates `state`'s nudge flags but does not persist; the caller is
/// responsible for saving.
#[cfg(any(test, target_os = "macos"))]
pub(super) fn macos_terminal_notice(
    state: &mut SetupHintsState,
    terminal: MacTerminalKind,
) -> Option<StartupHints> {
    state.mac_ghostty_guided = true;
    state.mac_ghostty_dismissed = true;

    if terminal != MacTerminalKind::AppleTerminal {
        return None;
    }

    let message = "The built-in macOS Terminal.app renders jcode poorly (slow, limited colors, no inline images). Consider a modern terminal such as Ghostty, iTerm2, or Alacritty for a much better experience.".to_string();

    Some(StartupHints::with_status_and_display(
        "Tip: Terminal.app renders jcode poorly. Try Ghostty, iTerm2, or Alacritty.".to_string(),
        "Terminal",
        message,
    ))
}

/// macOS entry point: show the one-time Terminal.app notice for the effective
/// terminal.
#[cfg(target_os = "macos")]
pub(super) fn nudge_macos_ghostty(state: &mut SetupHintsState) -> Option<StartupHints> {
    let hints = macos_terminal_notice(state, effective_macos_terminal());
    state.save_best_effort();
    hints
}

#[cfg(target_os = "macos")]
pub(super) fn macos_launch_hotkeys_notice(state: &SetupHintsState) -> Option<StartupHints> {
    let config = load_launch_hotkeys_config();
    if config.enabled == Some(false) {
        return None;
    }
    let (exe_path, last_dir, last_repo) = crate::launch_paths();
    let entries = launch_hotkeys::resolve_launch_hotkeys(&config, &exe_path, &last_dir, &last_repo);
    if entries.is_empty() {
        return None;
    }

    let rows: Vec<LaunchHotkeyRow> = entries
        .into_iter()
        .map(|entry| {
            let display = keymap::KeyChord::parse(&entry.chord)
                .map(|c| c.display_symbols())
                .unwrap_or_else(|| entry.chord.clone());
            LaunchHotkeyRow {
                chord: entry.chord,
                display,
                label: entry.label,
                self_dev: entry.args.iter().any(|arg| arg == "self-dev"),
            }
        })
        .collect();

    let lines = launch_hotkey_notice_lines(&rows, &state.launch_hotkey_usage, state.launch_count)?;

    Some(StartupHints::with_status_and_display(
        "Launch hotkeys available".to_string(),
        "Launch hotkeys",
        compact_launch_hotkey_notice(&lines),
    ))
}

/// One resolved launch hotkey row for the startup notice.
#[cfg_attr(not(any(target_os = "macos", target_os = "linux")), allow(dead_code))]
pub(crate) struct LaunchHotkeyRow {
    /// Canonical chord string used as the usage-tracking key (e.g. `cmd+;`).
    pub chord: String,
    /// Pretty, user-facing chord rendering (e.g. `⌘;` or `Super+;`).
    pub display: String,
    pub label: String,
    pub self_dev: bool,
}

/// Keep startup reminders focused on the shortcuts, not installation details.
#[cfg(any(test, target_os = "macos", target_os = "linux", windows))]
pub(crate) fn compact_launch_hotkey_notice(lines: &[String]) -> String {
    format!("Hotkeys: {}", lines.join(" · "))
}

/// Decide which launch-hotkey lines to surface on the first launch. Pure so
/// the one-time onboarding policy is tested without config or filesystem I/O.
///
/// Policy:
/// - Hide a per-repo binding once it has been used `LAUNCH_HOTKEY_LEARNED_USES`
///   times (the user has clearly internalized it).
/// - Never repeat the notice after the first launch, even if no binding has
///   been used. Choosing not to use global hotkeys should not cause nagging.
/// - Returns `None` when nothing should be shown.
#[cfg(any(test, target_os = "macos", target_os = "linux", windows))]
pub(crate) fn launch_hotkey_notice_lines(
    rows: &[LaunchHotkeyRow],
    usage: &HashMap<String, u64>,
    launch_count: u64,
) -> Option<Vec<String>> {
    if rows.is_empty() || launch_count != 1 {
        return None;
    }

    let uses_for = |chord: &str| usage.get(chord).copied().unwrap_or(0);

    let lines: Vec<String> = rows
        .iter()
        .filter(|row| uses_for(&row.chord) < LAUNCH_HOTKEY_LEARNED_USES)
        .map(|row| {
            let suffix = if row.self_dev { " [self-dev]" } else { "" };
            format!("{} → {}{}", row.display, row.label, suffix)
        })
        .collect();

    if lines.is_empty() { None } else { Some(lines) }
}

/// Pure debounce decision for the keybinding-conflict notice.
///
/// Given the freshly-computed conflict `signature` and the `previous` signature
/// we last stored, decide what to do. Separated from I/O so the
/// warn-once-per-change policy can be unit-tested without touching the machine
/// or the filesystem.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ConflictHintDecision {
    /// Nothing changed since last time; stay silent and leave state untouched.
    Unchanged,
    /// The conflict set changed but is now empty (resolved); update the stored
    /// signature but show nothing.
    ResolvedSilently,
    /// New or changed conflicts; update the stored signature and show a notice.
    Warn,
}

pub(crate) fn conflict_hint_decision(signature: &str, previous: &str) -> ConflictHintDecision {
    if signature == previous {
        ConflictHintDecision::Unchanged
    } else if signature.is_empty() {
        ConflictHintDecision::ResolvedSilently
    } else {
        ConflictHintDecision::Warn
    }
}

/// Check whether jcode's keybindings conflict with shortcuts owned by the
/// terminal or the OS, and return a one-time startup notice when the set of
/// conflicts has changed since we last warned.
///
/// This is config-aware (the caller passes the user's live keybindings) and
/// debounced via a stored signature: a user is warned once per distinct
/// conflict set and never nagged about the same conflicts on subsequent
/// launches. Returns `None` when there are no conflicts, when nothing changed,
/// or when input is not a real TTY.
///
/// The actual diagnostics are always available on demand via the `/keys`
/// command; this only surfaces the proactive heads-up.
pub fn maybe_show_keymap_conflict_hint(
    keybindings: &jcode_config_types::KeybindingsConfig,
) -> Option<StartupHints> {
    if !io::stdin().is_terminal() || !io::stderr().is_terminal() {
        return None;
    }

    let snapshot = keymap::snapshot_cached_or_refresh();
    let mut state = SetupHintsState::load();
    let (hint, changed) = keymap_conflict_hint_for(keybindings, &snapshot, &mut state);
    if changed {
        state.save_best_effort();
    }
    hint
}

/// Core of [`maybe_show_keymap_conflict_hint`], separated from TTY detection and
/// disk I/O so the full decision + state-update path is unit-testable.
///
/// Returns the optional notice and whether `state` was mutated (and therefore
/// should be persisted by the caller).
pub(crate) fn keymap_conflict_hint_for(
    keybindings: &jcode_config_types::KeybindingsConfig,
    snapshot: &keymap::KeymapSnapshot,
    state: &mut SetupHintsState,
) -> (Option<StartupHints>, bool) {
    let conflicts = keymap::detect_conflicts(keybindings, snapshot);
    let signature = keymap::conflict_signature(&conflicts);

    match conflict_hint_decision(&signature, &state.keymap_conflict_signature) {
        ConflictHintDecision::Unchanged => (None, false),
        ConflictHintDecision::ResolvedSilently => {
            state.keymap_conflict_signature = signature;
            (None, true)
        }
        ConflictHintDecision::Warn => {
            state.keymap_conflict_signature = signature;
            let hint = keymap::render_status_line(keybindings, snapshot).map(|status| {
                let display = keymap::render_report(keybindings, snapshot);
                StartupHints::with_status_and_display(status, "Keybindings", display)
            });
            (hint, true)
        }
    }
}

/// Whether the current terminal triggers jcode's glyph-safe color quantization
/// (macOS VS Code integrated terminal / Apple Terminal). Mirrors the detection
/// in `jcode-tui-style`'s color module and `jcode-app-core::perf` so the
/// disclosure fires exactly when the behavior is active. Overridable with
/// `JCODE_GLYPH_SAFE_MODE=on|off`.
fn glyph_safe_mode_active() -> bool {
    if let Ok(raw) = jcode_env::var("JCODE_GLYPH_SAFE_MODE") {
        match raw.trim().to_ascii_lowercase().as_str() {
            "1" | "true" | "yes" | "on" => return true,
            "0" | "false" | "no" | "off" => return false,
            _ => {}
        }
    }
    if !cfg!(target_os = "macos") {
        return false;
    }
    match jcode_env::var("TERM_PROGRAM") {
        Ok(tp) => {
            let tp = tp.to_ascii_lowercase();
            tp == "vscode" || tp == "apple_terminal"
        }
        Err(_) => false,
    }
}

/// One-time disclosure that glyph-safe mode (256-color quantization) is active,
/// shown the first time jcode launches in a fragile-glyph terminal. Discloses
/// the tradeoff (slightly reduced color fidelity) and how to opt out.
pub fn maybe_show_glyph_safe_notice() -> Option<StartupHints> {
    if !io::stdin().is_terminal() || !io::stderr().is_terminal() {
        return None;
    }
    let mut state = SetupHintsState::load();
    let (hint, changed) = glyph_safe_notice_for(glyph_safe_mode_active(), &mut state);
    if changed {
        state.save_best_effort();
    }
    hint
}

/// Core of [`maybe_show_glyph_safe_notice`], split out for unit testing.
/// Returns the optional notice and whether `state` was mutated.
pub(crate) fn glyph_safe_notice_for(
    active: bool,
    state: &mut SetupHintsState,
) -> (Option<StartupHints>, bool) {
    if !active || state.glyph_safe_notice_shown {
        return (None, false);
    }
    state.glyph_safe_notice_shown = true;
    let status =
        "Glyph-safe mode: colors quantized to 256 to avoid this terminal's glyph corruption."
            .to_string();
    let display = "This terminal (VS Code integrated terminal / Apple Terminal on macOS) corrupts \
its glyph cache under jcode's full-color animations, rendering letters as boxes. \
jcode automatically quantizes colors to the 256-palette here to keep text readable; \
the only tradeoff is slightly reduced color fidelity. Animations still run. \
For full color, use Ghostty, iTerm2, kitty, or WezTerm, or set JCODE_GLYPH_SAFE_MODE=off."
        .to_string();
    (
        Some(StartupHints::with_status_and_display(
            status, "Display", display,
        )),
        true,
    )
}
