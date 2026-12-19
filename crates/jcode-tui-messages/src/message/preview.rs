// Purpose: Format labeled transcript previews and find the latest nonempty user text.
// Invariants: Collapse whitespace before truncation and return the most recent nonempty labeled rows in chronological order.
// Outbound module/file tree:
// crates/jcode-tui-messages/src/message/preview.rs
// └── none
// Inbound consuming file tree:
// crates/jcode-tui-messages/src/message/preview.rs
// ├── crates/jcode-tui-messages/src/message.rs
// └── crates/jcode-tui-messages/src/message/tests.rs
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct TranscriptPreviewLabels<'a> {
    pub user: &'a str,
    pub assistant: &'a str,
    pub system: &'a str,
    pub tool: &'a str,
    pub background_task: &'a str,
    pub meta: &'a str,
}

impl TranscriptPreviewLabels<'static> {
    pub const DESKTOP: Self = Self {
        user: "user",
        assistant: "asst",
        system: "sys",
        tool: "tool",
        background_task: "task",
        meta: "meta",
    };
}

impl<'a> TranscriptPreviewLabels<'a> {
    fn label_for_role(self, role: &str) -> Option<&'a str> {
        match role {
            "user" => Some(self.user),
            "assistant" => Some(self.assistant),
            "system" => Some(self.system),
            "tool" => Some(self.tool),
            "background_task" => Some(self.background_task),
            "meta" => Some(self.meta),
            _ => None,
        }
    }
}

pub fn transcript_preview_line(
    role: &str,
    content: &str,
    char_limit: usize,
    labels: TranscriptPreviewLabels<'_>,
) -> Option<String> {
    let role = labels.label_for_role(role)?;
    let text = normalize_transcript_preview_text(content);
    if text.is_empty() {
        None
    } else {
        Some(format!(
            "{role} {}",
            truncate_transcript_preview(&text, char_limit)
        ))
    }
}

pub fn transcript_preview_lines<'a>(
    messages: impl DoubleEndedIterator<Item = (&'a str, &'a str)>,
    limit: usize,
    char_limit: usize,
    labels: TranscriptPreviewLabels<'_>,
) -> Vec<String> {
    let mut previews = messages
        .rev()
        .filter_map(|(role, content)| transcript_preview_line(role, content, char_limit, labels))
        .take(limit)
        .collect::<Vec<_>>();
    previews.reverse();
    previews
}

pub fn latest_user_transcript_preview<'a>(
    messages: impl DoubleEndedIterator<Item = (&'a str, &'a str)>,
    char_limit: usize,
) -> Option<String> {
    messages.rev().find_map(|(role, content)| {
        (role == "user").then(|| {
            let text = normalize_transcript_preview_text(content);
            (!text.is_empty()).then(|| truncate_transcript_preview(&text, char_limit))
        })?
    })
}

pub fn normalize_transcript_preview_text(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

pub fn truncate_transcript_preview(text: &str, max_chars: usize) -> String {
    if text.chars().count() > max_chars {
        format!("{}…", text.chars().take(max_chars).collect::<String>())
    } else {
        text.to_string()
    }
}
