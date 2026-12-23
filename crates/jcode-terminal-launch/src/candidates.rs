// Purpose: Detect emulator and multiplexer context and order unique launch candidates by platform.
// Invariants: Prefer an explicit override and use a nonempty client snapshot in place of inherited terminal identity.
// Outbound module/file tree:
// crates/jcode-terminal-launch/src/candidates.rs
// ├── crates/jcode-env/src/lib.rs
// ├── crates/jcode-terminal-launch/src/command.rs
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-terminal-launch/src/candidates.rs
// ├── crates/jcode-terminal-launch/src/lib.rs
// ├── crates/jcode-terminal-launch/src/lib_spawn_command.rs
// ├── crates/jcode-terminal-launch/src/lib_tests/part_01.rs
// ├── crates/jcode-terminal-launch/src/lib_tests/part_02.rs
// └── crates/jcode-terminal-launch/src/windows_portable_tests.rs
use super::command::terminal_env_var;
#[cfg(target_os = "macos")]
use std::path::Path;

fn push_unique_terminal(candidates: &mut Vec<String>, term: impl Into<String>) {
    let term = term.into();
    if term.trim().is_empty() {
        return;
    }
    if !candidates.iter().any(|candidate| candidate == &term) {
        candidates.push(term);
    }
}

#[cfg(unix)]
pub(super) fn terminal_env_value(
    client_terminal_env: &[(String, String)],
    key: &str,
) -> Option<String> {
    if client_terminal_env.is_empty() {
        return terminal_env_var(key).filter(|value| !value.is_empty());
    }

    client_terminal_env
        .iter()
        .find(|(candidate, _)| candidate == key)
        .map(|(_, value)| value.clone())
        .filter(|value| !value.is_empty())
}

#[cfg(unix)]
pub(super) fn detected_resume_terminal_with_client_env(
    client_terminal_env: &[(String, String)],
) -> Option<String> {
    let is_set = |key| terminal_env_value(client_terminal_env, key).is_some();
    // Herdr is a terminal multiplexer, so headed sessions should remain in the
    // workspace that requested them instead of escaping into the underlying
    // emulator. Prefer it even when the pane also advertises kitty/wezterm.
    if is_set("HERDR_ENV") && is_set("HERDR_PANE_ID") {
        return Some("herdr".to_string());
    }
    if is_set("HANDTERM_SESSION") || is_set("HANDTERM_PID") {
        return Some("handterm".to_string());
    }
    if terminal_env_value(client_terminal_env, "TERM_PROGRAM")
        .is_some_and(|value| value.eq_ignore_ascii_case("handterm"))
    {
        return Some("handterm".to_string());
    }
    if is_set("ZELLIJ") && (is_set("ZELLIJ_PANE_ID") || is_set("ZELLIJ_SESSION_NAME")) {
        return Some("zellij".to_string());
    }
    if is_set("STY") {
        return Some("screen".to_string());
    }
    if is_set("KITTY_PID") {
        return Some("kitty".to_string());
    }
    if is_set("WEZTERM_EXECUTABLE") || is_set("WEZTERM_PANE") {
        return Some("wezterm".to_string());
    }
    if is_set("ALACRITTY_WINDOW_ID") {
        return Some("alacritty".to_string());
    }
    if is_set("GHOSTTY_RESOURCES_DIR") || is_set("GHOSTTY_BIN_DIR") {
        return Some("ghostty".to_string());
    }

    let term_program = terminal_env_value(client_terminal_env, "TERM_PROGRAM")
        .map(|value| value.to_ascii_lowercase());
    if let Some(term) = match term_program.as_deref() {
        Some("ghostty") => Some("ghostty"),
        Some("kitty") => Some("kitty"),
        Some("wezterm") => Some("wezterm"),
        Some("alacritty") => Some("alacritty"),
        _ => None,
    } {
        return Some(term.to_string());
    }

    #[cfg(target_os = "macos")]
    {
        match term_program.as_deref() {
            Some("iterm.app") | Some("iterm2") => Some("iterm2".to_string()),
            Some("apple_terminal") | Some("terminal") => Some("terminal".to_string()),
            _ => None,
        }
    }

    #[cfg(not(target_os = "macos"))]
    {
        None
    }
}

#[cfg(target_os = "macos")]
fn macos_app_installed(app_name: &str) -> bool {
    let system_app = Path::new("/Applications").join(app_name);
    if system_app.is_dir() {
        return true;
    }
    if let Some(home) = jcode_env::home_dir()
        && home.join("Applications").join(app_name).is_dir()
    {
        return true;
    }
    false
}

#[cfg(target_os = "macos")]
fn macos_current_terminal_is(term: &str) -> bool {
    detected_resume_terminal().as_deref() == Some(term)
}

#[cfg(target_os = "macos")]
fn macos_should_try_app_terminal(term: &str) -> bool {
    match term {
        "ghostty" => macos_current_terminal_is("ghostty") || macos_app_installed("Ghostty.app"),
        "kitty" => {
            macos_current_terminal_is("kitty")
                || macos_app_installed("kitty.app")
                || macos_app_installed("Kitty.app")
        }
        "wezterm" => {
            macos_current_terminal_is("wezterm")
                || macos_app_installed("WezTerm.app")
                || macos_app_installed("wezterm.app")
        }
        "alacritty" => {
            macos_current_terminal_is("alacritty") || macos_app_installed("Alacritty.app")
        }
        "iterm2" => {
            macos_current_terminal_is("iterm2")
                || macos_app_installed("iTerm.app")
                || macos_app_installed("iTerm2.app")
        }
        // Apple Terminal ships with every macOS install, so it is the guaranteed
        // last-resort fallback and is always worth trying.
        "terminal" => true,
        _ => true,
    }
}

/// Ordered macOS terminal preference list used when spawning a new window.
///
/// Earlier entries are preferred. Apple's built-in `Terminal.app` is intentionally
/// last because it is the guaranteed fallback that exists on every macOS install,
/// while the modern terminals above it are only attempted when actually
/// installed (or currently in use). See `macos_should_try_app_terminal`.
#[cfg(target_os = "macos")]
const MACOS_TERMINAL_PREFERENCE: &[&str] = &[
    "ghostty",
    "kitty",
    "wezterm",
    "alacritty",
    "iterm2",
    "terminal",
];

#[cfg(unix)]
pub fn detected_resume_terminal() -> Option<String> {
    detected_resume_terminal_with_client_env(&[])
}

#[cfg(not(unix))]
pub fn detected_resume_terminal() -> Option<String> {
    if jcode_env::var("WT_SESSION").is_ok() {
        return Some("wt".to_string());
    }
    if jcode_env::var("WEZTERM_EXECUTABLE").is_ok() || jcode_env::var("WEZTERM_PANE").is_ok() {
        return Some("wezterm".to_string());
    }
    if jcode_env::var("ALACRITTY_WINDOW_ID").is_ok() {
        return Some("alacritty".to_string());
    }
    None
}

#[cfg(unix)]
pub(super) fn resume_terminal_candidates_with_client_env(
    client_terminal_env: &[(String, String)],
    configured_terminal: Option<&str>,
) -> Vec<String> {
    let mut candidates = Vec::new();
    if let Some(term) = configured_terminal {
        push_unique_terminal(&mut candidates, term);
    }

    // A tmux client already owns the user's terminal layout. Prefer a pane in
    // that exact client over opening another emulator window. Explicit
    // JCODE_TERMINAL and configured spawn hooks still take precedence.
    let in_herdr = terminal_env_value(client_terminal_env, "HERDR_ENV").is_some()
        && terminal_env_value(client_terminal_env, "HERDR_PANE_ID").is_some();
    let in_inner_multiplexer = in_herdr
        || terminal_env_value(client_terminal_env, "ZELLIJ").is_some()
        || terminal_env_value(client_terminal_env, "STY").is_some();
    if !in_inner_multiplexer
        && terminal_env_value(client_terminal_env, "TMUX").is_some()
        && terminal_env_value(client_terminal_env, "TMUX_PANE").is_some()
    {
        push_unique_terminal(&mut candidates, "tmux");
    }
    if let Some(term) = detected_resume_terminal_with_client_env(client_terminal_env) {
        push_unique_terminal(&mut candidates, term);
    }

    #[cfg(target_os = "macos")]
    {
        for &term in MACOS_TERMINAL_PREFERENCE {
            if macos_should_try_app_terminal(term) {
                push_unique_terminal(&mut candidates, term);
            }
        }
    }

    #[cfg(not(target_os = "macos"))]
    {
        for term in [
            "handterm",
            "ghostty",
            "kitty",
            "wezterm",
            "alacritty",
            "gnome-terminal",
            "konsole",
            "xterm",
            "foot",
        ] {
            push_unique_terminal(&mut candidates, term);
        }
    }

    candidates
}

#[cfg(any(not(unix), test))]
pub(super) fn windows_resume_terminal_candidates_with(
    configured_terminal: Option<String>,
    detected_terminal: Option<String>,
) -> Vec<String> {
    let mut candidates = Vec::new();
    if let Some(term) = configured_terminal {
        push_unique_terminal(&mut candidates, term);
    }
    if let Some(term) = detected_terminal {
        push_unique_terminal(&mut candidates, term);
    }
    for term in ["alacritty", "wt", "wezterm", "cmd"] {
        push_unique_terminal(&mut candidates, term);
    }
    candidates
}

pub fn resume_terminal_candidates() -> Vec<String> {
    let configured_terminal = terminal_env_var("JCODE_TERMINAL");
    #[cfg(unix)]
    {
        resume_terminal_candidates_with_client_env(&[], configured_terminal.as_deref())
    }
    #[cfg(not(unix))]
    {
        windows_resume_terminal_candidates_with(configured_terminal, detected_resume_terminal())
    }
}
