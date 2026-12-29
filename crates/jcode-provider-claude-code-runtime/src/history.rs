// Purpose: Fingerprint previously delivered messages and compare native assistant history with subsequent requests.
// Invariants: Detect changed prefixes and unseen exchanges without storing entire conversations.
// Outbound module/file tree:
// crates/jcode-provider-claude-code-runtime/src/history.rs
// ├── crates/jcode-provider-claude-code-runtime/src/history_tests.rs
// ├── external: serde [runtime]
// ├── external: serde_json [runtime]
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-provider-claude-code-runtime/src/history.rs
// ├── crates/jcode-provider-claude-code-runtime/src/history_tests.rs
// ├── crates/jcode-provider-claude-code-runtime/src/lib.rs
// ├── crates/jcode-provider-claude-code-runtime/src/session_turn.rs
// ├── crates/jcode-provider-claude-code-runtime/src/turn.rs
// └── crates/jcode-provider-claude-code-runtime/tests/history_continuity/mod.rs
//! Bounded checkpoints for the history owned by a retained Claude child.
//!
//! Request prefixes and native output are fingerprinted, never retained as a
//! second transcript. Presentation metadata (timestamps/durations) is excluded.

use std::collections::{HashSet, hash_map::DefaultHasher};
use std::hash::Hasher;
use std::io::Write;

use jcode_message_types::{ContentBlock, Message, Role, StreamEvent};
use serde::Serialize;

/// Digests kept of one turn, about 150 KB at the cap. Long tool turns are
/// common; a turn past the cap cannot be checked and forces a new session.
const MAX_NATIVE_TOOLS: usize = 4096;
/// Input of one call, held only until the call is complete and then kept as a
/// digest. A file written in one call is all in it. A longer input cannot be
/// checked and forces a new session too.
const MAX_TOOL_INPUT_BYTES: usize = 4 * 1024 * 1024;
/// How much of a tool result is compared. jcode cuts a long one before it saves
/// it (`MAX_TOOL_OUTPUT_CHARS_FOR_HISTORY`, 512 KiB) and adds a note, so this
/// must stay below that limit.
const COMPARED_RESULT_BYTES: usize = 256 * 1024;

#[cfg(test)]
#[path = "history_tests.rs"]
mod tests;

#[derive(Clone, Default)]
struct Fingerprint {
    hash: DefaultHasher,
    bytes: usize,
    chunk: [u8; 32],
    used: usize,
}

impl Write for Fingerprint {
    fn write(&mut self, mut bytes: &[u8]) -> std::io::Result<usize> {
        let len = bytes.len();
        self.bytes = self.bytes.saturating_add(len);
        // Hasher::write need not be chunk-independent. Feed fixed-size chunks
        // so streamed text and the persisted assistant text compare identically.
        while !bytes.is_empty() {
            let take = (self.chunk.len() - self.used).min(bytes.len());
            self.chunk[self.used..self.used + take].copy_from_slice(&bytes[..take]);
            self.used += take;
            bytes = &bytes[take..];
            if self.used == self.chunk.len() {
                self.hash.write(&self.chunk);
                self.used = 0;
            }
        }
        Ok(len)
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

impl Fingerprint {
    fn digest(&self) -> u64 {
        let mut hash = self.hash.clone();
        hash.write(&self.chunk[..self.used]);
        hash.finish()
    }

    fn matches(&self, other: &Self) -> bool {
        self.bytes == other.bytes && self.digest() == other.digest()
    }
}

fn fingerprint(value: &impl Serialize) -> Fingerprint {
    let mut out = Fingerprint::default();
    // All callers use JSON-serializable message fields or tuples of them.
    serde_json::to_writer(&mut out, value).expect("serializable history fields");
    out
}

/// Digest of a tool result by its first part, which jcode saves unchanged.
fn result_digest(id: &str, content: &str, is_error: bool) -> u64 {
    let content = jcode_base::util::truncate_str(content, COMPARED_RESULT_BYTES);
    fingerprint(&(id, content, is_error)).digest()
}

/// These standalone harness messages are re-created by `complete_split` and
/// memory injection, not persisted conversation turns. They still travel with
/// new input, but must not make the next stable prefix appear edited.
fn is_reminder(message: &Message) -> bool {
    message.role == Role::User
        && !message.content.is_empty()
        && message.content.iter().all(|block| matches!(
            block,
            ContentBlock::Text { text, .. } if text.trim_start().starts_with("<system-reminder>")
        ))
}

/// A message that asks for something: user text or an image, not a tool result.
pub(super) fn is_input(message: &Message) -> bool {
    message.role == Role::User
        && !is_reminder(message)
        && !message
            .content
            .iter()
            .any(|b| matches!(b, ContentBlock::ToolResult { .. }))
        && message
            .content
            .iter()
            .any(|b| matches!(b, ContentBlock::Text { .. } | ContentBlock::Image { .. }))
}

/// Whether jcode saved work on the newest input (a tool round, a reply), so
/// that sending the input again would do that work twice.
pub(crate) fn newest_input_ran(messages: &[Message]) -> bool {
    messages
        .iter()
        .rposition(is_input)
        .is_some_and(|at| messages[at + 1..].iter().any(|m| !is_reminder(m)))
}

fn is_wake(message: &Message) -> bool {
    message.content.iter().all(|block| {
        matches!(block, ContentBlock::Text { text, .. }
                if jcode_message_types::is_provider_wake(text))
    })
}

/// Where the newest input begins, after any text prompt before it: with no
/// checkpoint, a prompt left unanswered is taken as stopped or failed. Images
/// right before it stay input: the transcript that names the others is text.
pub(crate) fn after_earlier_prompts(messages: &[Message]) -> usize {
    let has_image = |message: &Message| {
        let mut blocks = message.content.iter();
        blocks.any(|block| matches!(block, ContentBlock::Image { .. }))
    };
    let newest = messages.iter().rposition(is_input).unwrap_or(0);
    messages[..newest]
        .iter()
        .rposition(|message| is_input(message) && !is_wake(message) && !has_image(message))
        .map_or(0, |at| at + 1)
}

/// Without the "[...] " jcode's message_timestamps prepends.
fn unstamped(text: &str) -> Option<&str> {
    let (_, rest) = text.strip_prefix('[')?.split_once("] ")?;
    Some(rest)
}

fn prefix(messages: &[Message]) -> Fingerprint {
    let mut out = Fingerprint::default();
    for message in messages.iter().filter(|message| !is_reminder(message)) {
        serde_json::to_writer(&mut out, &message.role).expect("serializable role");
        for block in &message.content {
            match block {
                ContentBlock::Text { text, .. } => {
                    // Cache breakpoints move between turns without changing text.
                    serde_json::to_writer(&mut out, &("text", text)).expect("serializable text");
                }
                ContentBlock::ReasoningTrace { .. } => {}
                block => serde_json::to_writer(&mut out, block).expect("serializable block"),
            }
        }
    }
    out
}

/// Bind unread inputs to their branch and timestamps, ignoring reminders.
#[derive(Serialize, serde::Deserialize)]
pub(crate) struct Unread {
    positions: Vec<usize>,
    digest: u64,
}

impl Unread {
    pub fn record(messages: &[Message], prior: &[usize], start: usize) -> Option<Self> {
        let positions: Vec<_> = messages
            .iter()
            .enumerate()
            .filter(|(_, m)| !is_reminder(m))
            .enumerate()
            .filter_map(|(pos, (i, m))| {
                let fresh = i >= start || prior.contains(&i);
                (fresh && is_input(m) && !is_wake(m)).then_some(pos)
            })
            .collect();
        let mut proof = Self {
            positions,
            digest: 0,
        };
        proof.digest = proof.resolve(messages)?.1;
        Some(proof)
    }

    fn resolve(&self, messages: &[Message]) -> Option<(Vec<usize>, u64)> {
        let indices: Vec<_> = messages
            .iter()
            .enumerate()
            .filter(|(_, m)| !is_reminder(m))
            .enumerate()
            .filter_map(|(pos, (i, _))| self.positions.binary_search(&pos).is_ok().then_some(i))
            .collect();
        let end = *indices.last()?;
        if indices.len() != self.positions.len() {
            return None;
        }
        let mut hash = prefix(&messages[..=end]);
        for &i in &indices {
            if serde_json::to_writer(&mut hash, &messages[i].timestamp).is_err() {
                return None;
            }
        }
        Some((indices, hash.digest()))
    }

    pub fn matching(&self, messages: &[Message]) -> Option<Vec<usize>> {
        let (indices, digest) = self.resolve(messages)?;
        (digest == self.digest).then_some(indices)
    }
}

/// Native output can be represented in jcode history as one assistant message
/// plus tool-result messages. Compare text independent of stream chunking, and
/// recognize tool blocks without replaying already-executed tool results.
#[derive(Clone, Default)]
pub(crate) struct NativeHistory {
    text: Fingerprint,
    /// `text` at the newest tool result or steer. jcode saves the reply so far
    /// when one arrives, so this is all it keeps of a turn that ends in an error.
    saved_text: Fingerprint,
    /// `Some(true)`: an error ended the turn, so jcode dropped the output
    /// after `saved_text`. `Some(false)`: output followed the error (the CLI
    /// went on); jcode stopped listening before a boundary known here.
    cut_short: Option<bool>,
    /// The newest output or error was an error.
    errored: bool,
    tools: HashSet<u64>,
    results: HashSet<u64>,
    /// Steers the CLI took in mid-turn, in order. jcode records each as a user
    /// message, which must not be sent again as new input.
    steers: Vec<u64>,
    pending_tool: Option<(String, String, String)>,
    /// Calls with no result yet. jcode saves only the first result of a call
    /// it was shown in the same turn, so no other result is expected of it.
    open_calls: HashSet<String>,
    overflow: bool,
}

impl NativeHistory {
    pub(crate) fn observe(&mut self, event: &StreamEvent) {
        if matches!(
            event,
            StreamEvent::TextDelta(_)
                | StreamEvent::ToolUseStart { .. }
                | StreamEvent::ToolResult { .. }
        ) {
            self.cut_short = self.cut_short.map(|_| false);
            self.errored = false;
        }
        match event {
            StreamEvent::TextDelta(text) => {
                let _ = self.text.write_all(text.as_bytes());
            }
            StreamEvent::SoftInterruptRelayed { content, .. } => {
                self.steers.push(fingerprint(content).digest());
                self.saved_text = self.text.clone();
            }
            StreamEvent::ToolUseStart { id, name } => {
                if id.len() + name.len() > MAX_TOOL_INPUT_BYTES {
                    self.overflow = true;
                } else {
                    self.pending_tool = Some((id.clone(), name.clone(), String::new()));
                }
            }
            StreamEvent::ToolInputDelta(delta) => {
                if let Some((_, _, input)) = self.pending_tool.as_mut() {
                    if input.len().saturating_add(delta.len()) > MAX_TOOL_INPUT_BYTES {
                        self.overflow = true;
                        self.pending_tool = None;
                    } else {
                        input.push_str(delta);
                    }
                }
            }
            StreamEvent::ToolUseEnd => {
                if let Some((id, name, input)) = self.pending_tool.take() {
                    match serde_json::from_str::<serde_json::Value>(&input) {
                        Ok(input) if self.tools.len() < MAX_NATIVE_TOOLS => {
                            self.open_calls.insert(id.clone());
                            self.tools.insert(fingerprint(&(id, name, input)).digest());
                        }
                        _ => self.overflow = true,
                    }
                }
            }
            StreamEvent::ToolResult {
                tool_use_id,
                content,
                is_error,
            } => {
                // Calls are capped, so their results are too.
                if self.open_calls.remove(tool_use_id) {
                    self.results
                        .insert(result_digest(tool_use_id, content, *is_error));
                    self.saved_text = self.text.clone();
                }
            }
            StreamEvent::Error { .. } => {
                self.cut_short.get_or_insert(true);
                self.errored = true;
            }
            _ => {}
        }
    }

    pub(crate) fn has_text(&self) -> bool {
        self.text.bytes > 0
    }

    /// Results for the calls a dead process left open. Without one jcode later
    /// saves its own, and the session that went on would not recognize that.
    pub(crate) fn end_open_calls(&self) -> Vec<StreamEvent> {
        let ended = |id: &String| StreamEvent::ToolResult {
            tool_use_id: id.clone(),
            content:
                "Claude Code exited before this tool reported a result. It may have taken effect."
                    .into(),
            is_error: true,
        };
        self.open_calls.iter().map(ended).collect()
    }

    /// Whether an error ended the turn.
    pub(crate) fn errored(&self) -> bool {
        self.errored
    }

    /// Index of the first prompt the CLI has not taken in as a steer. A steer
    /// with no reply after it counts as unseen: it may be the user's resend
    /// after a stop, and reading one twice beats losing it.
    fn unseen(&self, messages: &[Message]) -> usize {
        let mut steers = self.steers.iter();
        let answered = messages
            .iter()
            .rposition(|message| message.role == Role::Assistant)
            .unwrap_or(0);
        messages
            .iter()
            .enumerate()
            .position(|(index, message)| {
                if !is_input(message) {
                    return false;
                }
                let text = message
                    .content
                    .iter()
                    .find_map(|block| match block {
                        ContentBlock::Text { text, .. } => Some(text.as_str()),
                        _ => None,
                    })
                    .unwrap_or("");
                let steered = index < answered
                    && steers.next().is_some_and(|steer| {
                        let is = |text: &str| fingerprint(&text).digest() == *steer;
                        is(text) || unstamped(text).is_some_and(is)
                    });
                !steered
            })
            .unwrap_or(messages.len())
    }

    fn recognizes(&self, messages: &[Message]) -> bool {
        if self.overflow {
            return false;
        }
        let mut text = Fingerprint::default();
        let mut saved = HashSet::new();
        // The only input in this range is steers `unseen` already matched.
        for message in messages
            .iter()
            .filter(|message| !is_reminder(message) && !is_input(message))
        {
            for block in &message.content {
                match block {
                    ContentBlock::Text { text: value, .. } if message.role == Role::Assistant => {
                        let _ = text.write_all(value.as_bytes());
                    }
                    ContentBlock::ToolUse {
                        id, name, input, ..
                    } => {
                        if !self
                            .tools
                            .contains(&fingerprint(&(id, name, input)).digest())
                        {
                            return false;
                        }
                    }
                    ContentBlock::ToolResult {
                        tool_use_id,
                        content,
                        is_error,
                    } => {
                        let seen = [Some(content.as_str()), unstamped(content)]
                            .into_iter()
                            .flatten()
                            .map(|content| {
                                result_digest(tool_use_id, content, is_error.unwrap_or(false))
                            })
                            .find(|digest| self.results.contains(digest));
                        match seen {
                            Some(digest) => saved.insert(digest),
                            None => return false,
                        };
                    }
                    ContentBlock::Reasoning { .. }
                    | ContentBlock::ReasoningTrace { .. }
                    | ContentBlock::AnthropicThinking { .. } => {}
                    _ => return false,
                }
            }
        }
        // A round jcode saved and no longer has was taken back (a rewind),
        // also when the text is the same. Of shorter texts only that one
        // boundary of an errored turn is no change: the CLI holds more than
        // jcode, nothing was edited.
        saved.len() == self.results.len()
            && (self.text.matches(&text)
                || self.cut_short == Some(true) && self.saved_text.matches(&text))
    }
}

pub(crate) struct SeenHistory {
    len: usize,
    prefix: Fingerprint,
    pub(crate) native: NativeHistory,
    /// The user cancelled the turn this checkpoint is of.
    pub(crate) cancelled: bool,
    /// Where that turn's own input began; a plain resend starts there.
    pub(crate) input_start: usize,
    /// Its prompt may have run in a child that died in silence: where its
    /// context begins. It is named to the next child and never input again.
    pub(crate) unanswered: Option<usize>,
}

impl SeenHistory {
    pub(crate) fn new(messages: &[Message], native: NativeHistory) -> Self {
        Self {
            len: messages
                .iter()
                .filter(|message| !is_reminder(message))
                .count(),
            prefix: prefix(messages),
            native,
            cancelled: false,
            input_start: 0,
            unanswered: None,
        }
    }

    /// First turn the child has not seen. A changed/truncated prefix or changed
    /// native response cannot safely be appended to the retained CLI session.
    /// `Err(Some(start))`: only the response differs, so everything before
    /// `start` still reached a child. `Err(None)`: the request itself changed.
    pub(crate) fn missing_start(&self, messages: &[Message]) -> Result<usize, Option<usize>> {
        let prefix_end = if self.len == 0 {
            0
        } else {
            messages
                .iter()
                .enumerate()
                .filter(|(_, message)| !is_reminder(message))
                .nth(self.len - 1)
                .map(|(index, _)| index + 1)
                .ok_or(None)?
        };
        if !self.prefix.matches(&prefix(&messages[..prefix_end])) {
            return Err(None);
        }
        let end = prefix_end + self.native.unseen(&messages[prefix_end..]);
        self.native
            .recognizes(&messages[prefix_end..end])
            .then_some(end)
            .ok_or(Some(end))
    }
}
