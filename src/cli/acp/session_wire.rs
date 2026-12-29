//! Purpose: Own ACP daemon session framing and bounded request writes.
//! Invariants: Partial incoming frames and deferred events survive cancelled control waits.
//! Outbound module/file tree:
//! src/cli/acp/session_wire.rs
//! ├── crates/jcode-base/src/skill.rs
//! ├── external: anyhow [runtime]
//! ├── external: serde_json [runtime]
//! ├── external: std [runtime]
//! ├── external: tokio [runtime]
//! ├── src/cli/acp.rs
//! ├── src/cli/acp/control.rs
//! └── src/cli/acp/turn_signal.rs
//! Inbound consuming file tree:
//! src/cli/acp/session_wire.rs
//! └── src/cli/acp/control_routes.rs
use super::*;

impl DaemonSession {
    pub(super) fn new(
        session_id: String,
        reader: ReadHalf,
        writer: WriteHalf,
        next_request_id: u64,
    ) -> Self {
        Self {
            session_id,
            reader: Mutex::new(BufReader::new(reader)),
            wire_frame: Mutex::new(Vec::new()),
            writer: Mutex::new(writer),
            next_request_id: AtomicU64::new(next_request_id),
            active_prompt_id: std::sync::Mutex::new(None),
            close_reply: Default::default(),
            closing: AtomicBool::new(false),
            deferred: Default::default(),
            control_owner: Mutex::new(()),
            cancel_notify: tokio::sync::Notify::new(),
            control_timeout: control::CONTROL_TIMEOUT,
            prompt_running: AtomicBool::new(false),
            cancel_requested: AtomicBool::new(false),
            ui_state: Mutex::new(SessionUiState::default()),
            working_dir: None,
            active_skill: Mutex::new(None),
            activity: Arc::default(),
            reader_handoff: tokio::sync::Notify::new(),
            idle_reader: Mutex::new(()),
            always_allowed: Default::default(),
            prompt_queued: AtomicBool::new(false),
            own_turn: Default::default(),
            catalog_fetch: Default::default(),
            ext: Default::default(),
            mcp_servers: Default::default(),
            reload_recovery: None,
            wake: Default::default(),
            turns: Default::default(),
            reported_turn: Default::default(),
            sent_config_options: Default::default(),
        }
    }

    pub(super) fn with_working_dir(self, working_dir: PathBuf) -> Self {
        Self {
            working_dir: Some(working_dir),
            ..self
        }
    }

    pub(super) fn skills(&self) -> crate::skill::SkillRegistry {
        match crate::skill::SkillRegistry::load_for_working_dir(self.working_dir.as_deref()) {
            Ok(skills) => skills,
            Err(error) => {
                crate::logging::warn(&format!("ACP skills could not be loaded: {error:#}"));
                crate::skill::SkillRegistry::default()
            }
        }
    }

    #[cfg(test)]
    pub(super) fn with_ui_state(self, state: SessionUiState) -> Self {
        Self {
            ui_state: Mutex::new(state),
            ..self
        }
    }

    pub(super) fn next_id(&self) -> u64 {
        self.next_request_id.fetch_add(1, Ordering::Relaxed)
    }

    pub(super) fn set_active_prompt(&self, id: u64) {
        *self
            .active_prompt_id
            .lock()
            .unwrap_or_else(|e| e.into_inner()) = Some(id);
    }

    /// Record the daemon turn a prompt sent. Returns the previous one if its
    /// end was never seen (its prompt stopped early; it may still run).
    pub(super) fn begin_own_turn(&self, id: u64) -> Option<u64> {
        self.own_turn
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .replace(id)
            .filter(|previous| *previous != id)
    }

    pub(super) fn end_own_turn(&self) {
        *self.own_turn.lock().unwrap_or_else(|e| e.into_inner()) = None;
    }

    /// Whether the running daemon turn is this client's live prompt. Other
    /// turns (peer wakes, schedules, another client's) are not ours to approve.
    pub(super) fn drives_running_turn(&self) -> bool {
        self.prompt_running.load(Ordering::SeqCst)
            && !self.prompt_queued.load(Ordering::SeqCst)
            && self
                .own_turn
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .is_some()
    }

    /// Whether the running turn is one another attached client started, so
    /// its approvals are not T3's. Only a tagged `PeerUserMessage` naming the
    /// running turn proves that, whatever order the two arrive in. An older
    /// daemon sends no tag, and then T3 is asked.
    pub(super) fn in_peer_turn(&self) -> bool {
        let turns = self.turns.lock().unwrap_or_else(|e| e.into_inner());
        turns.peer.is_some()
            && turns.peer.as_ref() == turns.tracker.last.as_ref().map(|(turn, _)| turn)
    }

    /// Between prompts: the turn an early-stopped prompt left running ended.
    pub(super) fn observe_own_turn_end(&self, event: &ServerEvent) {
        let (ServerEvent::Done { id } | ServerEvent::Error { id, .. }) = event else {
            return;
        };
        let mut own = self.own_turn.lock().unwrap_or_else(|e| e.into_inner());
        if *own == Some(*id) {
            *own = None;
        }
    }

    /// Ask for the full catalog without waiting; the reply comes back as an event.
    /// One fetch at a time, unless the last went unanswered past the control timeout.
    pub(super) async fn fetch_model_catalog(&self) {
        let id = {
            let mut fetch = self.catalog_fetch.lock().unwrap_or_else(|e| e.into_inner());
            if fetch.is_some_and(|(_, at)| at.elapsed() < self.control_timeout) {
                return;
            }
            let id = self.next_id();
            *fetch = Some((id, tokio::time::Instant::now()));
            id
        };
        let request = Request::GetModelCatalog {
            id,
            subscribe_usage_updates: false,
        };
        if let Err(error) = self.send(&request).await {
            self.take_catalog_fetch(id);
            crate::logging::warn(&format!("ACP model catalog refresh not sent: {error:#}"));
        }
    }

    /// Record `options` as what the client holds; false when it already holds them.
    pub(super) fn note_config_options(&self, options: &[Value]) -> bool {
        let mut sent = self
            .sent_config_options
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        if sent.as_deref() == Some(options) {
            return false;
        }
        *sent = Some(options.to_vec());
        true
    }

    /// Whether `id` answers the pending catalog fetch; clears it if so.
    pub(super) fn take_catalog_fetch(&self, id: u64) -> bool {
        let mut fetch = self.catalog_fetch.lock().unwrap_or_else(|e| e.into_inner());
        let answered = fetch.is_some_and(|(pending, _)| pending == id);
        if answered {
            *fetch = None;
        }
        answered
    }

    pub(super) async fn send(&self, request: &Request) -> Result<()> {
        let mut json = serde_json::to_string(request)?;
        json.push('\n');
        let deadline = tokio::time::Instant::now() + self.control_timeout;
        let mut writer = tokio::time::timeout_at(deadline, async {
            if !matches!(
                request,
                Request::Cancel { .. }
                    | Request::CancelSoftInterrupts { .. }
                    | Request::AskUserResponse { answers: None, .. }
                    | Request::ToolApprovalResponse { allow: false, defer: false, .. }
                    | Request::SetToolApproval { enabled: false, .. }
                    // Restore the ordinary idle route even after a cancelled full-access prompt.
                    | Request::SetToolApproval { id: 0, full_access: false, .. }
            ) && (self.cancel_requested.load(Ordering::SeqCst)
                || self.closing.load(Ordering::SeqCst))
            {
                anyhow::bail!("ACP request cancelled before send");
            }
            // A reserved session reads its own replies: stop the between-turn reader first.
            if self.prompt_running.load(Ordering::SeqCst) {
                self.reader_handoff.notify_waiters();
                drop(self.idle_reader.lock().await);
            }
            Ok(self.writer.lock().await)
        })
        .await
        .map_err(|_| anyhow::Error::new(NotSent))??;
        // The deadline only stops a write that has not started: a line cut
        // short would garble every later request on this connection.
        let line = json.as_bytes();
        let first = tokio::time::timeout_at(deadline, writer.write(line))
            .await
            .map_err(|_| anyhow::Error::new(NotSent))?
            .map_err(|e| {
                if matches!(request, Request::Cancel { close: Some(_), .. }) {
                    anyhow::Error::new(e).context(session_close::WriteFailed)
                } else {
                    e.into()
                }
            })?;
        if first == 0 {
            return Err(std::io::Error::from(std::io::ErrorKind::WriteZero).into());
        }
        // The daemon handles requests inline, so it reads nothing while it writes
        // a reply. If nothing here reads either (a starting prompt stops the idle
        // reader), a request larger than the socket buffer and a large reply
        // block each other forever. Keep reading until this write lands.
        let write = async {
            writer.write_all(&line[first..]).await?;
            writer.flush().await
        };
        tokio::pin!(write);
        let mut draining = true;
        loop {
            tokio::select! {
                biased;
                result = &mut write => break result?,
                read = self.queue_wire_frame(false), if draining => match read {
                    Ok(()) => {}
                    // The next reader meets the same failure; the write still decides.
                    Err(error) => {
                        draining = false;
                        crate::logging::warn(&format!("ACP stopped reading during a daemon write: {error:#}"));
                    }
                },
            }
        }
        Ok(())
    }

    /// Send a turn's message. One the daemon never got is sent again: under
    /// load the wire can stay busy past the deadline with nothing wrong.
    pub(super) async fn send_turn(&self, request: &Request) -> Result<()> {
        self.send_while(request, || !self.cancel_requested.load(Ordering::SeqCst))
            .await
    }

    /// Send `request` again as long as none of it was written and `keep` holds.
    pub(super) async fn send_while(
        &self,
        request: &Request,
        keep: impl Fn() -> bool,
    ) -> Result<()> {
        loop {
            match self.send(request).await {
                Err(error) if not_sent(&error) && keep() => {
                    crate::logging::warn(&format!(
                        "ACP: request for session {} not sent yet, retrying: {error:#}",
                        self.session_id
                    ));
                }
                result => return result,
            }
        }
    }

    /// Queue events to be read again, ahead of the wire.
    pub(super) fn deferred_extend(&self, events: Vec<ServerEvent>) {
        let mut deferred = self.deferred.lock().unwrap_or_else(|e| e.into_inner());
        for event in events.into_iter().rev() {
            deferred.push_front(event);
        }
    }

    pub(super) async fn read_event(&self) -> Result<ServerEvent> {
        loop {
            if let Some(event) = self.pop_deferred() {
                return Ok(event);
            }
            self.queue_wire_frame(true).await?;
        }
    }

    /// The next queued event, if it ends a turn.
    pub(super) fn pop_turn_end(&self) -> Option<ServerEvent> {
        self.deferred
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .pop_front_if(|event| turn_signal::is_end_signal(event))
    }

    fn pop_deferred(&self) -> Option<ServerEvent> {
        self.deferred
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .pop_front()
    }

    /// Read one frame to the back of the deferred queue, with its turn signals.
    /// `only_if_empty`: a reader that waited behind a draining write takes what
    /// that write queued first.
    pub(super) async fn queue_wire_frame(&self, only_if_empty: bool) -> Result<()> {
        let mut line = self.wire_frame.lock().await;
        if only_if_empty
            && !self
                .deferred
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .is_empty()
        {
            return Ok(());
        }
        let mut reader = self.reader.lock().await;
        let n = reader.read_until(b'\n', &mut line).await?;
        // A frame cut short by EOF: the daemon died mid-write.
        if n == 0 || line.last() != Some(&b'\n') {
            line.clear();
            anyhow::bail!("Jcode daemon disconnected");
        }
        let line = String::from_utf8(std::mem::take(&mut *line))?;
        let event = serde_json::from_str(&line)
            .with_context(|| format!("failed to decode Jcode daemon event: {}", line.trim_end()))?;
        if self.accept_close_reply(&event) {
            return Ok(());
        }
        let events = {
            let mut turns = self.turns.lock().unwrap_or_else(|e| e.into_inner());
            // The daemon tells the other attached clients when one starts a turn.
            if let ServerEvent::PeerUserMessage {
                turn: Some(turn), ..
            } = &event
            {
                turns.peer = Some(turn.clone());
            }
            turns.tracker.frame(event)
        };
        self.deferred
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .extend(events);
        Ok(())
    }
}

/// A request the daemon never got: its write could not start before the deadline.
#[derive(Debug)]
pub(super) struct NotSent;
impl std::fmt::Display for NotSent {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("ACP daemon write timed out before the request was sent")
    }
}
impl std::error::Error for NotSent {}

pub(super) fn not_sent(error: &anyhow::Error) -> bool {
    error.downcast_ref::<NotSent>().is_some()
}
