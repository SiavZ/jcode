// Purpose: Run a line-based client against the server without the TUI.
// Invariants: Server text is made terminal-safe before it is printed.
// Outbound module/file tree:
// src/cli/tui_launch/plain_client.rs
// ├── crates/jcode-base/src/id.rs
// ├── crates/jcode-base/src/output_style.rs
// ├── crates/jcode-base/src/protocol.rs
// ├── crates/jcode-tui/src/tui/backend.rs
// ├── external: anyhow [runtime]
// ├── external: std [runtime]
// └── src/cli/commands.rs
use anyhow::Result;
use std::io::{self, Write};

pub async fn run_client(resume_session: Option<&str>) -> Result<()> {
    let client_instance_id = crate::id::new_id("client");
    let mut client = crate::tui::backend::RemoteConnection::connect_with_startup_profile(
        resume_session,
        Some(&client_instance_id),
        false,
        None,
        false,
        None,
        None,
        crate::tui::backend::take_startup_accounts(),
    )
    .await?;

    println!("Connected to J-Code server");
    println!("Type your message, or 'quit' to exit.\n");

    loop {
        print!("> ");
        io::stdout().flush()?;

        let mut input = String::new();
        io::stdin().read_line(&mut input)?;

        let input = input.trim();
        if input.is_empty() {
            continue;
        }

        if input == "quit" || input == "exit" {
            break;
        }

        match client.send_message(input.to_owned()).await {
            Ok(msg_id) => loop {
                match client.next_event().await {
                    crate::tui::backend::RemoteRead::Event(event) => {
                        if emit_terminal_client_event(&mut io::stdout(), event, msg_id)? {
                            break;
                        }
                    }
                    crate::tui::backend::RemoteRead::Disconnected(e) => {
                        eprintln!("Event error: {e:?}");
                        break;
                    }
                }
            },
            Err(e) => {
                eprintln!("Error: {}", e);
            }
        }

        println!();
    }

    Ok(())
}

fn emit_terminal_client_event(
    output: &mut impl Write,
    event: crate::protocol::ServerEvent,
    message_id: u64,
) -> Result<bool> {
    use crate::protocol::ServerEvent;
    match crate::cli::commands::unwrap_turn_event(event) {
        ServerEvent::TextDelta { text } => {
            write!(output, "{}", crate::output_style::terminal_text(&text))?;
            output.flush()?;
        }
        ServerEvent::Done { id } if id == message_id => return Ok(true),
        ServerEvent::Error { message, .. } => {
            eprintln!("Error: {}", message);
            return Ok(true);
        }
        _ => {}
    }
    Ok(false)
}

#[cfg(test)]
mod turn_envelope_tests {
    use super::*;
    use crate::protocol::{ServerEvent, TurnIdentity};

    fn envelope(event: ServerEvent) -> ServerEvent {
        ServerEvent::TurnEvent {
            identity: TurnIdentity {
                runtime_generation: "runtime-test".into(),
                turn_id: 7,
            },
            event: Box::new(event),
            usage_recovery: None,
        }
    }

    #[test]
    fn terminal_client_prints_wrapped_text_and_honors_wrapped_done() {
        let mut output = Vec::new();
        assert!(
            !emit_terminal_client_event(
                &mut output,
                envelope(ServerEvent::TextDelta {
                    text: "hello".into()
                }),
                42
            )
            .unwrap()
        );
        assert_eq!(output, b"hello");
        assert!(
            !emit_terminal_client_event(&mut output, envelope(ServerEvent::Done { id: 41 }), 42)
                .unwrap()
        );
        assert!(
            emit_terminal_client_event(
                &mut output,
                envelope(envelope(ServerEvent::Done { id: 42 })),
                42
            )
            .unwrap()
        );
    }
}
