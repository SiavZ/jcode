// Purpose: Set up the terminal for the TUI and restore it on every exit path.
// Invariants: A guard that is dropped without a normal finish restores the terminal.
// Outbound module/file tree:
// src/cli/terminal.rs
// ├── crates/jcode-app-core/src/perf.rs
// ├── crates/jcode-base/src/env.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-env/src/lib.rs
// ├── crates/jcode-tui-style/src/lib.rs
// ├── crates/jcode-tui/src/tui/markdown.rs
// ├── crates/jcode-tui/src/tui/mermaid.rs
// ├── crates/jcode-tui/src/tui/mod.rs
// ├── crates/jcode-tui/src/tui/theme_detect.rs
// ├── external: anyhow [runtime]
// ├── external: crossterm [runtime]
// ├── external: ratatui [runtime]
// ├── external: std [runtime]
// ├── src/cli/hot_exec.rs
// ├── src/cli/terminal/exec_handoff.rs
// ├── src/cli/terminal/session_crash.rs
// ├── src/cli/terminal/signals.rs
// └── src/cli/terminal/windows_mouse.rs
use anyhow::Result;
use std::io::{self, IsTerminal};

use crate::tui;

mod exec_handoff;
mod session_crash;
mod signals;
mod windows_mouse;

use exec_handoff::{InheritedTerminalModes, has_terminal_exec_handoff};
pub use session_crash::{
    get_current_session, install_panic_hook, mark_current_session_crashed, panic_payload_to_string,
    print_session_resume_hint, set_current_session, show_crash_resume_hint,
};
pub use signals::{signal_name, spawn_session_signal_watchers};
use windows_mouse::sync_windows_vt_mouse_capture;

const INHERITED_MODES_ENV: &str = "JCODE_TUI_INHERITED_MODES";
const INHERITED_THEME_ENV: &str = "JCODE_TUI_INHERITED_THEME";

pub struct TuiRuntimeState {
    mouse_capture: bool,
    keyboard_enhanced: bool,
    focus_change: bool,
}

/// RAII guard that guarantees the terminal is restored to a sane state when the
/// TUI runtime ends, even if the run loop returns an error or unwinds via panic.
///
/// Without this guard, an error propagated by `?` (e.g. an I/O error from a
/// `terminal.draw` call, or any other fallible step in the event loop) would
/// skip the explicit `cleanup_tui_runtime` call and leave the terminal in raw
/// mode / alternate screen. That manifests as a corrupted terminal after exit:
/// typed input is invisible because echo and cooked mode were never restored
/// (see issue #214).
///
/// The normal teardown path should call [`TuiRuntimeGuard::finish`] (or
/// [`TuiRuntimeGuard::finish_for_run_result`]) which performs the restore and
/// disarms the guard. If neither is called (error/panic path), `Drop` performs
/// a best-effort full restore.
pub struct TuiRuntimeGuard {
    state: TuiRuntimeState,
    armed: bool,
}

#[cfg(test)]
thread_local! {
    /// Counts how many times the guard's `Drop` performed an emergency restore.
    /// Used by tests to verify the error/panic safety net fires exactly once.
    static GUARD_DROP_RESTORES: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
}

impl TuiRuntimeGuard {
    fn new(state: TuiRuntimeState) -> Self {
        Self { state, armed: true }
    }

    /// Normal teardown for the simple case: restore the terminal and disarm.
    pub fn finish(mut self, restore_terminal: bool) {
        cleanup_tui_runtime(&self.state, restore_terminal);
        self.armed = false;
    }

    /// Normal teardown for the interactive client: restore unless we are about
    /// to exec a follow-up process (reload/rebuild/update), in which case the
    /// next process inherits the terminal modes.
    pub fn finish_for_run_result(mut self, run_result: &crate::tui::RunResult, extra_exec: bool) {
        if run_result_will_exec(run_result, extra_exec) {
            export_tui_exec_handoff(&self.state);
        }
        cleanup_tui_runtime_for_run_result(&self.state, run_result, extra_exec);
        self.armed = false;
    }
}

impl Drop for TuiRuntimeGuard {
    fn drop(&mut self) {
        if self.armed {
            // Reached only on an error/panic path that skipped explicit
            // teardown. Always perform a full restore so the user's terminal is
            // not left corrupted.
            cleanup_tui_runtime(&self.state, true);
            self.armed = false;
            #[cfg(test)]
            GUARD_DROP_RESTORES.with(|c| c.set(c.get() + 1));
        }
    }
}

fn init_tui_terminal(inherited_terminal: bool) -> Result<ratatui::DefaultTerminal> {
    if !io::stdin().is_terminal() || !io::stdout().is_terminal() {
        anyhow::bail!("jcode TUI requires an interactive terminal (stdin/stdout must be a TTY)");
    }
    if inherited_terminal {
        init_tui_terminal_resume()
    } else {
        jcode_tui_style::init_terminal()
            .map_err(|error| anyhow::anyhow!("failed to initialize terminal: {error}"))
    }
}

pub fn init_tui_runtime() -> Result<(ratatui::DefaultTerminal, TuiRuntimeGuard)> {
    let is_resuming = jcode_env::var_os("JCODE_RESUMING").is_some();
    let inherited_theme = jcode_env::var(INHERITED_THEME_ENV).ok();
    let inherited_modes_raw = jcode_env::var(INHERITED_MODES_ENV).ok();
    let inherited_modes = inherited_modes_raw
        .as_deref()
        .and_then(InheritedTerminalModes::decode);
    // JCODE_RESUMING describes the session lifecycle, but only a valid modes
    // handoff proves the previous process deliberately left the terminal live
    // across exec. A restart used to restore the terminal before exec while the
    // new process still took the resume path, leaving it on the primary screen
    // without mouse capture.
    let inherited_terminal = has_terminal_exec_handoff(is_resuming, inherited_modes);
    let terminal = init_tui_terminal(inherited_terminal)?;
    crate::tui::mermaid::install_jcode_mermaid_hooks();
    crate::tui::markdown::install_jcode_markdown_hooks();
    crate::tui::mermaid::init_picker();

    let perf_policy = crate::perf::tui_policy();
    // These private handoff values apply only to this exec boundary. Avoid
    // leaking them into tools or unrelated child jcode processes.
    crate::env::remove_var(INHERITED_MODES_ENV);
    crate::env::remove_var(INHERITED_THEME_ENV);

    let fallback_modes = InheritedTerminalModes {
        mouse_capture: perf_policy.enable_mouse_capture,
        keyboard_enhanced: perf_policy.enable_keyboard_enhancement,
        focus_change: perf_policy.enable_focus_change,
    };
    let modes = if inherited_terminal {
        crate::tui::theme_detect::init_theme_mode_for_resume(inherited_theme.as_deref());
        // The previous process intentionally preserved these modes across exec.
        // Reassert idempotent modes because terminals, multiplexers, or an older
        // process may have cleared them during the handoff. Do not push Kitty's
        // stack-based keyboard enhancement flags again: the exec handoff left the
        // previous process's entry on the stack, so record that this process
        // now owns it and a later normal exit must pop it. Without adopting,
        // every cleanup gate would skip the pop and leave the shell in CSI u
        // mode after the restarted process exits.
        let modes = inherited_modes.unwrap_or(fallback_modes);
        if modes.keyboard_enhanced {
            tui::adopt_keyboard_enhancement_ownership();
        }
        crossterm::execute!(std::io::stdout(), crossterm::event::EnableBracketedPaste)?;
        if modes.focus_change {
            crossterm::execute!(std::io::stdout(), crossterm::event::EnableFocusChange)?;
        }
        if modes.mouse_capture {
            crossterm::execute!(std::io::stdout(), crossterm::event::EnableMouseCapture)?;
            if let Err(err) = sync_windows_vt_mouse_capture(true) {
                crate::logging::warn(&format!(
                    "failed to enable Windows VT mouse tracking: {err}"
                ));
            }
        }
        modes
    } else {
        let keyboard_enhanced = if perf_policy.enable_keyboard_enhancement {
            tui::enable_keyboard_enhancement()
        } else {
            false
        };
        let modes = InheritedTerminalModes {
            mouse_capture: perf_policy.enable_mouse_capture,
            keyboard_enhanced,
            focus_change: perf_policy.enable_focus_change,
        };
        crossterm::execute!(std::io::stdout(), crossterm::event::EnableBracketedPaste)?;
        // Now the normal input reader can distinguish a background color
        // reply from a key or paste, even when they arrive in the same read.
        crate::tui::theme_detect::init_interactive_theme_mode();
        if modes.focus_change {
            crossterm::execute!(std::io::stdout(), crossterm::event::EnableFocusChange)?;
        }
        if modes.mouse_capture {
            crossterm::execute!(std::io::stdout(), crossterm::event::EnableMouseCapture)?;
            if let Err(err) = sync_windows_vt_mouse_capture(true) {
                crate::logging::warn(&format!(
                    "failed to enable Windows VT mouse tracking: {err}"
                ));
            }
        }
        modes
    };

    crate::logging::info(&format!(
        "EVENT event=TUI_TERMINAL_MODES phase=initialized pid={} resuming={} handoff={} handoff_raw={} raw_mode={} mouse_capture={} keyboard_enhanced={} focus_change={} idempotent_modes_reasserted={}",
        std::process::id(),
        is_resuming,
        inherited_terminal,
        inherited_modes_raw.as_deref().unwrap_or("none"),
        crossterm::terminal::is_raw_mode_enabled().unwrap_or(false),
        modes.mouse_capture,
        modes.keyboard_enhanced,
        modes.focus_change,
        inherited_terminal,
    ));

    Ok((
        terminal,
        TuiRuntimeGuard::new(TuiRuntimeState {
            mouse_capture: modes.mouse_capture,
            keyboard_enhanced: modes.keyboard_enhanced,
            focus_change: modes.focus_change,
        }),
    ))
}

fn cleanup_tui_runtime(state: &TuiRuntimeState, restore_terminal: bool) {
    crate::logging::info(&format!(
        "EVENT event=TUI_TERMINAL_MODES phase=cleanup pid={} restore_terminal={} raw_mode={} mouse_capture={} keyboard_enhanced={} focus_change={}",
        std::process::id(),
        restore_terminal,
        crossterm::terminal::is_raw_mode_enabled().unwrap_or(false),
        state.mouse_capture,
        state.keyboard_enhanced,
        state.focus_change,
    ));
    crate::tui::mermaid::clear_image_state();
    let image_cleanup = crate::tui::mermaid::take_terminal_image_cleanup_payload();
    if !image_cleanup.is_empty() {
        use std::io::Write as _;
        let mut stdout = std::io::stdout().lock();
        let _ = stdout.write_all(image_cleanup.as_bytes());
        let _ = stdout.flush();
    }

    if restore_terminal {
        let _ = crossterm::execute!(std::io::stdout(), crossterm::event::DisableBracketedPaste);
        if state.focus_change {
            let _ = crossterm::execute!(std::io::stdout(), crossterm::event::DisableFocusChange);
        }
        if state.mouse_capture {
            if let Err(error) = sync_windows_vt_mouse_capture(false) {
                crate::logging::warn(&format!(
                    "failed to disable Windows VT mouse capture: {error}"
                ));
            }
            let _ = crossterm::execute!(std::io::stdout(), crossterm::event::DisableMouseCapture);
        }
        if state.keyboard_enhanced {
            tui::disable_keyboard_enhancement();
        }
        jcode_tui_style::restore_terminal_quietly();
    }
}

fn cleanup_tui_runtime_for_run_result(
    state: &TuiRuntimeState,
    run_result: &crate::tui::RunResult,
    extra_exec: bool,
) {
    cleanup_tui_runtime(state, !run_result_will_exec(run_result, extra_exec));
}

fn run_result_will_exec(run_result: &crate::tui::RunResult, extra_exec: bool) -> bool {
    extra_exec || super::hot_exec::has_requested_action(run_result)
}

fn export_tui_exec_handoff(state: &TuiRuntimeState) {
    let modes = InheritedTerminalModes {
        mouse_capture: state.mouse_capture,
        keyboard_enhanced: state.keyboard_enhanced,
        focus_change: state.focus_change,
    };
    crate::env::set_var(INHERITED_MODES_ENV, modes.encode());
    let theme = crate::tui::theme_detect::current_theme_label();
    crate::env::set_var(INHERITED_THEME_ENV, theme);
    crate::logging::info(&format!(
        "EVENT event=TUI_TERMINAL_MODES phase=exec_handoff pid={} raw_mode={} modes={} theme={}",
        std::process::id(),
        crossterm::terminal::is_raw_mode_enabled().unwrap_or(false),
        modes.encode(),
        theme,
    ));
}

fn init_tui_terminal_resume() -> Result<ratatui::DefaultTerminal> {
    use ratatui::{Terminal, backend::CrosstermBackend};

    crossterm::terminal::enable_raw_mode()
        .map_err(|e| anyhow::anyhow!("failed to enable raw mode on resume: {}", e))?;

    let backend = CrosstermBackend::new(io::stdout());
    let mut terminal = Terminal::new(backend)
        .map_err(|e| anyhow::anyhow!("failed to create terminal on resume: {}", e))?;

    terminal
        .clear()
        .map_err(|e| anyhow::anyhow!("failed to clear terminal on resume: {}", e))?;

    Ok(terminal)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn test_guard() -> TuiRuntimeGuard {
        // All terminal-mode flags disabled so teardown only performs the minimal
        // (and TTY-safe) restore path during tests.
        TuiRuntimeGuard::new(TuiRuntimeState {
            mouse_capture: false,
            keyboard_enhanced: false,
            focus_change: false,
        })
    }

    #[test]
    fn every_exec_action_preserves_terminal_modes() {
        let with = |field: &str| {
            let mut result = crate::tui::RunResult::default();
            match field {
                "reload" => result.reload_session = Some("session_test".into()),
                "rebuild" => result.rebuild_session = Some("session_test".into()),
                "update" => result.update_session = Some("session_test".into()),
                "restart" => result.restart_session = Some("session_test".into()),
                "local" => result.restart_local_session = Some("session_test".into()),
                "hibernate" => result.hibernate_session = Some("session_test".into()),
                _ => unreachable!(),
            }
            result
        };

        for field in [
            "reload",
            "rebuild",
            "update",
            "restart",
            "local",
            "hibernate",
        ] {
            assert!(
                run_result_will_exec(&with(field), false),
                "{field} must preserve terminal modes across exec"
            );
        }
        assert!(run_result_will_exec(
            &crate::tui::RunResult::default(),
            true
        ));
        assert!(!run_result_will_exec(
            &crate::tui::RunResult::default(),
            false
        ));
    }

    #[test]
    fn guard_drop_restores_terminal_when_not_finished() {
        // Simulates the error/panic path where explicit teardown is skipped:
        // the guard must restore the terminal exactly once on drop (issue #214).
        GUARD_DROP_RESTORES.with(|c| c.set(0));
        {
            let _guard = test_guard();
        }
        let restores = GUARD_DROP_RESTORES.with(|c| c.get());
        assert_eq!(
            restores, 1,
            "dropping an un-finished guard must restore the terminal once"
        );
    }

    #[test]
    fn guard_finish_disarms_drop_restore() {
        // The happy path calls finish(); the drop safety net must NOT fire again.
        GUARD_DROP_RESTORES.with(|c| c.set(0));
        let guard = test_guard();
        guard.finish(true);
        let restores = GUARD_DROP_RESTORES.with(|c| c.get());
        assert_eq!(
            restores, 0,
            "finish() should disarm the guard so drop does not double-restore"
        );
    }
}
