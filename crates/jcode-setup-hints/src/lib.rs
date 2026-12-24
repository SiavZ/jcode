// Purpose: Persist launch history, dismissal budgets and learned chords and load launch settings.
// Invariants: Keep legacy aliases, recover missing or invalid primary state from backup and skip home in last-directory tracking.
// Outbound module/file tree:
// crates/jcode-setup-hints/src/lib.rs
// ├── crates/jcode-config-types/src/lib.rs
// ├── crates/jcode-env/src/lib.rs
// ├── crates/jcode-logging/src/lib.rs
// ├── crates/jcode-setup-hints/src/cli_launch_hints.rs
// ├── crates/jcode-setup-hints/src/commands.rs
// ├── crates/jcode-setup-hints/src/keymap/chord.rs
// ├── crates/jcode-setup-hints/src/keymap/mod.rs
// ├── crates/jcode-setup-hints/src/launch_hotkeys.rs
// ├── crates/jcode-setup-hints/src/linux.rs
// ├── crates/jcode-setup-hints/src/linux_env.rs
// ├── crates/jcode-setup-hints/src/linux_niri.rs
// ├── crates/jcode-setup-hints/src/macos_install.rs
// ├── crates/jcode-setup-hints/src/macos_launcher.rs
// ├── crates/jcode-setup-hints/src/macos_listener.rs
// ├── crates/jcode-setup-hints/src/macos_terminal.rs
// ├── crates/jcode-setup-hints/src/notices.rs
// ├── crates/jcode-setup-hints/src/setup_hints_tests.rs
// ├── crates/jcode-setup-hints/src/startup.rs
// ├── crates/jcode-setup-hints/src/windows_bindings.rs
// ├── crates/jcode-setup-hints/src/windows_hotkeys.rs
// ├── crates/jcode-setup-hints/src/windows_listener.rs
// ├── crates/jcode-setup-hints/src/windows_setup.rs
// ├── crates/jcode-storage/src/lib.rs
// ├── external: anyhow [runtime]
// ├── external: serde [runtime]
// └── external: toml [runtime]
// Inbound consuming file tree:
// crates/jcode-setup-hints/src/lib.rs
// ├── crates/jcode-app-core/src/setup_hints.rs
// ├── crates/jcode-setup-hints/src/cli_launch_hints.rs
// ├── crates/jcode-setup-hints/src/cli_launch_hints/shortcut.rs
// ├── crates/jcode-setup-hints/src/cli_launch_hints/tests.rs
// ├── crates/jcode-setup-hints/src/commands.rs
// ├── crates/jcode-setup-hints/src/linux.rs
// ├── crates/jcode-setup-hints/src/macos_install.rs
// ├── crates/jcode-setup-hints/src/macos_launcher.rs
// ├── crates/jcode-setup-hints/src/macos_listener.rs
// ├── crates/jcode-setup-hints/src/notices.rs
// ├── crates/jcode-setup-hints/src/setup_hints_tests.rs
// ├── crates/jcode-setup-hints/src/setup_hints_tests/fixtures.rs
// ├── crates/jcode-setup-hints/src/setup_hints_tests/launch_agent.rs
// ├── crates/jcode-setup-hints/src/startup.rs
// ├── crates/jcode-setup-hints/src/windows_bindings.rs
// ├── crates/jcode-setup-hints/src/windows_listener.rs
// └── crates/jcode-setup-hints/src/windows_setup.rs
#![deny(unsafe_code)]
//! Platform setup hints shown on startup.
//!
//! - Windows: suggest native Alt launch hotkeys plus Copilot-key setup and terminal setup.
//! - macOS: if the user is on the default built-in Terminal.app, show a one-time
//!   notice that it renders jcode poorly and suggest a modern terminal (Ghostty).
//! - Linux: create a .desktop launcher file.
//!
//! Each nudge can be dismissed permanently with "Don't ask again".
//! State is persisted in `~/.jcode/setup_hints.json`.

// Several launch-hotkey helpers are gated `#[cfg(any(test, target_os = "macos"))]`
// because the unit tests exercise the macOS launch-hotkey notice logic on every
// platform. In a non-macOS *test* build their only production callers (the
// `#[cfg(target_os = "macos")]` notice/install paths) are compiled out, so the
// helpers the tests don't call directly look dead. They are real macOS code, so
// silence dead_code only for that specific build shape instead of deleting them.
#![cfg_attr(all(test, not(target_os = "macos")), allow(dead_code))]

use anyhow::Result;
use jcode_storage as storage;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::PathBuf;

pub mod keymap;

mod cli_launch_hints;

#[cfg(any(test, target_os = "macos", target_os = "linux", windows))]
mod launch_hotkeys;
#[cfg(any(test, target_os = "linux"))]
mod linux_env;
#[cfg(any(test, target_os = "linux"))]
mod linux_niri;
#[cfg(any(test, target_os = "macos"))]
mod macos_launcher;
#[cfg(any(test, target_os = "macos"))]
mod macos_terminal;
#[cfg(any(test, windows))]
mod windows_hotkeys;
#[cfg(windows)]
mod windows_setup;

mod commands;
#[cfg(any(test, target_os = "linux"))]
mod linux;
#[cfg(any(test, target_os = "macos"))]
mod macos_install;
mod macos_listener;
mod notices;
mod startup;
#[cfg(windows)]
mod windows_bindings;
#[cfg(windows)]
mod windows_listener;

pub use commands::{
    reinstall_launch_hotkeys_after_config_change, run_setup_hotkey, run_setup_launcher,
};
#[cfg(any(test, target_os = "macos"))]
pub use macos_install::MacHotkeyAction;
#[cfg(target_os = "macos")]
pub use macos_install::launch_jcode_in_macos_terminal;
pub use macos_listener::run_macos_hotkey_listener_main_thread;
pub use notices::{maybe_show_glyph_safe_notice, maybe_show_keymap_conflict_hint};
pub use startup::maybe_show_setup_hints;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct SetupHintsState {
    pub launch_count: u64,
    pub hotkey_configured: bool,
    pub hotkey_dismissed: bool,
    #[serde(alias = "wezterm_configured")]
    pub alacritty_configured: bool,
    #[serde(alias = "wezterm_dismissed")]
    pub alacritty_dismissed: bool,
    #[serde(default)]
    pub desktop_shortcut_created: bool,
    #[serde(default = "default_true")]
    pub startup_spawn_hint_dismissed: bool,
    pub mac_ghostty_guided: bool,
    pub mac_ghostty_dismissed: bool,
    /// Number of times we have shown the terminal/setup nudge prompt to the user
    /// (across all platforms). Used to cap the total number of nudges so we never
    /// pester someone forever if they keep choosing "Not now".
    #[serde(default)]
    pub terminal_nudge_count: u64,
    /// Version of the installed macOS Cmd+; hotkey listener. Bumped when the
    /// listener implementation changes in a way that requires reinstalling the
    /// LaunchAgent for already-configured users (e.g. the run-loop fix that made
    /// the hotkey actually fire). `0` = legacy/unknown.
    #[serde(default)]
    pub hotkey_listener_version: u32,
    /// Version of the cross-platform launch command metadata. Bumped when
    /// generated macOS/Linux/Windows launchers need refreshing so successful
    /// shortcut use continues feeding the learned-keybinding state.
    #[serde(default)]
    pub launch_hotkey_tracking_version: u32,
    /// Canonical signature of the keybinding conflicts we last warned the user
    /// about (sorted, joined chord+field pairs). Empty means "no conflicts known
    /// / never warned". We only re-show the startup conflict notice when this
    /// signature changes, so users are warned once per distinct conflict set and
    /// never nagged about the same conflicts on every launch.
    #[serde(default)]
    pub keymap_conflict_signature: String,
    /// Whether we've shown the one-time "glyph-safe mode is active" disclosure
    /// for fragile-glyph terminals (macOS VS Code integrated terminal / Apple
    /// Terminal). We surface the tradeoff once per install so the user knows
    /// colors are quantized to 256 to avoid the terminal's glyph corruption.
    #[serde(default)]
    pub glyph_safe_notice_shown: bool,
    /// Counts successful launches by canonical launch-hotkey chord. Used to stop
    /// showing already-learned repo hotkey hints.
    #[serde(default)]
    pub launch_hotkey_usage: HashMap<String, u64>,
    /// Last time a launch-shortcut reminder was shown for each external CLI.
    /// Keys are stable source ids such as `claude` and `codex`; values are Unix
    /// timestamps in seconds.
    #[serde(default)]
    pub cli_launch_hint_last_shown: HashMap<String, u64>,
    /// Lifetime reminder count per external CLI. The native SessionStart hooks
    /// may fire on every launch, but the reminder intentionally stops after a
    /// small number of spaced repetitions.
    #[serde(default)]
    pub cli_launch_hint_shown_count: HashMap<String, u64>,
    /// Set once the first-run onboarding start choice ("Find bugs in my most
    /// active repo" / "Start a new session") has been shown. Onboarding never
    /// auto-starts again after this.
    #[serde(default)]
    pub onboarding_start_choice_shown: bool,
}

/// Serde default helper: fields documented as "true by default".
fn default_true() -> bool {
    true
}

impl Default for SetupHintsState {
    fn default() -> Self {
        Self {
            launch_count: 0,
            hotkey_configured: false,
            hotkey_dismissed: false,
            alacritty_configured: false,
            alacritty_dismissed: false,
            desktop_shortcut_created: false,
            // Dismissed by default: the system-wide launch-hotkey spawn notice is
            // opt-in noise, so new state starts with it suppressed.
            startup_spawn_hint_dismissed: true,
            mac_ghostty_guided: false,
            mac_ghostty_dismissed: false,
            terminal_nudge_count: 0,
            hotkey_listener_version: 0,
            launch_hotkey_tracking_version: 0,
            keymap_conflict_signature: String::new(),
            glyph_safe_notice_shown: false,
            launch_hotkey_usage: HashMap::new(),
            cli_launch_hint_last_shown: HashMap::new(),
            cli_launch_hint_shown_count: HashMap::new(),
            onboarding_start_choice_shown: false,
        }
    }
}

/// Current macOS hotkey listener implementation version.
///
/// Increment this whenever the listener needs to be reinstalled for existing
/// users on update. History:
/// - 1: pump the Core Foundation run loop on the main thread so Cmd+; fires
///   (previously the listener blocked and never delivered events).
/// - 2: promote the launchd process to a UIElement app (`TransformProcessType`)
///   and run the Carbon application event loop, so a faceless background
///   process is actually eligible to receive `RegisterEventHotKey` events.
///   Version 1 still never fired because the process had no window-server
///   connection.
/// - 3: register three launch hotkeys instead of one. `Cmd+;` opens jcode in
///   `$HOME`, `Cmd+'` opens it in the last project directory, and `Cmd+Shift+'`
///   opens a self-dev session in the last jcode repo. Existing users are
///   migrated so the extra scripts/registrations are installed on update.
/// - 4: hotkeys are config-driven. The installer resolves `[launch_hotkeys]`
///   from config (empty -> the same three built-ins) into per-entry scripts and
///   a `plan.json`; the listener registers chords from that plan. Existing users
///   migrate so the plan file and per-entry scripts are written, enabling the
///   baked per-repo hotkeys auto-import can add.
/// - 5: the listener launches configured repos directly through
///   `jcode-terminal-launch`, avoiding the generated shell-script hop on hotkey
///   press. Scripts/plan are still written for compatibility and diagnostics.
/// - 6: direct launches pass `--spawn-hotkey` into the new Jcode process so
///   global shortcut proficiency is recorded by the same cross-platform path.
#[cfg(any(test, target_os = "macos"))]
pub const HOTKEY_LISTENER_VERSION: u32 = 6;

/// Current version of generated launch commands carrying learning metadata.
const LAUNCH_HOTKEY_TRACKING_VERSION: u32 = 1;

/// Maximum number of times we will ever show the terminal/setup nudge prompt
/// to a user (across all launches and platforms). After this many nudges we stop
/// asking, even if the user never explicitly picked "Don't ask again".
pub const MAX_TERMINAL_NUDGES: u64 = 5;
const LAUNCH_HOTKEY_LEARNED_USES: u64 = 3;

#[derive(Debug, Clone, Default)]
pub struct StartupHints {
    pub auto_send_message: Option<String>,
    pub status_notice: Option<String>,
    pub display_message: Option<(String, String)>,
}

impl StartupHints {
    fn with_spawn_notice(message: String) -> Self {
        Self {
            auto_send_message: None,
            status_notice: Some(message.clone()),
            display_message: Some(("Launch".to_string(), message)),
        }
    }

    fn with_status_and_display(
        status_notice: String,
        title: impl Into<String>,
        display_message: String,
    ) -> Self {
        Self {
            auto_send_message: None,
            status_notice: Some(status_notice),
            display_message: Some((title.into(), display_message)),
        }
    }
}

impl SetupHintsState {
    fn path() -> Result<PathBuf> {
        Ok(storage::jcode_dir()?.join("setup_hints.json"))
    }

    pub fn load() -> Self {
        let Ok(path) = Self::path() else {
            return Self::default();
        };
        Self::load_from(&path)
    }

    /// Load state from `path`, falling back to its `.bak` sibling.
    ///
    /// The atomic writer keeps the previous version at `.bak`. If the primary
    /// file is missing or unreadable (deleted, interrupted swap), fall back to
    /// it instead of silently resetting state like `launch_count`, which
    /// downstream heuristics (e.g. first-run onboarding) rely on.
    fn load_from(path: &std::path::Path) -> Self {
        if let Ok(state) = storage::read_json(path) {
            return state;
        }
        let bak = path.with_extension("bak");
        storage::read_json(&bak).unwrap_or_default()
    }

    pub fn save(&self) -> Result<()> {
        let path = Self::path()?;
        // Best-effort UI state (launch counter + one-time hint/nudge flags).
        // This is written on every interactive launch and is not durability
        // critical: losing the most recent update on a power cut just re-shows a
        // hint or under-counts a launch. Use the non-fsync fast write so we do
        // not pay macOS's `F_FULLFSYNC` (full disk-platter flush, ~8ms here)
        // twice on the startup critical path. The atomic rename still protects
        // against torn/partial writes, and load() falls back to `.bak`.
        storage::write_json_fast(&path, self)
    }

    fn save_best_effort(&self) {
        let _ = self.save();
    }

    /// Whether we are still allowed to show a terminal/setup nudge. Once we have
    /// shown the prompt `MAX_TERMINAL_NUDGES` times we stop asking entirely.
    #[cfg(any(test, windows, target_os = "macos"))]
    fn nudge_budget_remaining(&self) -> bool {
        self.terminal_nudge_count < MAX_TERMINAL_NUDGES
    }

    /// Record that a nudge prompt was shown to the user and persist the count.
    /// Only invoked on Windows/macOS nudge paths; under `cfg(test)` on other
    /// platforms it compiles but has no caller.
    #[cfg(any(test, windows, target_os = "macos"))]
    #[cfg_attr(
        not(any(windows, target_os = "macos")),
        allow(dead_code, reason = "only called on Windows/macOS nudge paths")
    )]
    fn record_nudge_shown(&mut self) {
        self.terminal_nudge_count = self.terminal_nudge_count.saturating_add(1);
        self.save_best_effort();
    }
}

#[cfg(any(test, target_os = "macos", target_os = "linux", windows))]
fn mac_hotkey_support_dir() -> Result<PathBuf> {
    Ok(storage::jcode_dir()?.join("hotkey"))
}

/// File holding the last project directory jcode was launched from. The `Cmd+'`
/// global hotkey reads this at fire time to reopen jcode there.
#[cfg(any(test, target_os = "macos", target_os = "linux", windows))]
fn mac_hotkey_last_dir_file() -> Result<PathBuf> {
    Ok(mac_hotkey_support_dir()?.join("last_dir"))
}

/// File holding the last jcode *repository* directory the user worked in. The
/// `Cmd+Shift+'` global hotkey reads this to open a self-dev session there.
#[cfg(any(test, target_os = "macos", target_os = "linux", windows))]
fn mac_hotkey_last_repo_file() -> Result<PathBuf> {
    Ok(mac_hotkey_support_dir()?.join("last_repo"))
}

#[cfg(any(test, target_os = "macos", target_os = "linux", windows))]
fn launch_paths() -> (String, String, String) {
    let exe = std::env::current_exe().unwrap_or_else(|_| PathBuf::from("jcode"));
    let display = |path: Result<PathBuf>| path.unwrap_or_default().to_string_lossy().into_owned();
    (
        exe.to_string_lossy().into_owned(),
        display(mac_hotkey_last_dir_file()),
        display(mac_hotkey_last_repo_file()),
    )
}

/// Load the `[launch_hotkeys]` table from `~/.jcode/config.toml`.
///
/// Returns the default (empty -> built-in 3 hotkeys) when the file is missing or
/// the section is absent. Best-effort: a malformed config falls back to default
/// rather than blocking hotkey install.
fn load_launch_hotkeys_config() -> jcode_config_types::LaunchHotkeysConfig {
    #[derive(serde::Deserialize, Default)]
    struct Wrapper {
        #[serde(default)]
        launch_hotkeys: jcode_config_types::LaunchHotkeysConfig,
    }
    let Ok(dir) = storage::jcode_dir() else {
        return Default::default();
    };
    let path = dir.join("config.toml");
    // Startup calls this several times (hotkey notice, resolve, install
    // checks), each a full TOML parse of config.toml. Memoize on the file's
    // path, mtime and length so edits are still picked up immediately.
    type Key = (PathBuf, Option<std::time::SystemTime>, Option<u64>);
    static MEMO: std::sync::Mutex<Option<(Key, jcode_config_types::LaunchHotkeysConfig)>> =
        std::sync::Mutex::new(None);
    let metadata = std::fs::metadata(&path).ok();
    let key: Key = (
        path.clone(),
        metadata.as_ref().and_then(|meta| meta.modified().ok()),
        metadata.as_ref().map(std::fs::Metadata::len),
    );
    if !cfg!(test)
        && let Ok(guard) = MEMO.lock()
        && let Some((cached_key, config)) = guard.as_ref()
        && *cached_key == key
    {
        return config.clone();
    }
    let Ok(text) = std::fs::read_to_string(&path) else {
        return Default::default();
    };
    let config = toml::from_str::<Wrapper>(&text)
        .map(|w| w.launch_hotkeys)
        .unwrap_or_default();
    if let Ok(mut guard) = MEMO.lock() {
        *guard = Some((key, config.clone()));
    }
    config
}

/// Record the directories the global launch hotkeys should reopen.
///
/// Called once per interactive launch with the process's working directory.
/// `$HOME` launches are ignored for the "last project" file so the `Cmd+'`
/// hotkey keeps pointing at a real project rather than home (which already has
/// its own `Cmd+;` hotkey). When `dir` is inside a jcode repo, the repo root is
/// recorded for the self-dev hotkey.
///
/// Best-effort and side-effect-only: failures are logged, never propagated, so
/// this can be dropped onto the startup path without risk.
pub fn record_launch_dirs(dir: &std::path::Path, repo_dir: Option<&std::path::Path>) {
    #[cfg(any(target_os = "macos", target_os = "linux", windows))]
    {
        if let Err(err) = record_launch_dirs_inner(dir, repo_dir) {
            jcode_logging::warn(&format!("failed to record launch dirs for hotkeys: {err}"));
        }
    }
    #[cfg(not(any(target_os = "macos", target_os = "linux", windows)))]
    {
        let _ = (dir, repo_dir);
    }
}

#[cfg(any(target_os = "macos", target_os = "linux", windows))]
fn record_launch_dirs_inner(
    dir: &std::path::Path,
    repo_dir: Option<&std::path::Path>,
) -> Result<()> {
    let support_dir = mac_hotkey_support_dir()?;
    std::fs::create_dir_all(&support_dir)?;

    if should_record_last_dir(dir, jcode_env::home_dir().as_deref()) {
        std::fs::write(mac_hotkey_last_dir_file()?, format!("{}\n", dir.display()))?;
    }

    if let Some(repo) = repo_dir {
        std::fs::write(
            mac_hotkey_last_repo_file()?,
            format!("{}\n", repo.display()),
        )?;
    }

    Ok(())
}

/// Whether `dir` should be recorded as the "last project" directory for the
/// `Cmd+'` hotkey. Home is skipped because it already has its own `Cmd+;`
/// hotkey, so recording it would make `Cmd+'` redundant with `Cmd+;`.
#[cfg(any(test, target_os = "macos", target_os = "linux", windows))]
fn should_record_last_dir(dir: &std::path::Path, home: Option<&std::path::Path>) -> bool {
    home != Some(dir)
}

/// Record one successful global launch-hotkey use. Launchers pass the canonical
/// chord through the hidden `--spawn-hotkey` argument; canonicalizing again here
/// keeps persisted learning state stable even if an older launcher passes a
/// differently ordered spelling.
pub fn record_launch_hotkey_use(chord: &str) {
    let Some(chord) = keymap::KeyChord::parse(chord).map(|chord| chord.canonical()) else {
        jcode_logging::warn(&format!(
            "ignored invalid launch hotkey usage chord: {chord}"
        ));
        return;
    };
    let mut state = SetupHintsState::load();
    let uses = state.launch_hotkey_usage.entry(chord.clone()).or_insert(0);
    *uses = uses.saturating_add(1);
    if let Err(err) = state.save() {
        jcode_logging::warn(&format!(
            "failed to record launch hotkey usage for {chord}: {err}"
        ));
    }
}

#[cfg(test)]
#[path = "setup_hints_tests.rs"]
mod setup_hints_tests;
