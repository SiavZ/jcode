// Purpose: Build user envelopes, appended system context and transcript seeds for the CLI.
// Invariants: Keep working directory separate from the prompt and preserve content order when seeding history.
// Outbound module/file tree:
// crates/jcode-provider-claude-code-runtime/src/prompt.rs
// ├── crates/jcode-base/src/lib.rs
// ├── crates/jcode-message-types/src/lib.rs
// ├── external: serde_json [runtime]
// └── external: std [runtime]
// Inbound consuming file tree:
// crates/jcode-provider-claude-code-runtime/src/prompt.rs
// ├── crates/jcode-provider-claude-code-runtime/src/exit.rs
// ├── crates/jcode-provider-claude-code-runtime/src/history_tests.rs
// ├── crates/jcode-provider-claude-code-runtime/src/lib.rs
// ├── crates/jcode-provider-claude-code-runtime/src/provider.rs
// ├── crates/jcode-provider-claude-code-runtime/src/session_turn.rs
// ├── crates/jcode-provider-claude-code-runtime/tests/cases/native_cases_2_tests.rs
// └── crates/jcode-provider-claude-code-runtime/tests/fake_cli.rs
//! Building the stream-json `user` line for one turn from jcode history.
//!
//! Claude Code keeps its own transcript. Normal continuation sends only new
//! input. A fresh session gets a bounded history seed; a retained child gets
//! only intervening turns it missed while another provider was selected.

use jcode_base::prompt::SESSION_CONTEXT_HEADING;
use jcode_message_types::{ContentBlock, Message, Role};
use serde_json::{Value, json};

/// Upper bound for the prepended transcript (characters).
pub const TRANSCRIPT_CHAR_BUDGET: usize = 24_000;

/// Short note appended to Claude Code's own system prompt.
pub const JCODE_APPEND_SYSTEM_PROMPT: &str = "You are running inside jcode, a coding agent harness, through Claude Code. \
Tools named mcp__jcode__* are provided by jcode (memory, session search, swarm coordination and similar); \
use them when they fit the task. Use your built-in tools for files, shell and search.";

/// Text appended to Claude Code's system prompt: the jcode note, then the
/// session's custom system prompt. jcode does not send its own prompt here
/// (`uses_own_system_prompt`). A leading session context only carries the
/// working directory and is not appended.
pub fn append_system_prompt(system: &str) -> String {
    let custom = match system.strip_prefix(SESSION_CONTEXT_HEADING) {
        Some(context) => context.split_once("\n\n").map_or("", |(_, custom)| custom),
        None => system,
    };
    match custom.trim() {
        "" => JCODE_APPEND_SYSTEM_PROMPT.to_string(),
        custom => format!("{JCODE_APPEND_SYSTEM_PROMPT}\n\n{custom}"),
    }
}

/// Sent instead of a prompt that a child may have run before it died.
pub(crate) const CONTINUE_AFTER_EXIT: &str = "This is an automatic message from jcode, not a new request from the user. \
Claude Code exited while it worked on the last request above, before it showed any of that work. \
jcode does not know how far it got. \
First check the actual current state (files, git, running processes, task output) and do not repeat an action that already took effect. \
Then continue the unfinished work, or say briefly that nothing is left to do.";

pub(crate) const LOST_FOLLOW_UP: &str = "Claude Code restarted before its own follow-up could be shown here. The follow-up stays in its session.";

/// Shown when a follow-up died with its process and nothing goes on with it.
pub(crate) const FOLLOW_UP_DIED: &str = "Claude Code exited while its own follow-up ran, and was restarted. The follow-up was not continued.";

/// Said with an exit after which the prompt is not sent once more.
pub(crate) const PROMPT_UNREAD: &str =
    "It did not read your last message, which goes along with your next one.";

/// Sent to a resumed session whose own follow-up was lost with its old child.
pub(crate) const CONTINUE_LOST_FOLLOW_UP: &str = "A background task you started has finished; its notification is above. Continue from where you left off.";

/// Shown when a new session's turn leaves the lost follow-up alone.
pub(crate) const FOLLOW_UP_NOT_CONTINUED: &str = "Claude Code started a new session before its own follow-up could be shown here. The follow-up was not continued.";

/// Shown when a new session is asked to go on in place of the lost follow-up.
pub(crate) const NEW_SESSION_FOLLOW_UP: &str = "Claude Code restarted in a new session before its own follow-up could be shown here. It was asked to check the current state and continue.";

/// Sent to a new session that replaced the one holding a follow-up. jcode
/// knows neither the event nor how far the old session got, so it claims neither.
pub(crate) const CONTINUE_IN_NEW_SESSION: &str = "This is an automatic message from jcode, not a new request from the user. \
The earlier Claude Code session of this conversation was replaced by this new one while it was about to continue on its own after a background event. \
jcode does not know what that event was or whether any task succeeded. \
Background tasks of the earlier session may have stopped with it or may still be running, and its last steps may be missing from the conversation above or only partly applied. \
First check the actual current state (files, git, running processes, task output) and do not repeat an action that already took effect. \
Then continue the unfinished work, or say briefly that nothing is left to do.";

/// Sent when the last request ran in part elsewhere and is run again: jcode
/// saved its tool rounds, but a transcript carries only text.
pub(crate) const CONTINUE_SAVED_WORK: &str = "This is an automatic message from jcode, not a new request from the user. \
The last request above was already being worked on before this session took over. \
Tool calls made for it are not shown above. \
First check the actual current state (files, git, running processes, task output) and do not repeat an action that already took effect. \
Then continue the unfinished work, or say briefly that nothing is left to do.";

fn is_tool_result_message(message: &Message) -> bool {
    message
        .content
        .iter()
        .any(|block| matches!(block, ContentBlock::ToolResult { .. }))
}

fn has_text(message: &Message) -> bool {
    message.content.iter().any(|block| match block {
        ContentBlock::Text { text, .. } => !text.trim().is_empty(),
        ContentBlock::Image { .. } => true,
        _ => false,
    })
}

/// The newest user input split from the earlier history.
#[derive(Debug, Clone, PartialEq)]
pub struct TurnInput {
    /// Text blocks of the new input, in order.
    pub texts: Vec<String>,
    /// `(media_type, base64 data)` images of the new input.
    pub images: Vec<(String, String)>,
    /// Number of messages before the new input.
    pub history_len: usize,
}

/// Split `messages` into the newest user input and the history before it.
///
/// The new input starts at the last user message that carries text or images
/// (not tool results) and includes any following user messages such as the
/// dynamic `<system-reminder>` jcode inserts after it.
pub fn turn_input(messages: &[Message]) -> TurnInput {
    let start = messages
        .iter()
        .rposition(|m| m.role == Role::User && !is_tool_result_message(m) && has_text(m))
        .map(|idx| {
            // Include an immediately preceding run of fresh user messages
            // that were queued together (e.g. several soft interrupts).
            let mut first = idx;
            while first > 0 {
                let prev = &messages[first - 1];
                if prev.role == Role::User && !is_tool_result_message(prev) && has_text(prev) {
                    first -= 1;
                } else {
                    break;
                }
            }
            first
        });
    let Some(start) = start else {
        return TurnInput {
            texts: vec!["Continue.".into()],
            images: Vec::new(),
            history_len: messages.len(),
        };
    };
    let mut texts = Vec::new();
    let mut images = Vec::new();
    for message in &messages[start..] {
        if message.role != Role::User || is_tool_result_message(message) {
            continue;
        }
        for block in &message.content {
            match block {
                ContentBlock::Text { text, .. } if !text.trim().is_empty() => {
                    texts.push(text.clone())
                }
                ContentBlock::Image { media_type, data } => {
                    images.push((media_type.clone(), data.clone()))
                }
                _ => {}
            }
        }
    }
    if texts.is_empty() {
        texts.push("Describe the attached image.".into());
    }
    // Claude Code compacts on `/compact` only when it is the whole text, so
    // drop jcode's timestamp tag and the reminders that follow it.
    let bare_compact = |text: &str| {
        let text = text.trim();
        text == "/compact" || (text.starts_with('[') && text.ends_with("] /compact"))
    };
    if images.is_empty()
        && bare_compact(&texts[0])
        && texts[1..]
            .iter()
            .all(|text| text.trim_start().starts_with("<system-reminder>"))
    {
        texts = vec!["/compact".into()];
    }
    TurnInput {
        texts,
        images,
        history_len: start,
    }
}

/// Whether another child can go on with `input` from a transcript that names it.
/// An image is not in one, a long text is cut there, and a command of the CLI
/// only runs as a prompt.
pub(crate) fn can_be_named(input: &TurnInput) -> bool {
    let entry = |text: &String| text.chars().count() + "Assistant: ".len();
    let whole = input.texts.iter().map(entry).sum::<usize>() <= TRANSCRIPT_CHAR_BUDGET;
    let first = input
        .texts
        .first()
        .and_then(|text| text.split_whitespace().next());
    let command = first.and_then(|word| word.strip_prefix('/'));
    whole && input.images.is_empty() && command.is_none_or(|name| name.contains('/'))
}

/// Move only proven unread inputs out of the bounded transcript. Preserve
/// the original message positions for history reconciliation and retries.
pub(crate) fn include_unread(
    input: &mut TurnInput,
    messages: &[Message],
    prior: &[usize],
    start: usize,
    history: std::ops::Range<usize>,
) -> Option<String> {
    if prior.is_empty() {
        return transcript(&messages[history]);
    }
    let fresh = start + input.history_len;
    let mut batch: Vec<_> = prior
        .iter()
        .copied()
        .filter(|&i| i < fresh)
        .map(|i| messages[i].clone())
        .collect();
    batch.extend_from_slice(&messages[fresh..]);
    let history_len = input.history_len;
    *input = turn_input(&batch);
    input.history_len = history_len;
    let context: Vec<_> = history
        .filter(|i| !prior.contains(i))
        .map(|i| messages[i].clone())
        .collect();
    transcript(&context)
}

/// Compact text transcript of `history` (user/assistant text only), keeping
/// the most recent turns within [`TRANSCRIPT_CHAR_BUDGET`].
pub fn transcript(history: &[Message]) -> Option<String> {
    let mut entries: Vec<String> = Vec::new();
    for message in history {
        let text: Vec<&str> = message
            .content
            .iter()
            .filter_map(|block| match block {
                ContentBlock::Text { text, .. } => Some(text.trim()),
                _ => None,
            })
            // Reminders are per-turn context, except an invoked skill's body
            // (jcode's `Skill invoked: /name` note), which stays in force.
            // An earlier wake is jcode's own marker, nothing the user said.
            .filter(|t| {
                !t.is_empty()
                    && !jcode_message_types::is_provider_wake(t)
                    && (!t.starts_with("<system-reminder>")
                        || t.starts_with("<system-reminder>\nSkill invoked: /"))
            })
            .collect();
        if text.is_empty() {
            continue;
        }
        let who = match message.role {
            Role::User => "User",
            Role::Assistant => "Assistant",
        };
        entries.push(format!("{who}: {}", text.join("\n")));
    }
    if entries.is_empty() {
        return None;
    }
    let mut kept: Vec<String> = Vec::new();
    let mut used = 0usize;
    for entry in entries.into_iter().rev() {
        let len = entry.chars().count();
        if used + len > TRANSCRIPT_CHAR_BUDGET {
            if kept.is_empty() {
                let tail: String = entry
                    .chars()
                    .skip(len.saturating_sub(TRANSCRIPT_CHAR_BUDGET))
                    .collect();
                kept.push(tail);
            }
            break;
        }
        used += len;
        kept.push(entry);
    }
    kept.reverse();
    Some(kept.join("\n\n"))
}

/// Build the stream-json `user` line. Images come first, text last.
pub fn user_line(input: &TurnInput, transcript: Option<&str>, uuid: &str) -> Value {
    let mut content: Vec<Value> = input
        .images
        .iter()
        .map(|(media_type, data)| {
            json!({
                "type": "image",
                "source": {"type": "base64", "media_type": media_type, "data": data},
            })
        })
        .collect();
    let mut text = input.texts.join("\n\n");
    if let Some(transcript) = transcript.filter(|t| !t.trim().is_empty()) {
        text = format!(
            "<previous_conversation>\nThis conversation started elsewhere. Earlier turns, for context:\n\n{transcript}\n</previous_conversation>\n\n{text}"
        );
    }
    content.push(json!({"type": "text", "text": text}));
    json!({
        "type": "user",
        "uuid": uuid,
        "session_id": "",
        "parent_tool_use_id": null,
        "message": {"role": "user", "content": content},
    })
}

/// Working directory announced in jcode's system prompt
/// (`Working directory: <path>`), if any.
pub fn working_dir_from_system(system: &str) -> Option<std::path::PathBuf> {
    system.lines().find_map(|line| {
        let path = line.trim().strip_prefix("Working directory: ")?.trim();
        let path = std::path::PathBuf::from(path);
        (path.is_absolute() && path.is_dir()).then_some(path)
    })
}

/// The admission enumerates input positions. Neighbours, including same-body
/// neighbours, only belong to the context. Trailing reminders are contextual.
pub(crate) fn selected_input(
    input: &mut TurnInput,
    messages: &[Message],
    selected: &[usize],
    from: usize,
) -> Option<String> {
    let mut batch: Vec<_> = selected.iter().map(|&i| messages[i].clone()).collect();
    let end = selected.last().copied()? + 1;
    batch.extend(
        messages[end..]
            .iter()
            .filter(|m| crate::history::is_reminder(m))
            .cloned(),
    );
    *input = turn_input(&batch);
    input.history_len = 0;
    let context: Vec<_> = (from..end)
        .filter(|i| selected.binary_search(i).is_err())
        .map(|i| messages[i].clone())
        .collect();
    transcript(&context)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn user(text: &str) -> Message {
        Message::user(text)
    }

    fn assistant(text: &str) -> Message {
        Message {
            role: Role::Assistant,
            content: vec![ContentBlock::Text {
                text: text.into(),
                cache_control: None,
            }]
            .into(),
            timestamp: None,
            tool_duration_ms: None,
        }
    }

    fn tool_result() -> Message {
        Message {
            role: Role::User,
            content: vec![ContentBlock::ToolResult {
                tool_use_id: "t".into(),
                content: "out".into(),
                is_error: None,
            }]
            .into(),
            timestamp: None,
            tool_duration_ms: None,
        }
    }

    #[test]
    fn newest_input_includes_trailing_reminder() {
        let messages = vec![
            user("first"),
            assistant("reply"),
            tool_result(),
            user("second"),
            user("<system-reminder>\nnow\n</system-reminder>"),
        ];
        let input = turn_input(&messages);
        assert_eq!(input.history_len, 3);
        assert_eq!(
            input.texts,
            vec!["second", "<system-reminder>\nnow\n</system-reminder>"]
        );
    }

    #[test]
    fn compact_turn_reaches_claude_code_as_its_bare_command() {
        // As `Message::with_timestamps` tags user text.
        let messages = vec![
            user("first"),
            assistant("reply"),
            user("[2026-12-01T10:50:42.936Z] /compact"),
            user("<system-reminder>\nnow\n</system-reminder>"),
        ];
        assert_eq!(turn_input(&messages).texts, vec!["/compact"]);
        assert_eq!(
            turn_input(&[user("please /compact later")]).texts,
            vec!["please /compact later"]
        );
    }

    #[test]
    fn only_a_whole_plain_text_can_be_named_to_another_child() {
        let long = "x".repeat(TRANSCRIPT_CHAR_BUDGET);
        for (text, expected) in [
            ("fix /tmp/a.rs", true),
            ("/Users/me/a.rs is wrong", true),
            ("/compact", false),
            ("/review now", false),
            (&long, false),
        ] {
            let mut input = turn_input(&[user(text)]);
            assert_eq!(can_be_named(&input), expected, "{:.20}", text);
            input.images.push(("image/png".into(), "AAAA".into()));
            assert!(!can_be_named(&input));
        }
    }

    #[test]
    fn images_go_first_text_last() {
        let mut msg = user("look");
        msg.content.push(ContentBlock::Image {
            media_type: "image/png".into(),
            data: "AAAA".into(),
        });
        let input = turn_input(&[msg]);
        let line = user_line(&input, None, "u1");
        let content = line["message"]["content"].as_array().unwrap();
        assert_eq!(content[0]["type"], "image");
        assert_eq!(content[0]["source"]["media_type"], "image/png");
        assert_eq!(content[1]["type"], "text");
        assert_eq!(content[1]["text"], "look");
        assert_eq!(line["uuid"], "u1");
        assert_eq!(line["type"], "user");
    }

    #[test]
    fn transcript_keeps_invoked_skill_but_not_other_reminders() {
        let history = vec![
            user("<system-reminder>\nSkill invoked: /ship\nShip it carefully.\n</system-reminder>"),
            user("<system-reminder>\nTime: now\n</system-reminder>"),
            user("deploy please"),
            assistant("done"),
        ];
        let text = transcript(&history).expect("transcript");
        assert!(text.contains("Skill invoked: /ship"), "{text}");
        assert!(!text.contains("Time: now"), "{text}");
    }

    #[test]
    fn transcript_is_prepended_and_bounded() {
        let wake = crate::self_turn::wake_message("0deadbeef");
        let history = vec![user("hi"), assistant("hello"), tool_result(), user(&wake)];
        let t = transcript(&history).unwrap();
        assert_eq!(t, "User: hi\n\nAssistant: hello");
        let input = turn_input(&[user("next")]);
        let line = user_line(&input, Some(&t), "u");
        let text = line["message"]["content"][0]["text"].as_str().unwrap();
        assert!(text.starts_with("<previous_conversation>"));
        assert!(text.ends_with("next"));

        let long = "x".repeat(TRANSCRIPT_CHAR_BUDGET * 2);
        let t = transcript(&[user(&long)]).unwrap();
        assert_eq!(t.chars().count(), TRANSCRIPT_CHAR_BUDGET);
        assert!(transcript(&[tool_result()]).is_none());
    }

    #[test]
    fn working_dir_parsing() {
        let dir = std::env::temp_dir();
        let system = format!("OS: x\nWorking directory: {}\n", dir.display());
        assert_eq!(
            working_dir_from_system(&system).as_deref(),
            Some(dir.as_path())
        );
        assert!(working_dir_from_system("Working directory: relative").is_none());
    }
}
