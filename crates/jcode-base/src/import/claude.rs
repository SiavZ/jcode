// Purpose: Convert Claude transcripts into stored sessions and coordinate explicit live handoff.
// Invariants: Stage history before requesting a stop. Verify source identity and retain staged data when termination is uncertain.
// Outbound module/file tree:
// crates/jcode-base/src/import/claude.rs
// ├── crates/jcode-base/src/claude_live.rs
// ├── crates/jcode-base/src/id.rs
// ├── crates/jcode-base/src/import/content_conversion.rs
// ├── crates/jcode-base/src/import/discovery.rs
// ├── crates/jcode-base/src/import/history.rs
// ├── crates/jcode-base/src/logging.rs
// ├── crates/jcode-base/src/message.rs
// ├── crates/jcode-base/src/session.rs
// ├── crates/jcode-base/src/session_list_cache.rs
// ├── crates/jcode-import-core/src/lib.rs
// ├── crates/jcode-session-types/src/lib.rs
// ├── external: anyhow [runtime]
// ├── external: chrono [runtime]
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-base/src/import/claude.rs
// ├── crates/jcode-base/src/import.rs
// ├── crates/jcode-base/src/import/claude_tests.rs
// ├── crates/jcode-base/src/import/takeover_tests.rs
// └── crates/jcode-base/src/import_tests.rs
use super::*;

/// Import a Claude Code session by ID
pub fn import_session(session_id: &str) -> Result<Session> {
    let session_file = find_session_file(session_id)?;
    import_session_from_file(&session_file, session_id)
}

/// Import a Claude Code session from a file path
pub fn import_session_from_file(path: &Path, session_id: &str) -> Result<Session> {
    import_session_from_file_with_target(
        path,
        session_id,
        imported_claude_code_session_id(session_id),
        false,
    )
}

fn import_session_from_file_with_target(
    path: &Path,
    session_id: &str,
    jcode_session_id: String,
    require_source_identity: bool,
) -> Result<Session> {
    let entries = load_claude_code_entries(path)?;
    if require_source_identity {
        let mut saw_expected_session = false;
        for entry in &entries {
            let Some(source_session_id) = entry.session_id.as_deref() else {
                continue;
            };
            if source_session_id != session_id {
                anyhow::bail!(
                    "Claude transcript {} belongs to session {}, not live session {}",
                    path.display(),
                    source_session_id,
                    session_id
                );
            }
            saw_expected_session = true;
        }
        if !saw_expected_session {
            anyhow::bail!(
                "Claude transcript {} does not identify live session {}",
                path.display(),
                session_id
            );
        }
    }
    let ordered_entries = ordered_claude_code_message_entries(&entries);

    // Extract metadata from entries
    let first_entry = ordered_entries.first().copied();
    let working_dir = first_entry.and_then(|e| e.cwd.clone());
    // Get model from first assistant message (user messages don't have model)
    let model = ordered_entries
        .iter()
        .find(|e| e.entry_type == "assistant")
        .and_then(|e| e.message.as_ref()?.model.clone());
    let created_at = first_entry
        .and_then(|e| e.timestamp.as_ref())
        .and_then(|t| DateTime::parse_from_rfc3339(t).ok())
        .map(|dt| dt.with_timezone(&Utc))
        .unwrap_or_else(Utc::now);

    // Get title from first real user message (skipping Claude Code's synthetic
    // slash-command / command-output / caveat wrapper messages) or the index.
    let title = ordered_entries
        .iter()
        .find_map(|entry| {
            (entry.entry_type == "user")
                .then_some(entry.message.as_ref())
                .flatten()
                .and_then(|message| claude_text_from_content(&message.content))
                .and_then(|text| claude_title_candidate(&text))
        })
        .or_else(|| {
            // Try to get from index
            list_claude_code_sessions()
                .ok()?
                .into_iter()
                .find(|s| s.session_id == session_id)
                .and_then(|s| s.summary.or(Some(s.first_prompt)))
        });

    // Convert messages from the external transcript.
    let mut imported_messages: Vec<StoredMessage> = Vec::new();
    for entry in ordered_entries {
        if let Some(ref msg) = entry.message {
            let role = match msg.role.as_str() {
                "user" => Role::User,
                "assistant" => Role::Assistant,
                _ => continue,
            };

            let content_blocks = convert_content_blocks(&msg.content);

            // Skip empty messages
            if content_blocks.is_empty() {
                continue;
            }

            // Generate message ID from uuid or create new
            let msg_id = entry
                .uuid
                .clone()
                .unwrap_or_else(|| crate::id::new_id("msg"));

            imported_messages.push(StoredMessage {
                id: msg_id,
                role,
                content: content_blocks.into(),
                display_role: None,
                timestamp: None,
                tool_duration_ms: None,
                token_usage: None,
            });
        }
    }

    let mut session = Session::create_with_id(jcode_session_id, None, title);
    session.provider_session_id = Some(session_id.to_string());
    session.provider_key = Some("claude-code".to_string());
    session.working_dir = working_dir;
    session.model = model;
    session.created_at = created_at;

    for message in imported_messages {
        session.append_stored_message(message);
    }

    finalize_imported_session(session, created_at, None)
}

fn remove_prepared_takeover_session(session_id: &str) {
    let Ok(snapshot) = crate::session::session_path(session_id) else {
        return;
    };
    let journal = crate::session::session_journal_path_from_snapshot(&snapshot);
    let backup = snapshot.with_extension("bak");
    for path in [snapshot, journal, backup] {
        let _ = std::fs::remove_file(path);
    }
    crate::session_list_cache::invalidate();
}

/// Explicitly hand a currently-running Claude Code session over to Jcode.
///
/// This is deliberately separate from normal resume. It first imports the
/// current transcript into a fresh durable Jcode session, then gracefully stops
/// the exact PID guarded by Claude's process-start token. After Claude exits we
/// refresh the prepared snapshot once to capture any final transcript flush.
/// A stop failure rolls back the staged Jcode session and leaves ordinary
/// resume behavior unchanged.
pub fn take_over_live_claude_session(
    target: &jcode_session_types::ResumeTarget,
) -> Result<jcode_session_types::ResumeTarget> {
    take_over_live_claude_session_with_timeout(target, std::time::Duration::from_secs(10))
}

pub(super) fn take_over_live_claude_session_with_timeout(
    target: &jcode_session_types::ResumeTarget,
    stop_timeout: std::time::Duration,
) -> Result<jcode_session_types::ResumeTarget> {
    use jcode_session_types::ResumeTarget;

    let ResumeTarget::ClaudeCodeSession {
        session_id,
        session_path,
    } = target
    else {
        anyhow::bail!("live takeover is only available for Claude Code sessions");
    };

    let live = crate::claude_live::find_live_claude_session(session_id)?
        .ok_or_else(|| anyhow::anyhow!("Claude Code session {session_id} is no longer live"))?;
    // Use a normal memorable Jcode session ID so the handed-off conversation
    // remains visible and resumable later. Imported-prefixed IDs are hidden from
    // the native session list because their external source row represents them.
    let takeover_id = Session::create(None, None).id;
    let path = Path::new(session_path);

    let prepared =
        import_session_from_file_with_target(path, session_id, takeover_id.clone(), true)
            .with_context(|| format!("failed to prepare Claude Code session {session_id}"))?;
    if prepared.visible_conversation_message_count() == 0 {
        remove_prepared_takeover_session(&takeover_id);
        anyhow::bail!(
            "Claude Code session {session_id} has no complete conversation messages to take over"
        );
    }

    let stop_outcome = match crate::claude_live::stop_live_claude_session(&live, stop_timeout) {
        Ok(outcome) => outcome,
        Err(err) => {
            remove_prepared_takeover_session(&takeover_id);
            return Err(err).with_context(|| {
                format!("prepared Claude Code session {session_id}, but did not take it over")
            });
        }
    };

    if stop_outcome == crate::claude_live::StopLiveClaudeOutcome::ExitUnconfirmed {
        crate::session_list_cache::invalidate();
        anyhow::bail!(
            "Claude Code process {} was asked to exit, but its exit was not confirmed; prepared Jcode session {} was preserved and can be resumed",
            live.pid,
            takeover_id
        );
    }

    // Claude may flush one last complete message while handling SIGTERM. The
    // staged snapshot remains durable if the final refresh repeatedly fails,
    // but do not report a fully successful handoff with an incomplete tail.
    let mut final_refresh_error = None;
    for attempt in 0..5 {
        match import_session_from_file_with_target(path, session_id, takeover_id.clone(), true) {
            Ok(_) => {
                final_refresh_error = None;
                break;
            }
            Err(err) => {
                final_refresh_error = Some(err);
                if attempt < 4 {
                    std::thread::sleep(std::time::Duration::from_millis(100));
                }
            }
        }
    }
    if let Some(err) = final_refresh_error {
        crate::session_list_cache::invalidate();
        return Err(err).with_context(|| {
            format!(
                "Claude Code exited, but its final transcript could not be refreshed; prepared Jcode session {takeover_id} was preserved"
            )
        });
    }

    crate::logging::info(&format!(
        "Claude takeover complete: source_session={session_id} source_pid={} jcode_session={takeover_id}",
        live.pid
    ));
    crate::session_list_cache::invalidate();
    Ok(ResumeTarget::JcodeSession {
        session_id: takeover_id,
    })
}
