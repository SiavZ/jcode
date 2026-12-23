// Purpose: Send transcripts, run dictation, start the companion and rename sessions.
// Invariants: A rename saves the session before it reports success.
// Outbound module/file tree:
// src/cli/commands/live_session.rs
// ├── crates/jcode-app-core/src/server.rs
// ├── crates/jcode-base/src/companion_client.rs
// ├── crates/jcode-base/src/protocol.rs
// ├── crates/jcode-base/src/session.rs
// ├── crates/jcode-companion/src/lib.rs
// ├── crates/jcode-tui/src/tui/session_picker.rs
// ├── crates/jcode-voice/src/lib.rs
// ├── external: anyhow [runtime]
// ├── external: serde [runtime]
// ├── external: serde_json [runtime]
// ├── external: std [runtime]
// └── src/cli/commands.rs
use anyhow::Result;
use serde::Serialize;
use std::io::Read;

use super::unwrap_turn_event;
use crate::session;

pub async fn run_transcript_command(
    text: Option<String>,
    mode: crate::protocol::TranscriptMode,
    session: Option<String>,
) -> Result<()> {
    let text = if let Some(text) = text {
        text
    } else {
        let mut stdin = String::new();
        std::io::stdin().read_to_string(&mut stdin)?;
        let trimmed = stdin.trim_end_matches(['\r', '\n']);
        if trimmed.is_empty() {
            anyhow::bail!("Provide transcript text as an argument or pipe it via stdin")
        }
        trimmed.to_string()
    };

    // Focused-window lookup needs the user's compositor, so it happens here in
    // the client rather than in the (possibly remote) server.
    let session = session.or_else(|| {
        jcode_voice::dictation::focused_jcode_session()
            .ok()
            .flatten()
    });
    let path = jcode_voice::dictation::debug_socket_path(session.as_deref());
    let mut client = crate::server::Client::connect_debug_with_path(path).await?;
    let request_id = client.send_transcript(&text, mode, session).await?;

    loop {
        match unwrap_turn_event(client.read_event().await?) {
            crate::protocol::ServerEvent::Ack { id } if id == request_id => {}
            crate::protocol::ServerEvent::Done { id } if id == request_id => return Ok(()),
            crate::protocol::ServerEvent::Error { id, message, .. } if id == request_id => {
                anyhow::bail!(message)
            }
            _ => {}
        }
    }
}

/// `jcode companion --no-*` flags. Each turns a feature off on top of the
/// `[companion]` config. A flag can never turn on something config disables.
#[derive(Debug, Default, Clone, Copy)]
pub struct CompanionFlags {
    pub no_voice: bool,
    pub no_voice_waveform: bool,
    pub no_voice_notifications: bool,
    pub no_jarvis_fn_key: bool,
    pub no_jarvis_fn_launch: bool,
    pub no_open: bool,
    pub no_spawn_terminal: bool,
    pub no_lid: bool,
    pub no_browser_updates: bool,
}

impl CompanionFlags {
    pub fn apply(self, options: &mut jcode_companion::CompanionOptions) {
        options.voice &= !self.no_voice;
        options.voice_waveform &= !self.no_voice_waveform;
        options.voice_notifications &= !self.no_voice_notifications;
        options.jarvis_fn_key &= !self.no_jarvis_fn_key;
        options.jarvis_fn_launch &= !self.no_jarvis_fn_launch;
        options.open &= !self.no_open;
        options.spawn_terminal &= !self.no_spawn_terminal;
        options.lid &= !self.no_lid;
        options.browser_updates &= !self.no_browser_updates;
    }
}

pub async fn run_companion_command(status: bool, flags: CompanionFlags) -> Result<()> {
    use crate::companion_client::{CompanionRequest, request_async};
    if status {
        match request_async(CompanionRequest::Status, std::time::Duration::from_secs(2)).await {
            Ok(response) => {
                println!(
                    "{} at {} (capabilities: {})",
                    response.message,
                    crate::companion_client::socket_path().display(),
                    response.capabilities.join(", ")
                );
                return Ok(());
            }
            Err(error) => anyhow::bail!("{error}"),
        }
    }
    let mut options = jcode_companion::CompanionOptions::from_config();
    flags.apply(&mut options);
    jcode_companion::run(options).await
}

pub async fn run_dictate_command(type_output: bool) -> Result<()> {
    let run = jcode_voice::dictation::run_configured().await?;

    if type_output {
        jcode_voice::dictation::type_text(&run.text)
    } else {
        run_transcript_command(Some(run.text), run.mode, None).await
    }
}

#[derive(Serialize)]
struct SessionRenameOutput {
    session_id: String,
    display_name: String,
    title: Option<String>,
    cleared: bool,
}

pub fn run_session_rename_command(
    session_ref: &str,
    name: Option<&str>,
    clear: bool,
    json: bool,
) -> Result<()> {
    let resolved_id = session::find_session_by_name_or_id(session_ref)?;
    let mut session = session::Session::load(&resolved_id)?;

    let title = if clear {
        None
    } else {
        let Some(name) = name.map(str::trim).filter(|name| !name.is_empty()) else {
            anyhow::bail!("Provide a session name or use --clear");
        };
        Some(name.to_string())
    };

    let outcome = session.rename_title_persisted(title, None)?;
    if let Some(warning) = outcome.maintenance_warning() {
        eprintln!("Session title saved with a maintenance warning: {warning}");
    }
    crate::tui::session_picker::invalidate_session_list_cache();

    let output = SessionRenameOutput {
        session_id: session.id.clone(),
        display_name: session.display_name().to_string(),
        title: session.display_title().map(ToOwned::to_owned),
        cleared: clear,
    };

    if json {
        println!("{}", serde_json::to_string_pretty(&output)?);
    } else if clear {
        println!(
            "Cleared custom name for session {} ({}).",
            output.display_name, output.session_id
        );
    } else if let Some(title) = output.title.as_deref() {
        println!(
            "Renamed session {} ({}) to \"{}\".",
            output.display_name, output.session_id, title
        );
    }

    Ok(())
}
