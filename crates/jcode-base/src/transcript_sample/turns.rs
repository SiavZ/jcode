// Purpose: Convert text, reasoning and tool blocks into a bounded sequence of replay turns.
// Invariants: Clip at UTF-8 boundaries, count turns beyond the cap and pair tool output by call identifier.
// Outbound module/file tree:
// crates/jcode-base/src/transcript_sample/turns.rs
// └── external: serde_json [runtime]
// Inbound consuming file tree:
// crates/jcode-base/src/transcript_sample/turns.rs
// ├── crates/jcode-base/src/transcript_sample.rs
// └── crates/jcode-base/src/transcript_sample/tests.rs
/// One renderable step of a sampled conversation.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SampleTurn {
    User(String),
    Assistant(String),
    Reasoning(String),
    Tool {
        name: String,
        /// JSON arguments, as the Desktop tool row expects.
        input: String,
        output: String,
    },
}

pub(super) const MAX_TURNS: usize = 80;
pub(super) const MAX_TEXT: usize = 4_000;
pub(super) const MAX_OUTPUT: usize = 1_500;

/// A parsed session. `total` counts every turn, before the replay cap, so
/// long sessions outrank ones that merely fill the cap.
pub(super) struct Parsed {
    pub(super) turns: Vec<SampleTurn>,
    pub(super) total: usize,
    pub(super) users: usize,
}

pub(super) fn clip(text: &str, max: usize) -> String {
    let text = text.trim();
    if text.len() <= max {
        return text.to_string();
    }
    let mut end = max;
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    format!("{}…", &text[..end])
}

/// Harness wrappers such as `<command-name>` or injected context are noise.
pub(super) fn is_synthetic(text: &str) -> bool {
    let text = text.trim_start();
    text.is_empty()
        || text.starts_with('<')
        || text.starts_with("Caveat:")
        || text.starts_with("# AGENTS.md")
        || text.starts_with("[Request interrupted")
        || text.starts_with("[Attached image")
}

impl Parsed {
    pub(super) fn new() -> Self {
        Self {
            turns: Vec::new(),
            total: 0,
            users: 0,
        }
    }

    /// Record a turn, returning its index when it was kept for the replay.
    pub(super) fn push(&mut self, turn: SampleTurn) -> Option<usize> {
        self.total += 1;
        if matches!(turn, SampleTurn::User(_)) {
            self.users += 1;
        }
        (self.turns.len() < MAX_TURNS).then(|| {
            self.turns.push(turn);
            self.turns.len() - 1
        })
    }

    pub(super) fn set_output(&mut self, index: usize, text: &str) {
        if let Some(SampleTurn::Tool { output, .. }) = self.turns.get_mut(index) {
            *output = clip(text, MAX_OUTPUT);
        }
    }
}

/// Tool calls waiting for their results, keyed by call id.
#[derive(Default)]
pub(super) struct Pending(Vec<(String, usize)>);

impl Pending {
    pub(super) fn add(&mut self, id: Option<&str>, index: Option<usize>) {
        if let (Some(id), Some(index)) = (id, index) {
            self.0.push((id.to_string(), index));
        }
    }

    pub(super) fn take(&mut self, id: &str) -> Option<usize> {
        let at = self.0.iter().position(|(pending, _)| pending == id)?;
        Some(self.0.remove(at).1)
    }
}

pub(super) fn text_turn(user: bool, text: &str) -> SampleTurn {
    if user {
        SampleTurn::User(clip(text, MAX_TEXT))
    } else {
        SampleTurn::Assistant(clip(text, MAX_TEXT))
    }
}

/// Text of a tool result, which harnesses store as a string or text blocks.
pub(super) fn result_text(value: Option<&serde_json::Value>) -> String {
    codex_text(value)
}

/// Tool arguments as JSON, without the null placeholders some harnesses
/// write for every optional parameter.
pub(super) fn tool_args(value: Option<&serde_json::Value>) -> String {
    match value {
        Some(serde_json::Value::Object(map)) => serde_json::Value::Object(
            map.iter()
                .filter(|(_, value)| !value.is_null())
                .map(|(key, value)| (key.clone(), value.clone()))
                .collect(),
        )
        .to_string(),
        Some(value) => value.to_string(),
        None => "{}".into(),
    }
}

/// Anthropic-style content blocks, shared by Cursor and Jcode sessions.
pub(super) fn anthropic_blocks(
    parsed: &mut Parsed,
    pending: &mut Pending,
    user: bool,
    content: Option<&serde_json::Value>,
) {
    let blocks = match content {
        Some(serde_json::Value::String(text)) => {
            if !is_synthetic(text) {
                parsed.push(text_turn(user, text));
            }
            return;
        }
        Some(serde_json::Value::Array(blocks)) => blocks,
        _ => return,
    };
    // Jcode persists a message's text before its reasoning trace even though
    // the model thought first. Move each reasoning block ahead of the text
    // blocks directly before it (never past a tool call) so replays think
    // before they answer.
    let is_reasoning = |block: &serde_json::Value| {
        matches!(
            block.get("type").and_then(|kind| kind.as_str()),
            Some("thinking" | "reasoning" | "reasoning_trace")
        )
    };
    let is_text = |block: &serde_json::Value| {
        block.get("type").and_then(|kind| kind.as_str()) == Some("text")
    };
    let mut ordered: Vec<&serde_json::Value> = Vec::with_capacity(blocks.len());
    for block in blocks {
        if is_reasoning(block) {
            let at = ordered
                .iter()
                .rposition(|previous| !is_text(previous))
                .map_or(0, |index| index + 1);
            ordered.insert(at, block);
        } else {
            ordered.push(block);
        }
    }
    let blocks = ordered;
    let str_field = |block: &serde_json::Value, key: &str| {
        block
            .get(key)
            .and_then(|value| value.as_str())
            .map(str::to_owned)
    };
    for block in blocks {
        match block
            .get("type")
            .and_then(|kind| kind.as_str())
            .unwrap_or("")
        {
            "text" => {
                if let Some(text) = str_field(block, "text").filter(|text| !is_synthetic(text)) {
                    parsed.push(text_turn(user, &text));
                }
            }
            "thinking" | "reasoning" | "reasoning_trace" => {
                if let Some(text) = str_field(block, "thinking")
                    .or_else(|| str_field(block, "text"))
                    .filter(|text| !text.trim().is_empty())
                {
                    parsed.push(SampleTurn::Reasoning(clip(&text, MAX_TEXT)));
                }
            }
            "tool_use" => {
                let index = parsed.push(SampleTurn::Tool {
                    name: str_field(block, "name").unwrap_or_else(|| "tool".into()),
                    input: tool_args(block.get("input")),
                    output: String::new(),
                });
                pending.add(block.get("id").and_then(|id| id.as_str()), index);
            }
            "tool_result" => {
                let id = str_field(block, "tool_use_id").unwrap_or_default();
                if let Some(index) = pending.take(&id) {
                    parsed.set_output(index, &result_text(block.get("content")));
                }
            }
            _ => {}
        }
    }
}

pub(super) fn codex_text(content: Option<&serde_json::Value>) -> String {
    match content {
        Some(serde_json::Value::String(text)) => text.clone(),
        Some(serde_json::Value::Array(parts)) => parts
            .iter()
            .filter_map(|part| part.get("text").and_then(|text| text.as_str()))
            .collect::<Vec<_>>()
            .join("\n"),
        _ => String::new(),
    }
}
