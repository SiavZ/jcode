// Purpose: Manage session lifecycle, message submission, interruptions, history and permission replies.
// Invariants: Send and interrupt notifications preserve session identity. History operations validate their response variant.
// Outbound module/file tree:
// crates/jcode-sdk/src/client/sessions.rs
// ├── crates/jcode-harness-api/src/lib.rs
// ├── crates/jcode-sdk/src/client.rs
// ├── crates/jcode-sdk/src/client/types.rs
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-sdk/src/client/sessions.rs
// ├── crates/jcode-sdk/src/client.rs
// ├── crates/jcode-sdk/src/client/global_session_workers.rs
// ├── crates/jcode-sdk/src/client/turn.rs
// └── crates/jcode-sdk/src/sdk_tests/parity.rs
use super::*;

impl JcodeClient {
    pub fn list_sessions(&self) -> Result<Vec<SessionInfo>> {
        match self
            .request_ok(ApiRequest::ListSessions {
                include_archived: false,
                limit: None,
            })?
            .event
        {
            ApiEvent::Sessions { sessions } => Ok(sessions),
            other => Err(unexpected("sessions", &other)),
        }
    }

    /// Select up to `limit` persisted sessions, prioritizing bookmarks and
    /// then recency. Connected user sessions are included separately.
    pub fn list_sessions_limited(&self, limit: u32) -> Result<Vec<SessionInfo>> {
        match self
            .request_ok(ApiRequest::ListSessions {
                include_archived: false,
                limit: Some(limit),
            })?
            .event
        {
            ApiEvent::Sessions { sessions } => Ok(sessions),
            other => Err(unexpected("sessions", &other)),
        }
    }

    /// Reversibly hide a session from the default list. Its transcript remains
    /// available for a later restore.
    pub fn archive_session(&self, session_id: &str) -> Result<()> {
        self.request_ok(ApiRequest::ArchiveSession {
            session_id: session_id.to_string(),
        })
        .map(drop)
    }

    /// Put an archived session back in the default session list.
    pub fn restore_session(&self, session_id: &str) -> Result<()> {
        self.request_ok(ApiRequest::RestoreSession {
            session_id: session_id.to_string(),
        })
        .map(drop)
    }

    /// Automatically archive inactive sessions after `archive_after_days`.
    /// `None` disables automatic archival.
    pub fn set_retention_policy(&self, archive_after_days: Option<u32>) -> Result<()> {
        self.request_ok(ApiRequest::SetRetentionPolicy { archive_after_days })
            .map(drop)
    }

    /// Create a session with the normal assembled system prompt.
    pub fn create_session(&self, working_dir: Option<String>) -> Result<SessionInfo> {
        self.create_session_with_options(CreateSessionOptions {
            working_dir,
            ..Default::default()
        })
    }

    /// Create a session with optional full system prompt replacement.
    /// See [`CreateSessionOptions::system_prompt`] for override semantics.
    pub fn create_session_with_options(
        &self,
        options: CreateSessionOptions,
    ) -> Result<SessionInfo> {
        if (options.read_only || options.tool_allowlist.is_some())
            && !self.supports("session_tool_policy")
        {
            return Err(Error::new(
                ErrorKind::InvalidOption,
                "Harness does not support session_tool_policy",
            ));
        }
        match self
            .request_ok(ApiRequest::CreateSession {
                working_dir: options.working_dir,
                system_prompt: options.system_prompt,
                tool_allowlist: options.tool_allowlist,
                read_only: options.read_only,
            })?
            .event
        {
            ApiEvent::Attached { session } => Ok(session),
            other => Err(unexpected("attached", &other)),
        }
    }

    pub fn attach_session(&self, session_id: &str) -> Result<SessionInfo> {
        match self
            .request_ok(ApiRequest::AttachSession {
                session_id: session_id.to_string(),
            })?
            .event
        {
            ApiEvent::Attached { session } => Ok(session),
            other => Err(unexpected("attached", &other)),
        }
    }

    /// Clone a session's complete persisted context into a new idle session.
    pub fn transfer_session(&self, session_id: &str) -> Result<SessionInfo> {
        match self
            .request_ok(ApiRequest::TransferSession {
                session_id: session_id.into(),
            })?
            .event
        {
            ApiEvent::SessionForked { session } => Ok(session),
            other => Err(unexpected("session_forked", &other)),
        }
    }

    pub fn fork_session(&self, session_id: &str) -> Result<SessionInfo> {
        match self
            .request_ok(ApiRequest::ForkSession {
                session_id: session_id.to_string(),
            })?
            .event
        {
            ApiEvent::SessionForked { session } => Ok(session),
            other => Err(unexpected("session_forked", &other)),
        }
    }

    pub fn detach_session(&self, session_id: &str) -> Result<()> {
        self.request_ok(ApiRequest::DetachSession {
            session_id: session_id.to_string(),
        })
        .map(drop)
    }

    /// Submit a hidden continuation without a user transcript row or accept wait.
    /// The caller, not the bridge, decides when recovery is appropriate.
    pub fn send_system_reminder(&self, session_id: &str, reminder: &str) -> Result<()> {
        self.notify(ApiRequest::SendMessage {
            session_id: session_id.to_string(),
            content: String::new(),
            system_reminder: Some(reminder.to_string()),
            images: Vec::new(),
            no_reply: false,
        })
    }

    /// Send a user message with optional images or videos (see [`RunOptions::images`]).
    ///
    /// The harness does not reply to `send_message` at the request level: it
    /// acknowledges by emitting `message_accepted` once the agent has the
    /// message. Waiting for a reply here would always time out, so the frame
    /// is written and the acknowledgement event is awaited instead. Pass a
    /// `None` timeout for pure fire-and-forget.
    pub fn send_message(
        &self,
        session_id: &str,
        content: &str,
        images: Vec<(String, String)>,
        wait_for_accept: Option<Duration>,
    ) -> Result<()> {
        self.send_message_with_reminder(session_id, content, images, None, wait_for_accept)
    }

    /// [`send_message`](Self::send_message) with a hidden system reminder
    /// for this turn only, such as a collection's instructions. The reminder
    /// guides the model without appearing in the visible transcript.
    pub fn send_message_with_reminder(
        &self,
        session_id: &str,
        content: &str,
        images: Vec<(String, String)>,
        system_reminder: Option<&str>,
        wait_for_accept: Option<Duration>,
    ) -> Result<()> {
        // Subscribe *before* writing: an ack that lands between the write and
        // the subscribe would otherwise be missed and time out a healthy turn.
        let stream = wait_for_accept.map(|_| self.events(Some(session_id)));
        self.notify(ApiRequest::SendMessage {
            session_id: session_id.to_string(),
            content: content.to_string(),
            system_reminder: system_reminder
                .map(str::trim)
                .filter(|reminder| !reminder.is_empty())
                .map(str::to_owned),
            images,
            no_reply: false,
        })?;
        if let (Some(stream), Some(timeout)) = (stream, wait_for_accept) {
            let deadline = std::time::Instant::now() + timeout;
            while let Some(remaining) = deadline.checked_duration_since(std::time::Instant::now()) {
                match stream.next_timeout(remaining) {
                    // Returning on timeout rather than failing keeps a missing
                    // ack from failing an otherwise healthy turn: the stream is
                    // the source of truth.
                    None => break,
                    Some(ApiEvent::MessageAccepted { .. }) => break,
                    Some(_) => continue,
                }
            }
        }
        Ok(())
    }

    pub fn cancel(&self, session_id: &str) -> Result<()> {
        self.request_ok(ApiRequest::Cancel {
            session_id: session_id.to_string(),
        })
        .map(drop)
    }

    pub fn soft_interrupt(&self, session_id: &str, content: &str, urgent: bool) -> Result<()> {
        self.soft_interrupt_with_images(session_id, content, Vec::new(), urgent)
    }

    /// Inject text and image or video attachments at the next safe point without cancelling.
    pub fn soft_interrupt_with_images(
        &self,
        session_id: &str,
        content: &str,
        images: Vec<(String, String)>,
        urgent: bool,
    ) -> Result<()> {
        self.soft_interrupt_with_id(session_id, content, images, urgent, None)
    }

    /// Queue a soft interrupt tagged with an opaque `client_id`.
    ///
    /// The id comes back in [`ApiEvent::SoftInterruptInjected`] when the model
    /// receives the message, and [`Self::cancel_soft_interrupt`] can take it
    /// back before then. Needs the `soft_interrupt_ids` capability; an older
    /// server accepts the message but drops the id.
    pub fn soft_interrupt_with_id(
        &self,
        session_id: &str,
        content: &str,
        images: Vec<(String, String)>,
        urgent: bool,
        client_id: Option<&str>,
    ) -> Result<()> {
        self.request_ok(ApiRequest::SoftInterrupt {
            session_id: session_id.to_string(),
            content: content.to_string(),
            images,
            urgent,
            client_id: client_id.map(str::to_string),
        })
        .map(drop)
    }

    pub fn get_history(&self, session_id: &str) -> Result<Vec<HistoryMessage>> {
        self.get_history_with_images(session_id)
            .map(|(messages, _)| messages)
    }

    pub fn get_history_with_images(
        &self,
        session_id: &str,
    ) -> Result<(Vec<HistoryMessage>, Vec<jcode_harness_api::RenderedImage>)> {
        match self
            .request_ok(ApiRequest::GetHistory {
                session_id: session_id.to_string(),
            })?
            .event
        {
            ApiEvent::History {
                messages, images, ..
            } => Ok((messages, images)),
            other => Err(unexpected("history", &other)),
        }
    }

    pub fn peek_session(
        &self,
        session_id: &str,
        limit: Option<u32>,
    ) -> Result<Vec<HistoryMessage>> {
        match self
            .request_ok(ApiRequest::PeekSession {
                session_id: session_id.to_string(),
                limit,
            })?
            .event
        {
            ApiEvent::History { messages, .. } => Ok(messages),
            other => Err(unexpected("history", &other)),
        }
    }

    pub fn clear(&self, session_id: &str) -> Result<()> {
        self.request_ok(ApiRequest::Clear {
            session_id: session_id.to_string(),
        })
        .map(drop)
    }

    pub fn rewind(&self, session_id: &str, message_index: usize) -> Result<()> {
        self.request_ok(ApiRequest::Rewind {
            session_id: session_id.to_string(),
            message_index,
        })
        .map(drop)
    }

    pub fn respond_to_permission(
        &self,
        session_id: &str,
        request_id: &str,
        decision: PermissionDecision,
    ) -> Result<()> {
        self.request_ok(ApiRequest::PermissionResponse {
            session_id: session_id.to_string(),
            request_id: request_id.to_string(),
            decision,
        })
        .map(drop)
    }
}
