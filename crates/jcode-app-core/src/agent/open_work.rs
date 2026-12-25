// Purpose: Track, call by call, the work of a turn that no saved message tells of.
// Invariants: Work closes only when a saved message tells of it or the provider took the draft back.
use crate::message::StreamEvent;
use jcode_provider_core::native_tool_call_id;
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

/// Work no single result closes: an image, a hosted tool, work a failure names.
const UNNAMED: &str = "provider work";

#[derive(Default)]
struct Call {
    /// The provider showed the call, so its result reaches the transcript.
    shown: bool,
    /// Jcode ran it for the provider, or the provider's servers did.
    ran: bool,
    /// It names the Claude Code tool use it belongs to.
    claude: bool,
}

/// Shared by a turn's lease and its rounds, so it spans every request.
#[derive(Clone, Default)]
pub(crate) struct OpenWork(Arc<Mutex<BTreeMap<String, Call>>>);

impl OpenWork {
    fn calls(&self) -> MutexGuard<'_, BTreeMap<String, Call>> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// `runs_tools`: the provider runs the tools it shows. Any other start is a
    /// draft, which Jcode runs only after it saved the call.
    pub(super) fn observe(&self, event: &StreamEvent, runs_tools: bool) {
        match event {
            StreamEvent::ToolUseStart { id, .. } if runs_tools => {
                self.calls().entry(id.clone()).or_default().shown = true;
            }
            StreamEvent::NativeToolCall { request_id, .. } => {
                let id = native_tool_call_id(request_id);
                let mut calls = self.calls();
                let call = calls.entry(id.to_owned()).or_default();
                call.ran = true;
                call.claude = id != request_id;
            }
            // A result is saved as it arrives.
            StreamEvent::ToolResult { .. } => {}
            event if crate::network_retry::stream_event_commits_work(event) => self.unnamed(),
            _ => {}
        }
    }

    pub(super) fn unnamed(&self) {
        self.calls().entry(UNNAMED.into()).or_default().ran = true;
    }

    /// The result of `id` is saved. Claude Code never shows the calls of a
    /// subagent: the result of the agent's own call tells of them. With a saved
    /// round the request is not sent again, so any shown call will do.
    pub(super) fn saved(&self, id: &str) {
        let mut calls = self.calls();
        calls.remove(id);
        if !calls.values().any(|call| call.shown) {
            calls.retain(|_, call| !call.claude);
        }
    }

    /// The provider discarded these drafts before anything ran them.
    pub(super) fn taken_back<'a>(&self, ids: impl Iterator<Item = &'a String>) {
        let mut calls = self.calls();
        for id in ids {
            if calls.get(id).is_some_and(|call| !call.ran) {
                calls.remove(id);
            }
        }
    }

    /// The whole response is saved.
    pub(super) fn all_saved(&self) {
        self.calls().clear();
    }

    /// Whether sending the request again could repeat work. A tool Claude Code
    /// itself still ran does not count: its own session goes on from there.
    pub(crate) fn forbids_retry(&self) -> bool {
        self.calls().values().any(|call| call.ran)
    }

    /// Everything still open, for a daemon that has only the transcript.
    pub(crate) fn ids(&self) -> Vec<String> {
        self.calls().keys().cloned().collect()
    }
}
