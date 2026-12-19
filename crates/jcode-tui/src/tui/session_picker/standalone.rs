// Purpose: Run the terminal picker while receiving asynchronous session list updates and input.
// Invariants: Require a TTY, propagate load failures and attempt terminal mode restoration when leaving the event loop.
// Outbound module/file tree:
// crates/jcode-tui/src/tui/session_picker/standalone.rs
// ├── crates/jcode-app-core/src/perf.rs
// ├── crates/jcode-logging/src/sink.rs
// ├── crates/jcode-tui-mermaid/src/kitty_cleanup.rs
// ├── crates/jcode-tui-mermaid/src/mermaid_runtime.rs
// ├── crates/jcode-tui-style/src/lib.rs
// ├── crates/jcode-tui-style/src/theme_mode.rs
// ├── crates/jcode-tui/src/tui/session_picker.rs
// ├── crates/jcode-tui/src/tui/session_picker/frame.rs
// ├── crates/jcode-tui/src/tui/session_picker/keys.rs
// ├── crates/jcode-tui/src/tui/session_picker/loading.rs
// ├── crates/jcode-tui/src/tui/session_picker/navigation.rs
// ├── crates/jcode-tui/src/tui/session_picker/preview_io.rs
// ├── crates/jcode-tui/src/tui/session_picker/progressive_preview.rs
// ├── crates/jcode-tui/src/tui/session_picker/search_input.rs
// ├── crates/jcode-tui/src/tui/session_picker/selection.rs
// ├── crates/jcode-tui/src/tui/session_picker_resume_setup.rs
// ├── crates/jcode-tui/src/tui/terminal_modes.rs
// ├── crates/jcode-tui/src/tui/theme_detect.rs
// ├── crates/jcode-tui/src/tui/ui/output_style.rs
// ├── external: anyhow [runtime]
// └── external: crossterm [runtime]
use super::*;

impl SessionPicker {
    /// Run the interactive picker, returns selected session ID or None if cancelled
    pub fn run(self) -> Result<Option<PickerResult>> {
        self.run_with_session_updates(None)
    }

    fn run_with_session_updates(
        mut self,
        mut updates: Option<std::sync::mpsc::Receiver<SessionListUpdate>>,
    ) -> Result<Option<PickerResult>> {
        if !std::io::stdin().is_terminal() || !std::io::stdout().is_terminal() {
            anyhow::bail!(
                "session picker requires an interactive terminal (stdin/stdout must be a TTY)"
            );
        }
        // Detect light/dark terminal background before raw mode (OSC 11 query).
        crate::tui::theme_detect::init_theme_mode();
        let mut terminal = jcode_tui_style::init_terminal().map_err(|error| {
            anyhow::anyhow!("failed to initialize session picker terminal: {error}")
        })?;
        // Initialize mermaid image picker (fast default, optional probe via env)
        crate::tui::mermaid::init_picker();
        let perf_policy = crate::perf::tui_policy();
        let keyboard_enhanced = if perf_policy.enable_keyboard_enhancement {
            crate::tui::enable_keyboard_enhancement()
        } else {
            false
        };
        let mouse_capture = perf_policy.enable_mouse_capture;
        crossterm::execute!(std::io::stdout(), crossterm::event::EnableBracketedPaste)?;
        if mouse_capture {
            crossterm::execute!(std::io::stdout(), crossterm::event::EnableMouseCapture)?;
        }

        let mut no_sessions_found = false;
        let result = 'picker: loop {
            // Keep live working/ready badges current while the picker idles.
            self.maybe_refresh_live_presence();
            terminal.draw(|frame| {
                self.render(frame);
                // Standalone picker loop bypasses `ui::draw`; adapt for light
                // terminal themes here (no-op on dark).
                jcode_tui_style::adapt_buffer_for_display(frame.buffer_mut());
                crate::tui::ui::adapt_buffer_for_emoji_preference(frame.buffer_mut());
            })?;
            // Always paint before polling, including on a cold cache. Neither
            // disk-cache parsing nor the full transcript scan may hold up the
            // first frame or prevent Escape from cancelling the picker.
            let mut input_poll_timeout = self.preview_poll_interval();
            if let Some(receiver) = updates.as_ref() {
                match receiver.try_recv() {
                    Ok(update) => match self.apply_session_list_update(update) {
                        Ok(finished) => {
                            if finished {
                                updates = None;
                                if self.all_sessions.is_empty()
                                    && self.all_server_groups.iter().all(|g| g.sessions.is_empty())
                                    && self.all_orphan_sessions.is_empty()
                                {
                                    no_sessions_found = true;
                                    break 'picker Ok(None);
                                }
                            }
                            // Give queued keys a turn between cached and fresh
                            // updates, then repaint immediately without idling.
                            input_poll_timeout = Duration::ZERO;
                        }
                        Err(err) => break 'picker Err(err),
                    },
                    Err(std::sync::mpsc::TryRecvError::Empty) => {}
                    Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                        break 'picker Err(anyhow::anyhow!(
                            "session list loader stopped unexpectedly"
                        ));
                    }
                }
            }
            if let Some(OverlayAction::Selected(result)) = self.poll_search_submission() {
                break Ok(Some(result));
            }
            if event::poll(input_poll_timeout)? {
                match event::read()? {
                    Event::Key(key) => match self.handle_key_event(key)? {
                        OverlayAction::Continue => {}
                        OverlayAction::Close => break Ok(None),
                        OverlayAction::Selected(result) => break Ok(Some(result)),
                    },
                    Event::Mouse(mouse) => match mouse.kind {
                        MouseEventKind::ScrollUp | MouseEventKind::ScrollDown => {
                            self.handle_overlay_mouse(mouse);
                        }
                        _ => {}
                    },
                    _ => {}
                }
            }
        };

        if let Err(error) =
            crossterm::execute!(std::io::stdout(), crossterm::event::DisableBracketedPaste)
        {
            crate::logging::debug(&format!(
                "Picker terminal cleanup (DisableBracketedPaste) failed: {error}"
            ));
        }
        if mouse_capture
            && let Err(error) =
                crossterm::execute!(std::io::stdout(), crossterm::event::DisableMouseCapture)
        {
            crate::logging::debug(&format!(
                "Picker terminal cleanup (DisableMouseCapture) failed: {error}"
            ));
        }
        if keyboard_enhanced {
            crate::tui::disable_keyboard_enhancement();
        }
        jcode_tui_style::restore_terminal_quietly();
        crate::tui::mermaid::clear_image_state();

        if no_sessions_found {
            eprintln!("No sessions found.");
        }

        result
    }
}

/// Run the interactive session picker
/// Returns the selected session ID, or None if the user cancelled
pub fn pick_session() -> Result<Option<PickerResult>> {
    // Check if we have a TTY
    if !std::io::IsTerminal::is_terminal(&std::io::stdin()) {
        anyhow::bail!(
            "Session picker requires an interactive terminal. Use --resume <session_id> directly."
        );
    }

    let (sender, receiver) = std::sync::mpsc::channel();
    std::thread::Builder::new()
        .name("jcode-session-list-loader".to_string())
        .spawn(move || {
            send_session_list_updates(sender);
        })?;

    let picker = standalone_resume_picker(
        preview_result(std::env::current_dir(), "current directory")
            .map(|dir| dir.to_string_lossy().into_owned()),
    );
    picker.run_with_session_updates(Some(receiver))
}
