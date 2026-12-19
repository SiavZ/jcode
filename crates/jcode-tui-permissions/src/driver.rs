// Purpose: Expire stale session requests, load pending decisions and drive the interactive review screen.
// Invariants: Require terminal input and output before initialization and process only key presses during review.
// Outbound module/file tree:
// crates/jcode-tui-permissions/src/driver.rs
// ├── crates/jcode-base/src/safety.rs
// ├── crates/jcode-tui-permissions/src/lib.rs
// ├── crates/jcode-tui-permissions/src/render.rs
// ├── crates/jcode-tui-style/src/lib.rs
// ├── external: anyhow [runtime]
// └── external: crossterm [runtime]
// Inbound consuming file tree:
// crates/jcode-tui-permissions/src/driver.rs
// └── crates/jcode-tui-permissions/src/lib.rs
use super::{PermissionsApp, safety};
use anyhow::Result;
use crossterm::event::{self, Event, KeyCode, KeyEventKind, KeyModifiers};
use std::io::IsTerminal;
use std::time::Duration;

impl PermissionsApp {
    pub fn run(mut self) -> Result<()> {
        if !std::io::stdin().is_terminal() || !std::io::stdout().is_terminal() {
            anyhow::bail!("permissions viewer requires an interactive terminal");
        }

        let mut terminal = jcode_tui_style::init_terminal()
            .map_err(|error| anyhow::anyhow!("failed to initialize terminal: {error}"))?;

        let result = loop {
            terminal.draw(|frame| self.render(frame))?;

            if event::poll(Duration::from_millis(100))?
                && let Event::Key(key) = event::read()?
            {
                if key.kind != KeyEventKind::Press {
                    continue;
                }

                if self.done {
                    break Ok(());
                }

                if let Some(ref mut text) = self.deny_input {
                    match key.code {
                        KeyCode::Enter => self.decide_selected(false),
                        KeyCode::Esc => {
                            self.deny_input = None;
                        }
                        KeyCode::Backspace => {
                            text.pop();
                        }
                        KeyCode::Char(c) => {
                            if key.modifiers.contains(KeyModifiers::CONTROL) && c == 'c' {
                                break Ok(());
                            }
                            text.push(c);
                        }
                        _ => {}
                    }
                    continue;
                }

                match key.code {
                    KeyCode::Char('q') | KeyCode::Esc => break Ok(()),
                    KeyCode::Char('c') if key.modifiers.contains(KeyModifiers::CONTROL) => {
                        break Ok(());
                    }
                    KeyCode::Up | KeyCode::Char('k') => self.previous(),
                    KeyCode::Down | KeyCode::Char('j') => self.next(),
                    KeyCode::Char('a') => self.decide_selected(true),
                    KeyCode::Char('d') => {
                        self.deny_input = Some(String::new());
                    }
                    KeyCode::Char('A') => self.decide_all(true),
                    KeyCode::Char('D') => self.decide_all(false),
                    _ => {}
                }
            }
        };

        jcode_tui_style::restore_terminal_quietly();
        result
    }
}

pub fn run_permissions() -> Result<()> {
    let system = safety::SafetySystem::new();
    let expired = system.expire_dead_session_requests("permissions_tui_gc")?;
    let requests = system.pending_requests();

    if requests.is_empty() {
        if !expired.is_empty() {
            println!(
                "Expired {} stale permission request{} (requester session inactive).",
                expired.len(),
                if expired.len() == 1 { "" } else { "s" }
            );
        }
        println!("No pending permission requests.");
        return Ok(());
    }

    if !expired.is_empty() {
        println!(
            "Expired {} stale permission request{} (requester session inactive).",
            expired.len(),
            if expired.len() == 1 { "" } else { "s" }
        );
    }

    println!(
        "{} pending permission request{}.",
        requests.len(),
        if requests.len() == 1 { "" } else { "s" }
    );

    let app = PermissionsApp::new(requests);
    app.run()
}
