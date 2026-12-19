// Purpose: Route Linux hotkey edges to the focused CLI or an always-on Jarvis session.
// Invariants: Start only with configured devices and feedback, match releases to their initiating key and throttle repeated Jarvis launches.
// Outbound module/file tree:
// crates/jcode-companion/src/voice.rs
// ├── crates/jcode-base/src/config.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/protocol.rs
// ├── crates/jcode-companion/src/jarvis_launch.rs
// ├── crates/jcode-companion/src/jarvis_target.rs
// ├── crates/jcode-companion/src/voice/capture.rs
// ├── crates/jcode-env/src/lib.rs
// ├── crates/jcode-voice/src/dictation.rs
// ├── crates/jcode-voice/src/global/hotkey.rs
// ├── crates/jcode-voice/src/lib.rs
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-companion/src/voice.rs
// ├── crates/jcode-companion/src/lib.rs
// └── crates/jcode-companion/src/server.rs
//! Global push-to-talk without Jcode Desktop (Linux).
//!
//! Holding the Copilot key while a Jcode CLI terminal is focused records the
//! microphone, transcribes through Nari, and sends the text to that session,
//! exactly like Desktop's CLI capture. Opt-in: needs `[dictation]
//! global_devices` (or the keyboards picked in Desktop, `[desktop.voice]
//! global_devices`) and a Nari key.
//!
//! When Jcode Desktop is running it shares the same routing registry
//! (`$XDG_RUNTIME_DIR/jcode-global-voice-v1`), and the most recently focused
//! eligible registrant wins a press. The companion registers as eligible only
//! while a Jcode CLI window is focused, so Desktop keeps its own windows.
//!
//! Never records without a visible indicator: a desktop notification is shown
//! first, and recording is refused if it cannot be shown.
//!
//! With `[companion] jarvis_fn_key`, a bare hold of the laptop Fn key records
//! for the running always-on Jarvis session instead, from any window and
//! without changing focus. Its waveform appears in that Jarvis client, which
//! also feeds the levels to the Waybar Jarvis indicator. With
//! `jarvis_fn_launch` (default on), an Fn hold while none runs opens one in a
//! new terminal, records meanwhile behind a notification, and sends the words
//! once the new Jarvis has registered its session.

use jcode_base::protocol::VoiceActivity;
use jcode_voice::global::hotkey::{Edge, Listener};
use std::sync::atomic::Ordering;
mod capture;
pub use capture::VoiceIndicators;
use capture::{Capture, Indicator, JARVIS_STARTUP, Source, finish, start};
use std::time::{Duration, Instant};

const IDLE_POLL: Duration = Duration::from_millis(40);
const HELD_POLL: Duration = Duration::from_millis(15);
/// Compositor focus lookups are subprocesses, so refresh them less often.
const FOCUS_REFRESH: Duration = Duration::from_millis(400);

/// Config name to evdev code. Unknown names fall back to Fn.
pub fn jarvis_key_code(name: &str) -> usize {
    use jcode_voice::global::hotkey::{KEY_FN, KEY_RIGHTSHIFT};
    match name
        .trim()
        .to_ascii_lowercase()
        .replace(['_', '-', ' '], "")
        .as_str()
    {
        "rightshift" | "rshift" => KEY_RIGHTSHIFT,
        _ => KEY_FN,
    }
}

pub fn spawn(indicators: VoiceIndicators) {
    let devices = jcode_base::config::config().global_voice_devices();
    if devices.is_empty() {
        return;
    }
    if jcode_env::var("JCODE_COMPANION_VOICE").as_deref() == Ok("0") {
        return;
    }
    if !indicators.notifications && !indicators.waveform {
        eprintln!(
            "jcode companion: global voice off, it needs a visible indicator \
             ([companion] voice_notifications or voice_waveform)"
        );
        return;
    }
    let mut listener = match Listener::new(&devices) {
        Ok(listener) => listener,
        Err(error) => {
            jcode_base::logging::warn(&format!("companion voice unavailable: {error}"));
            eprintln!("jcode companion: global voice unavailable: {error}");
            return;
        }
    };
    listener.set_fn_trigger_key(indicators.jarvis_fn_key, indicators.jarvis_key);
    eprintln!(
        "jcode companion: global voice on {} device(s){}",
        devices.len(),
        if indicators.jarvis_fn_key {
            if indicators.jarvis_key == jcode_voice::global::hotkey::KEY_RIGHTSHIFT {
                ", Right Shift talks to Jarvis"
            } else {
                ", Fn talks to Jarvis"
            }
        } else {
            ""
        }
    );
    if let Err(error) = std::thread::Builder::new()
        .name("jcode-companion-voice".into())
        .spawn(move || run(listener, indicators))
    {
        eprintln!("jcode companion: cannot start global voice worker: {error}");
    }
}

type FocusToken = (Option<u64>, Option<(u64, u32)>);

fn run(mut listener: Listener, indicators: VoiceIndicators) {
    let mut focused: Option<String> = None;
    let mut last_focus_token: Option<FocusToken> = None;
    let mut next_focus = Instant::now();
    let mut capture: Option<Capture> = None;
    // When this companion last opened a Jarvis that may still be starting.
    let mut launched: Option<Instant> = None;
    loop {
        if capture.is_none() && Instant::now() >= next_focus {
            next_focus = Instant::now() + FOCUS_REFRESH;
            let observed_at = jcode_voice::global::hotkey::monotonic_boottime_ns();
            match jcode_voice::dictation::focused_cli_window() {
                Ok(Some(window)) => {
                    let token = (window.window_id, window.focus_timestamp);
                    let focus_changed = last_focus_token != Some(token);
                    last_focus_token = Some(token);
                    focused = Some(window.session_id);
                    // Eligible and "focused" only while a Jcode CLI is in front, so a
                    // focused Desktop window wins its own presses.
                    listener.set_eligible(true);
                    match observed_at {
                        Ok(ts) => listener.confirm_active_at(ts, focus_changed),
                        Err(_) => listener.set_active(true),
                    }
                }
                Ok(None) => {
                    last_focus_token = None;
                    focused = None;
                    listener.set_eligible(false);
                    listener.set_active(false);
                }
                Err(error) => {
                    jcode_base::logging::warn(&format!(
                        "companion voice: cannot inspect focused CLI session: {error:#}"
                    ));
                    last_focus_token = None;
                    focused = None;
                    listener.set_eligible(false);
                    listener.set_active(false);
                }
            }
        }
        for edge in listener.poll() {
            match edge {
                Edge::Press | Edge::Tap => {
                    if capture.is_none() {
                        // Re-check focused window on press so switching between
                        // two CLI windows within FOCUS_REFRESH still targets the
                        // current window instead of the previous one.
                        if let Ok(Some(window)) = jcode_voice::dictation::focused_cli_window() {
                            last_focus_token = Some((window.window_id, window.focus_timestamp));
                            focused = Some(window.session_id);
                        }
                        if let Some(session) = focused.clone() {
                            capture = start(Source::Copilot, Some(session), indicators);
                        }
                    }
                }
                Edge::FnTap => {
                    if capture.is_none() {
                        fn_tap(indicators);
                    }
                }
                Edge::FnPress => {
                    if capture.is_none() {
                        match crate::jarvis_target::live_jarvis() {
                            Some(target) => {
                                launched = None;
                                capture = start(Source::JarvisFn, Some(target.session), indicators);
                            }
                            None if indicators.jarvis_fn_launch => {
                                if ensure_jarvis_launching(&mut launched) {
                                    capture = start(Source::JarvisFn, None, indicators);
                                }
                            }
                            None => {
                                Indicator::new(indicators.notifications)
                                    .show("No always-on Jarvis is running");
                            }
                        }
                    }
                }
                Edge::Release | Edge::FnRelease => {
                    if capture
                        .as_ref()
                        .is_some_and(|active| active.source == edge_source(edge))
                        && let Some(active) = capture.take()
                    {
                        next_focus = Instant::now();
                        finish(active);
                    }
                }
                Edge::Cancel | Edge::FnCancel => {
                    if capture
                        .as_ref()
                        .is_some_and(|active| active.source == edge_source(edge))
                        && let Some(active) = capture.take()
                    {
                        next_focus = Instant::now();
                        active.cancel.store(true, Ordering::SeqCst);
                        active.indicator.show("Voice cancelled");
                        if let Some(reporter) = &active.activity {
                            reporter.report(VoiceActivity::Idle);
                        }
                    }
                }
                // Shift+Copilot opens a Desktop voice window. Without
                // Desktop there is nothing to open.
                Edge::Spawn => {}
            }
        }
        if let Some(active) = capture.as_mut() {
            active.tick_waveform();
        }
        std::thread::sleep(if capture.is_some() {
            HELD_POLL
        } else {
            IDLE_POLL
        });
    }
}

fn edge_source(edge: Edge) -> Source {
    match edge {
        Edge::FnPress | Edge::FnRelease | Edge::FnCancel | Edge::FnTap => Source::JarvisFn,
        _ => Source::Copilot,
    }
}

/// Fn tap: ask the running Jarvis to act on what it just heard.
fn fn_tap(indicators: VoiceIndicators) {
    let indicator = Indicator::new(indicators.notifications);
    let Some(target) = crate::jarvis_target::live_jarvis() else {
        // Nothing has been listening, so there is nothing to send.
        return;
    };
    match crate::jarvis_target::request_wake(target.pid) {
        Ok(()) => {
            indicator.show("Jarvis: sending what it heard");
        }
        Err(error) => {
            eprintln!("jcode companion: cannot wake Jarvis: {error:#}");
            indicator.show("Couldn't reach Jarvis");
        }
    }
}

/// Open an always-on Jarvis unless one this companion opened is still
/// starting. Returns whether one is on its way.
fn ensure_jarvis_launching(launched: &mut Option<Instant>) -> bool {
    if launched.is_some_and(|at| at.elapsed() < JARVIS_STARTUP) {
        return true;
    }
    let extra = jcode_base::config::config()
        .companion
        .jarvis_fn_launch_args
        .clone();
    match crate::jarvis_launch::launch(&extra) {
        Ok(true) => {
            eprintln!("jcode companion: opened an always-on Jarvis for Fn");
            *launched = Some(Instant::now());
            true
        }
        Ok(false) => {
            Indicator::new(true).show("No terminal found to open Jarvis");
            false
        }
        Err(error) => {
            eprintln!("jcode companion: cannot open Jarvis: {error:#}");
            Indicator::new(true).show("Couldn't open Jarvis");
            false
        }
    }
}

#[cfg(test)]
mod tests {
    use super::capture::failure_label;
    use jcode_voice::VoiceError;

    #[test]
    fn failure_labels_are_short() {
        assert_eq!(
            failure_label(&VoiceError::NariNotConfigured),
            "Voice not configured"
        );
        assert_eq!(
            failure_label(&VoiceError::Timeout),
            "Transcription timed out"
        );
    }
}
